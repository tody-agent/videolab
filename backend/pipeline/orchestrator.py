from __future__ import annotations

import asyncio
import logging
import os
import shutil
import tempfile
from pathlib import Path
from typing import Any

from backend.config import AppConfig
from backend.db import Database
from backend.models import (
    QaFixRule,
    QaStage1Result,
    QaStage2Result,
    RunRecord,
    ShotSpec,
    TrendFormula,
    utc_now_iso,
)
from backend.pipeline import (
    assembler,
    ingestor,
    learner,
    policy_filter,
    product_lock,
    prompt_compiler,
    qa_auditor,
    script_planner,
    voice_tts,
)
from backend.pipeline.agy_client import AgyClient, AgyError
from backend.pipeline.gflow_runner import GflowError, GflowRunner

logger = logging.getLogger(__name__)

MAX_STAGE1_RETRIES = 2  # Up to 3 total attempts (initial + 2 retries)
MAX_EVENT_HISTORY = 200
TRACK_A_TIMEOUT_SEC = 120.0
TERMINAL_STATUSES = frozenset(
    {
        "completed",
        "completed_with_warnings",
        "policy_blocked",
        "needs_frame_fix",
        "paused_step3",
        "failed",
        "cancelled",
    }
)


class RunStateError(RuntimeError):
    """Raised when a run action is invalid for the run's current state."""


class PipelineOrchestrator:
    """Dual-track async pipeline orchestrator with SSE replay bus and safe recovery."""

    def __init__(
        self,
        config: AppConfig,
        db: Database,
        agy: AgyClient,
        gflow: GflowRunner,
    ) -> None:
        self.config = config
        self.db = db
        self.agy = agy
        self.gflow = gflow

        self._subscribers: dict[str, list[asyncio.Queue[dict[str, Any]]]] = {}
        self._event_history: dict[str, list[dict[str, Any]]] = {}
        self._event_seq: dict[str, int] = {}
        self._active_tasks: dict[str, asyncio.Task[None]] = {}
        self._run_locks: dict[str, asyncio.Lock] = {}

    def _run_lock(self, run_id: str) -> asyncio.Lock:
        lock = self._run_locks.get(run_id)
        if lock is None:
            lock = asyncio.Lock()
            self._run_locks[run_id] = lock
        return lock

    def get_run_lock(self, run_id: str) -> asyncio.Lock:
        """Return the per-run async lock used to serialize state transitions and exports."""
        return self._run_lock(run_id)

    def is_run_locked(self, run_id: str) -> bool:
        """Return True iff the per-run async lock is currently held."""
        lock = self._run_locks.get(run_id)
        return lock is not None and lock.locked()

    def _run_dir(self, run_id: str) -> Path:
        return self.config.runs_dir / run_id

    def _effective_gflow(self, demo_mode: bool) -> GflowRunner:
        if demo_mode and not self.gflow.demo_mode and self.gflow.exec_fn is None:
            return GflowRunner(demo_mode=True)
        return self.gflow

    def _has_injected_live_fakes(self) -> bool:
        return (
            self.agy.responder is not None
            or self.agy.runner is not None
            or self.gflow.exec_fn is not None
            or self.gflow.demo_mode
        )

    def _check_live_readiness(self) -> str | None:
        if self._has_injected_live_fakes():
            return None
        missing: list[str] = []
        if shutil.which(self.gflow.gflow_bin) is None:
            missing.append("gflow-cli")
        if shutil.which(self.agy.bin_name) is None:
            missing.append("agy CLI")
        if not missing:
            return None
        missing_str = " và ".join(missing)
        return (
            f"Chưa tìm thấy {missing_str} trên máy. "
            "Vui lòng vào mục 'Kết nối & Tín dụng' để cài đặt và đăng nhập, "
            "hoặc chuyển sang chế độ 'Demo nhanh' để trải nghiệm ngay."
        )

    def _resolve_voice_id(self, run: RunRecord) -> str:
        settings = self.db.get_settings()
        if run.character_mode == "saved" and run.character_id:
            char = self.db.get_character(run.character_id)
            if char is not None and char.voice_id.strip():
                return char.voice_id.strip()
        return settings.default_voice_id or voice_tts.DEFAULT_VOICE_ID

    def _resolve_bgm_path(self) -> tuple[Path | None, float]:
        settings = self.db.get_settings()
        if not settings.bgm_enabled or not settings.bgm_filename:
            return None, settings.bgm_volume
        filename = settings.bgm_filename.strip()
        if not filename or "/" in filename or "\\" in filename or ".." in Path(filename).parts:
            return None, settings.bgm_volume
        bgm_root = self.config.bgm_dir.resolve()
        candidate = (bgm_root / filename).resolve()
        if candidate.is_relative_to(bgm_root) and candidate.is_file():
            return candidate, settings.bgm_volume
        return None, settings.bgm_volume

    # ------------------------------------------------------------------
    # SSE Pub/Sub & Replay Buffer
    # ------------------------------------------------------------------

    def subscribe(self, run_id: str, replay: bool = True) -> asyncio.Queue[dict[str, Any]]:
        """Subscribe to SSE events for run_id, optionally replaying buffered history."""
        queue: asyncio.Queue[dict[str, Any]] = asyncio.Queue(maxsize=512)
        if replay:
            for event in list(self._event_history.get(run_id, ())):
                try:
                    queue.put_nowait(event)
                except asyncio.QueueFull:
                    break
        self._subscribers.setdefault(run_id, []).append(queue)
        return queue

    def unsubscribe(self, run_id: str, q: asyncio.Queue[dict[str, Any]]) -> None:
        """Remove a subscriber queue cleanly."""
        subs = self._subscribers.get(run_id)
        if not subs:
            return
        try:
            subs.remove(q)
        except ValueError:
            pass
        if not subs:
            self._subscribers.pop(run_id, None)

    def get_event_history(self, run_id: str) -> list[dict[str, Any]]:
        """Return a snapshot of buffered SSE events for run_id."""
        return list(self._event_history.get(run_id, ()))

    def _emit(
        self,
        run_id: str,
        event_type: str,
        message: str = "",
        *,
        step: int | None = None,
        status: str | None = None,
        data: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        seq = self._event_seq.get(run_id, 0) + 1
        self._event_seq[run_id] = seq
        event: dict[str, Any] = {
            "seq": seq,
            "type": event_type,
            "run_id": run_id,
            "step": step,
            "status": status,
            "message": message,
            "data": data or {},
            "ts": utc_now_iso(),
        }
        history = self._event_history.setdefault(run_id, [])
        history.append(event)
        if len(history) > MAX_EVENT_HISTORY:
            del history[: len(history) - MAX_EVENT_HISTORY]

        for q in list(self._subscribers.get(run_id, ())):
            try:
                q.put_nowait(event)
            except asyncio.QueueFull:
                try:
                    q.get_nowait()
                    q.put_nowait(event)
                except Exception:
                    pass
        return event

    def _update_and_emit(
        self,
        run_id: str,
        event_type: str,
        message: str,
        *,
        data: dict[str, Any] | None = None,
        **fields: Any,
    ) -> RunRecord:
        fields["progress_message"] = message
        updated = self.db.update_run(run_id, **fields)
        self._emit(
            run_id,
            event_type,
            message,
            step=updated.step,
            status=updated.status,
            data=data,
        )
        return updated

    # ------------------------------------------------------------------
    # Background Task Lifecycle
    # ------------------------------------------------------------------

    def is_run_active(self, run_id: str) -> bool:
        task = self._active_tasks.get(run_id)
        return task is not None and not task.done()

    def _spawn_task(self, run_id: str, coro: Any) -> asyncio.Task[None]:
        if self.is_run_active(run_id):
            coro.close()
            raise RunStateError(f"Lượt chạy {run_id} đang được xử lý.")

        async def _guarded() -> None:
            try:
                await coro
            except asyncio.CancelledError:
                logger.info("Background task cancelled for run %s", run_id)
                raise
            except Exception as exc:
                logger.exception("Unhandled error in run %s", run_id)
                self._mark_failed(run_id, exc)
            finally:
                existing = self._active_tasks.get(run_id)
                if existing is asyncio.current_task():
                    self._active_tasks.pop(run_id, None)

        task = asyncio.create_task(_guarded(), name=f"videolab-{run_id}")
        self._active_tasks[run_id] = task
        return task

    def spawn_run(self, run_id: str) -> asyncio.Task[None]:
        return self._spawn_task(run_id, self.start_run(run_id))

    def spawn_continue(self, run_id: str) -> asyncio.Task[None]:
        return self._spawn_task(run_id, self.continue_from_step3(run_id))

    def spawn_resume(self, run_id: str) -> asyncio.Task[None]:
        return self._spawn_task(run_id, self.resume_run(run_id))

    async def shutdown(self) -> None:
        """Cancel and await all running background tasks cleanly."""
        tasks = [t for t in self._active_tasks.values() if not t.done()]
        for task in tasks:
            task.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)
        self._active_tasks.clear()

    def _mark_failed(self, run_id: str, exc: Exception) -> None:
        if isinstance(exc, GflowError) and exc.signed_out:
            msg = (
                "Phiên đăng nhập Google Flow đã hết hạn. "
                "Vui lòng mở mục 'Kết nối & Tín dụng' để đăng nhập lại Google Flow, "
                "sau đó bấm Tiếp tục (không mất các frame đã tạo)."
            )
        elif isinstance(exc, AgyError) and exc.signed_out:
            msg = (
                "Phiên đăng nhập agy CLI đã hết hạn hoặc không hợp lệ. "
                "Vui lòng kiểm tra trạng thái agy trong mục 'Kết nối & Tín dụng'."
            )
        else:
            msg = str(exc).strip() or exc.__class__.__name__

        if self.db.get_run(run_id) is None:
            return
        self.db.update_run(
            run_id,
            status="failed",
            progress_message=f"Lỗi: {msg[:180]}",
            error=msg,
        )
        run = self.db.get_run(run_id)
        self._emit(
            run_id,
            "error",
            msg,
            step=run.step if run else 1,
            status="failed",
            data={"error": msg},
        )

    # ------------------------------------------------------------------
    # Main Pipeline Entrypoints
    # ------------------------------------------------------------------

    async def start_run(self, run_id: str) -> None:
        """Execute dual-track pipeline: Track A (learner) || Track B1 (product lock) -> B2 -> B3/QA1 -> B4/QA2."""
        async with self._run_lock(run_id):
            await self._start_run_locked(run_id)

    async def _start_run_locked(self, run_id: str) -> None:
        run = self.db.get_run(run_id)
        if run is None:
            raise KeyError(f"Run not found: {run_id}")

        demo_mode = run.run_mode == "demo"
        settings = self.db.get_settings()
        if settings.agy_model != self.agy.model:
            self.agy.model = settings.agy_model

        if not demo_mode:
            readiness_err = self._check_live_readiness()
            if readiness_err:
                self.db.update_run(
                    run_id,
                    status="failed",
                    progress_message=readiness_err,
                    error=readiness_err,
                )
                self._emit(
                    run_id,
                    "error",
                    readiness_err,
                    step=run.step,
                    status="failed",
                    data={"error": readiness_err},
                )
                return

        eff_gflow = self._effective_gflow(demo_mode)
        run_dir = self._run_dir(run_id)
        run_dir.mkdir(parents=True, exist_ok=True)

        run = self._update_and_emit(
            run_id,
            "run_started",
            "Đang khởi tạo luồng xử lý song song...",
            status="running",
            step=1,
            error=None,
        )

        pinned_formula: TrendFormula | None = None
        if run.pinned_formula_id:
            pinned_formula = self.db.get_trend_formula(run.pinned_formula_id)

        custom_photo_paths = [Path(p) for p in run.custom_product_photos if Path(p).is_file()]
        skip_ingest = (
            bool(custom_photo_paths)
            and not run.source_url.strip()
            and not (run.source_video_path and Path(run.source_video_path).is_file())
        )

        # Step 1: Source Ingestion (skipped when pinned formula / custom photos supplied without URL)
        source_video_path: Path | None = None
        source_duration_sec = float(run.source_duration_sec or 0.0)
        if run.source_video_path and Path(run.source_video_path).is_file() and source_duration_sec > 0:
            source_video_path = Path(run.source_video_path)
        elif not skip_ingest:
            uploaded_src = (
                Path(run.source_video_path)
                if run.source_video_path and Path(run.source_video_path).is_file()
                else None
            )
            self._update_and_emit(
                run_id,
                "progress",
                "Đang chuẩn bị video nguồn tham khảo..."
                if demo_mode or uploaded_src
                else "Đang tải video TikTok mẫu qua yt-dlp...",
                step=1,
                status="running",
            )
            ingested = await ingestor.ingest_source(
                out_dir=run_dir / "source",
                source_url=run.source_url.strip() or None,
                uploaded_file=uploaded_src,
                use_chrome_cookies=settings.use_chrome_cookies,
                demo_mode=demo_mode,
            )
            source_video_path = Path(ingested["source_video_path"])
            source_duration_sec = float(ingested.get("duration_sec") or 0.0)
            run = self._update_and_emit(
                run_id,
                "ingested",
                f"Đã nhận video mẫu ({source_duration_sec:.1f}s). Bắt đầu chạy song song...",
                source_video_path=str(source_video_path),
                source_duration_sec=source_duration_sec,
                step=2,
                status="running",
                data={"duration_sec": source_duration_sec, "origin": ingested.get("origin")},
            )
        else:
            run = self._update_and_emit(
                run_id,
                "ingested",
                "Dùng công thức đã ghim và ảnh sản phẩm tải lên — bỏ qua bước tải link.",
                step=2,
                status="running",
                data={"skipped_ingest": True},
            )

        # Dual-Track: Track A (learner) || Track B1 (product_lock)
        existing_learned_formula: TrendFormula | None = None
        if run.learned_formula_id and run.lessons:
            existing_learned_formula = self.db.get_trend_formula(run.learned_formula_id)

        track_a_task: asyncio.Task[TrendFormula | None] | None = None
        if source_video_path is not None and existing_learned_formula is None:
            async def _run_track_a() -> TrendFormula | None:
                try:
                    formula = await learner.analyze_reference_video(
                        video_path=source_video_path,
                        source_url=run.source_url.strip(),
                        duration_sec=source_duration_sec,
                        agy=self.agy,
                        db=self.db,
                        out_dir=run_dir / "learn",
                        demo_mode=demo_mode,
                    )
                    current = self.db.get_run(run_id)
                    if current is None or current.status != "running" or current.step > 2:
                        return None
                    sheet_path = run_dir / "learn" / "contact_sheet.jpg"
                    sheet_str = str(sheet_path) if sheet_path.is_file() else None
                    self.db.update_run(
                        run_id,
                        learned_formula_id=formula.id,
                        lessons=formula.lessons,
                        narrative_beats=formula.beat_map,
                        source_language=formula.source_language,
                        contact_sheet_path=sheet_str,
                    )
                    self._emit(
                        run_id,
                        "lessons_ready",
                        f"Luồng A đã học xong công thức '{formula.title}' ({len(formula.lessons)} bài học).",
                        step=2,
                        status="running",
                        data={
                            "formula_id": formula.id,
                            "category": formula.category,
                            "title": formula.title,
                            "lesson_count": len(formula.lessons),
                            "contact_sheet_url": (
                                f"/api/runs/{run_id}/media/learn/contact_sheet.jpg"
                                if sheet_str
                                else None
                            ),
                        },
                    )
                    return formula
                except asyncio.CancelledError:
                    raise
                except Exception as exc:
                    logger.warning("Track A learner failed for %s: %s", run_id, exc)
                    current = self.db.get_run(run_id)
                    if current is not None and current.status == "running" and current.step <= 2:
                        self._emit(
                            run_id,
                            "learner_warning",
                            f"Luồng A gặp trục trặc nhẹ ({exc}), vẫn tiếp tục dựng video bình thường.",
                            step=2,
                            status="running",
                        )
                    return None

            track_a_task = asyncio.create_task(_run_track_a(), name=f"track-a-{run_id}")

        # Track B1: Product Lock (reused if already present on resume)
        existing_lock = run.product_lock
        async def _run_track_b1():
            if existing_lock is not None:
                return existing_lock
            lock = await product_lock.build_product_lock(
                run_dir=run_dir,
                agy=self.agy,
                source_video=None if custom_photo_paths else source_video_path,
                custom_product_photos=custom_photo_paths or None,
                custom_product_note=run.custom_product_note,
                demo_mode=demo_mode,
            )
            self.db.update_run(run_id, product_lock=lock)
            self._emit(
                run_id,
                "product_lock_ready",
                f"Đã khóa mẫu sản phẩm: {lock.product_name} ({lock.category}).",
                step=2,
                status="running",
                data={
                    "product_name": lock.product_name,
                    "category": lock.category,
                    "source_origin": lock.source_origin,
                },
            )
            return lock

        track_b1_task = asyncio.create_task(_run_track_b1(), name=f"track-b1-{run_id}")
        source_formula: TrendFormula | None = existing_learned_formula
        try:
            # Wait for Track B1 (mandatory) and Track A (bounded wait with clean cancel on timeout)
            prod_lock = await track_b1_task
            if track_a_task is not None:
                try:
                    source_formula = await asyncio.wait_for(
                        track_a_task,
                        timeout=TRACK_A_TIMEOUT_SEC,
                    )
                except asyncio.TimeoutError:
                    logger.warning("Track A timed out after %.1fs for run %s", TRACK_A_TIMEOUT_SEC, run_id)
                    track_a_task.cancel()
                    await asyncio.gather(track_a_task, return_exceptions=True)
                    self._emit(
                        run_id,
                        "learner_warning",
                        "Luồng A phân tích quá thời gian chờ; tiếp tục lập kịch bản theo công thức dự phòng.",
                        step=2,
                        status="running",
                    )
                    source_formula = None
        finally:
            pending_tasks = [
                task
                for task in (track_a_task, track_b1_task)
                if task is not None and not task.done()
            ]
            for task in pending_tasks:
                task.cancel()
            if pending_tasks:
                await asyncio.gather(*pending_tasks, return_exceptions=True)

        if source_formula is None and track_a_task is None and pinned_formula is not None:
            # Hydrate Step 2 lessons/beats from pinned formula when skipping video ingestion.
            self.db.update_run(
                run_id,
                lessons=pinned_formula.lessons,
                narrative_beats=pinned_formula.beat_map,
                source_language=pinned_formula.source_language or "vi",
            )
            self._emit(
                run_id,
                "lessons_ready",
                f"Áp dụng công thức đã ghim: '{pinned_formula.title}'.",
                step=2,
                status="running",
                data={
                    "formula_id": pinned_formula.id,
                    "category": pinned_formula.category,
                    "title": pinned_formula.title,
                    "lesson_count": len(pinned_formula.lessons),
                },
            )

        # Refresh run state
        run = self.db.get_run(run_id) or run

        # Track B2: Script Planning (reuse persisted shots on resume)
        shots = self.db.get_shots(run_id)
        if not shots:
            self._update_and_emit(
                run_id,
                "progress",
                "Đang lập kịch bản tiếng Việt & lọc chính sách TikTok Shop...",
                step=2,
                status="running",
            )
            top_formulas = self.db.get_top_formulas(prod_lock.category, limit=3)
            planned = await script_planner.plan_script(
                product_lock=prod_lock,
                source_formula=source_formula,
                pinned_formula=pinned_formula,
                top_formulas=top_formulas,
                agy=self.agy,
                video_model=run.video_model,
                user_note=run.extra_note or run.custom_product_note,
                custom_product_mode=bool(custom_photo_paths),
                demo_mode=demo_mode,
            )
            # Normalize shot_index to 0-based across DB, QA1/QA2, and REST API.
            shots = []
            for idx, s in enumerate(planned):
                s.run_id = run_id
                s.shot_index = idx
                s.status = "pending"
                shots.append(s)
            self.db.upsert_shots(run_id, shots)
            shots = self.db.get_shots(run_id)
            self._emit(
                run_id,
                "script_ready",
                f"Đã lập xong kịch bản {len(shots)} cảnh an toàn chính sách.",
                step=3,
                status="running",
                data={"shot_count": len(shots)},
            )

        # Flow project creation + character reference resolution
        flow_project_id = run.flow_project_id
        if not flow_project_id:
            flow_project_id = await eff_gflow.create_project(
                f"videolab-{run_id}", profile=run.profile_name
            )
            run = self.db.update_run(run_id, flow_project_id=flow_project_id)

        char_refs, _persona_desc = await product_lock.resolve_character_refs(
            mode=run.character_mode,
            run_dir=run_dir / "character",
            db=self.db,
            gflow=eff_gflow,
            project_id=flow_project_id,
            profile=run.profile_name,
            persona_hint=run.extra_note,
            character_id=run.character_id,
        )
        prod_refs = [Path(p) for p in prod_lock.reference_images if Path(p).is_file()]
        all_refs = [*prod_refs, *char_refs]
        qa_rules = self.db.list_qa_rules(category=prod_lock.category, enabled_only=True, limit=5)

        # Track B3: Step 3 Storyboard Frame Generation + Stage-1 QA + Self-Healing
        run = self._update_and_emit(
            run_id,
            "step_changed",
            f"Bước 3: Đang dựng {len(shots)} khung hình bằng Nano Banana 3...",
            step=3,
            status="running",
        )

        any_failed_stage1 = False
        frames_dir = run_dir / "frames"
        frames_dir.mkdir(parents=True, exist_ok=True)

        for shot in shots:
            if shot.frame_path and Path(shot.frame_path).is_file() and shot.qa1_result and shot.qa1_result.passed:
                continue

            frame_out = frames_dir / f"shot_{shot.shot_index:02d}.png"
            current_prompt = prompt_compiler.compile_nano3_prompt(
                shot=shot,
                product_lock=prod_lock,
                product_ref_count=len(prod_refs),
                char_ref_count=len(char_refs),
                qa_rules=qa_rules,
                has_speaking_lips=False,
            )
            motion_prompt = prompt_compiler.compile_motion_prompt(shot, lowered_motion=False)
            self.db.update_shot(
                run_id,
                shot.shot_index,
                image_prompt_en=current_prompt,
                motion_prompt_en=motion_prompt,
                status="generating_frame",
            )
            self._emit(
                run_id,
                "progress",
                f"Đang dựng frame Cảnh {shot.shot_index + 1}/{len(shots)} bằng Nano Banana 3...",
                step=3,
                status="running",
                data={"shot_index": shot.shot_index},
            )

            last_failed_qa1: QaStage1Result | None = None
            passed_shot = False
            for attempt_idx in range(MAX_STAGE1_RETRIES + 1):
                await eff_gflow.generate_image_i2i(
                    prompt=current_prompt,
                    refs=all_refs,
                    out_file=frame_out,
                    project_id=flow_project_id,
                    profile=run.profile_name,
                    model="nano3",
                    aspect="9:16",
                    shot_label=f"Cảnh {shot.shot_index + 1}",
                    product_name=prod_lock.product_name,
                )

                # In demo mode, simulate 1 self-healed Stage-1 retry on Shot 2 (index 2, "Cảnh 3").
                sim_fail = 1 if (demo_mode and shot.shot_index == 2 and attempt_idx == 0) else 0
                qa1 = await qa_auditor.audit_frame_stage1(
                    frame_path=frame_out,
                    product_lock=prod_lock,
                    shot=shot,
                    agy=self.agy,
                    demo_mode=demo_mode,
                    simulated_fail_count=sim_fail,
                )

                if qa1.passed:
                    passed_shot = True
                    if attempt_idx > 0 and last_failed_qa1 is not None and last_failed_qa1.patch_instruction.strip():
                        learned_rule = self.db.add_or_bump_qa_rule(
                            QaFixRule(
                                category=prod_lock.category,
                                failure_type=last_failed_qa1.failure_type or "qa1_retry",
                                rule_en=last_failed_qa1.patch_instruction.strip(),
                                source_note=f"Tự sửa thành công ở lượt {run_id}, Cảnh {shot.shot_index + 1}",
                            )
                        )
                        self._emit(
                            run_id,
                            "qa_rule_learned",
                            f"Đã rút kinh nghiệm sửa lỗi QA ở Cảnh {shot.shot_index + 1}.",
                            step=3,
                            status="running",
                            data={"rule_id": learned_rule.id, "category": learned_rule.category},
                        )

                    updated_shot = self.db.update_shot(
                        run_id,
                        shot.shot_index,
                        frame_path=str(frame_out),
                        image_prompt_en=current_prompt,
                        qa1_result=qa1,
                        qa1_retries=attempt_idx,
                        status="frame_ready",
                    )
                    self._emit(
                        run_id,
                        "shot_updated",
                        f"Cảnh {shot.shot_index + 1} đạt QA Chặng 1"
                        + (f" (tự sửa lần {attempt_idx + 1})." if attempt_idx > 0 else "."),
                        step=3,
                        status="running",
                        data={
                            "shot_index": shot.shot_index,
                            "qa1_retries": updated_shot.qa1_retries,
                            "passed": True,
                            "frame_url": f"/api/runs/{run_id}/media/frames/{frame_out.name}",
                        },
                    )
                    break

                last_failed_qa1 = qa1
                if attempt_idx < MAX_STAGE1_RETRIES:
                    self.db.update_shot(
                        run_id,
                        shot.shot_index,
                        frame_path=str(frame_out),
                        image_prompt_en=current_prompt,
                        qa1_result=qa1,
                        qa1_retries=attempt_idx + 1,
                        status="retrying_frame",
                    )
                    self._emit(
                        run_id,
                        "shot_qa_retry",
                        f"Cảnh {shot.shot_index + 1} chưa đạt QA Chặng 1 — tự vá prompt và dựng lại (lần {attempt_idx + 2})...",
                        step=3,
                        status="running",
                        data={
                            "shot_index": shot.shot_index,
                            "attempt": attempt_idx + 1,
                            "failure_type": qa1.failure_type,
                            "notes_vi": qa1.notes_vi,
                        },
                    )
                    current_prompt = prompt_compiler.compile_nano3_prompt(
                        shot=shot,
                        product_lock=prod_lock,
                        product_ref_count=len(prod_refs),
                        char_ref_count=len(char_refs),
                        qa_rules=qa_rules,
                        patch_instruction=qa1.patch_instruction,
                        has_speaking_lips=False,
                    )
                else:
                    self.db.update_shot(
                        run_id,
                        shot.shot_index,
                        frame_path=str(frame_out),
                        image_prompt_en=current_prompt,
                        qa1_result=qa1,
                        qa1_retries=MAX_STAGE1_RETRIES,
                        status="needs_frame_fix",
                    )
                    self._emit(
                        run_id,
                        "shot_qa_failed",
                        f"Cảnh {shot.shot_index + 1} vẫn trượt QA Chặng 1 sau {MAX_STAGE1_RETRIES} lần tự sửa.",
                        step=3,
                        status="running",
                        data={
                            "shot_index": shot.shot_index,
                            "failure_type": qa1.failure_type,
                            "notes_vi": qa1.notes_vi,
                        },
                    )

            if not passed_shot:
                any_failed_stage1 = True

        # Hard-stop gate before ANY video generation credits are spent.
        if any_failed_stage1:
            self._update_and_emit(
                run_id,
                "needs_frame_fix",
                "Dừng cứng ở Bước 3: có khung hình chưa đạt QA Chặng 1 sau 2 lần tự sửa. Không gọi tạo video để bảo vệ credit.",
                status="needs_frame_fix",
                step=3,
                qa_status="needs_frame_fix",
            )
            return

        # Optional Storyboard pause gate.
        run = self.db.get_run(run_id) or run
        if run.pause_at_step3:
            self._update_and_emit(
                run_id,
                "paused_step3",
                "Đã tạo xong Storyboard & đạt QA Chặng 1. Mời bạn xem lại hoặc sửa cảnh lẻ rồi bấm Tiếp tục.",
                status="paused_step3",
                step=3,
                qa_status="stage1_passed",
            )
            return

        await self._run_stage4_and_qa2_locked(run_id, demo_mode=demo_mode, eff_gflow=eff_gflow)

    async def continue_from_step3(self, run_id: str) -> None:
        """Continue from paused_step3 (or fixed needs_frame_fix) into Track B4 + Stage-2 QA."""
        async with self._run_lock(run_id):
            run = self.db.get_run(run_id)
            if run is None:
                raise KeyError(f"Run not found: {run_id}")
            shots = self.db.get_shots(run_id)
            if not shots:
                raise RunStateError("Chưa có cảnh storyboard nào để tiếp tục.")
            failing = [
                s.shot_index
                for s in shots
                if not s.frame_path or not Path(s.frame_path).is_file() or not (s.qa1_result and s.qa1_result.passed)
            ]
            if failing:
                raise RunStateError(
                    f"Cảnh {[i + 1 for i in failing]} chưa đạt QA Chặng 1 — vui lòng sửa trước khi tạo video."
                )

            demo_mode = run.run_mode == "demo"
            eff_gflow = self._effective_gflow(demo_mode)
            self._update_and_emit(
                run_id,
                "step_changed",
                "Tiếp tục sang Bước 4: Tạo giọng đọc, dựng clip & kiểm duyệt cuối...",
                status="running",
                step=4,
                error=None,
            )
            await self._run_stage4_and_qa2_locked(run_id, demo_mode=demo_mode, eff_gflow=eff_gflow)

    async def resume_run(self, run_id: str) -> None:
        """Resume an interrupted, paused, or partially completed run without redoing passed shots."""
        run = self.db.get_run(run_id)
        if run is None:
            raise KeyError(f"Run not found: {run_id}")
        if run.status == "paused_step3" and run.step == 3:
            await self.continue_from_step3(run_id)
            return
        await self.start_run(run_id)

    async def _run_stage4_and_qa2_locked(
        self,
        run_id: str,
        *,
        demo_mode: bool,
        eff_gflow: GflowRunner,
    ) -> None:
        run = self.db.get_run(run_id)
        if run is None:
            raise KeyError(f"Run not found: {run_id}")
        prod_lock = run.product_lock
        if prod_lock is None:
            raise RunStateError("Thiếu thông số khóa sản phẩm (ProductLockSpec).")

        shots = self.db.get_shots(run_id)
        run_dir = self._run_dir(run_id)
        tts_dir = run_dir / "tts"
        clips_dir = run_dir / "clips"
        out_dir = run_dir / "output"
        for d in (tts_dir, clips_dir, out_dir):
            d.mkdir(parents=True, exist_ok=True)

        flow_project_id = run.flow_project_id
        if not flow_project_id:
            flow_project_id = await eff_gflow.create_project(
                f"videolab-{run_id}", profile=run.profile_name
            )
            run = self.db.update_run(run_id, flow_project_id=flow_project_id)

        voice_id = self._resolve_voice_id(run)
        bgm_path, bgm_volume = self._resolve_bgm_path()

        self._update_and_emit(
            run_id,
            "step_changed",
            "Bước 4: Đang tạo giọng đọc tiếng Việt (TTS trước để khóa thời lượng clip)...",
            step=4,
            status="running",
        )

        # 1) TTS-first so real speech length sets clip duration
        for shot in shots:
            tts_out = tts_dir / f"shot_{shot.shot_index:02d}.wav"
            if shot.tts_path and Path(shot.tts_path).is_file():
                tts_out = Path(shot.tts_path)
                tts_sec = await asyncio.to_thread(voice_tts.probe_audio_duration, tts_out)
            else:
                tts_sec = await voice_tts.synthesize_shot_tts(
                    text=shot.script_vi,
                    out_path=tts_out,
                    voice_id=voice_id,
                    demo_mode=demo_mode,
                )
            target_dur = voice_tts.compute_target_duration(tts_sec, video_model=run.video_model)
            self.db.update_shot(
                run_id,
                shot.shot_index,
                tts_path=str(tts_out),
                duration_sec=float(target_dur),
            )

        # 2) Video clip generation (i2v)
        shots = self.db.get_shots(run_id)
        for shot in shots:
            if shot.clip_path and Path(shot.clip_path).is_file():
                continue
            if not shot.frame_path or not Path(shot.frame_path).is_file():
                raise RunStateError(f"Thiếu frame ảnh cho Cảnh {shot.shot_index + 1}.")

            clip_out = clips_dir / f"shot_{shot.shot_index:02d}.mp4"
            motion_prompt = shot.motion_prompt_en or prompt_compiler.compile_motion_prompt(
                shot, lowered_motion=False
            )
            dur_arg: int | None = (
                None
                if run.video_model == "veo-lite"
                else int(round(max(3, min(15, shot.duration_sec))))
            )
            self._emit(
                run_id,
                "progress",
                f"Đang dựng clip Cảnh {shot.shot_index + 1}/{len(shots)} ({run.video_model})...",
                step=4,
                status="running",
                data={"shot_index": shot.shot_index, "video_model": run.video_model},
            )
            await eff_gflow.generate_video_i2v(
                initial_frame=Path(shot.frame_path),
                prompt=motion_prompt,
                out_file=clip_out,
                project_id=flow_project_id,
                profile=run.profile_name,
                model=run.video_model,
                duration_sec=dur_arg,
                aspect="9:16",
            )
            self.db.update_shot(
                run_id,
                shot.shot_index,
                clip_path=str(clip_out),
                motion_prompt_en=motion_prompt,
                status="clip_ready",
            )
            self._emit(
                run_id,
                "shot_updated",
                f"Đã dựng xong clip Cảnh {shot.shot_index + 1}.",
                step=4,
                status="running",
                data={
                    "shot_index": shot.shot_index,
                    "clip_url": f"/api/runs/{run_id}/media/clips/{clip_out.name}",
                },
            )

        # 3) Assemble final MP4 + SRT + safe-zone ASS
        final_mp4 = out_dir / "final.mp4"
        final_srt = out_dir / "subtitles.srt"
        final_ass = out_dir / "subtitles.ass"

        async def _assemble() -> dict[str, Any]:
            current_shots = self.db.get_shots(run_id)
            clip_paths: list[Path] = []
            tts_paths: list[Path] = []
            for s in current_shots:
                if not s.clip_path or not Path(s.clip_path).is_file():
                    raise RuntimeError(f"Thiếu file clip cho Cảnh {s.shot_index + 1}.")
                if not s.tts_path or not Path(s.tts_path).is_file():
                    raise RuntimeError(f"Thiếu file giọng đọc cho Cảnh {s.shot_index + 1}.")
                clip_paths.append(Path(s.clip_path))
                tts_paths.append(Path(s.tts_path))
            return await asyncio.to_thread(
                assembler.assemble_final_video,
                clip_paths,
                tts_paths,
                [s.script_vi for s in current_shots],
                final_mp4,
                final_srt,
                final_ass,
                bgm_path,
                bgm_volume,
            )

        self._update_and_emit(
            run_id,
            "progress",
            "Đang ghép video 1080×1920, đồng bộ giọng đọc và đóng phụ đề an toàn TikTok...",
            step=4,
            status="running",
        )
        asm_info = await _assemble()
        self.db.update_run(
            run_id,
            output_mp4=str(final_mp4),
            output_srt=str(final_srt),
            output_ass=str(final_ass),
        )
        self._emit(
            run_id,
            "assembled",
            f"Đã ghép xong video final.mp4 ({asm_info.get('duration_sec', 0):.1f}s).",
            step=4,
            status="running",
            data={
                "output_mp4_url": f"/api/runs/{run_id}/media/output/final.mp4",
                "duration_sec": asm_info.get("duration_sec"),
            },
        )

        # 4) Stage-2 QA + Max 1 routed retry + Mandatory Re-Audit
        self._update_and_emit(
            run_id,
            "progress",
            "Đang kiểm duyệt Chặng 2 (hình ảnh, âm thanh, watermark & chính sách TikTok Shop)...",
            step=4,
            status="running",
        )
        srt_text = final_srt.read_text(encoding="utf-8")
        qa2 = await qa_auditor.audit_video_stage2(
            final_mp4, srt_text, prod_lock, self.agy, demo_mode=demo_mode
        )

        qa2_did_retry = False
        if not qa2.passed and qa2.retry_route != "none":
            qa2_did_retry = True
            current_shots = self.db.get_shots(run_id)
            valid_indices = {s.shot_index for s in current_shots}
            flagged = [idx for idx in qa2.flagged_shot_indices if idx in valid_indices]
            if not flagged:
                if qa2.retry_route in {"audio_policy", "edge_watermark"}:
                    flagged = [s.shot_index for s in current_shots]
                else:
                    flagged = [current_shots[0].shot_index]

            self._emit(
                run_id,
                "qa2_retry",
                f"QA Chặng 2 phát hiện vấn đề ({qa2.retry_route}) — đang tự động sửa 1 lượt và kiểm duyệt lại...",
                step=4,
                status="running",
                data={"retry_route": qa2.retry_route, "flagged_shot_indices": flagged},
            )
            await self._apply_stage2_retry_route(
                run=run,
                prod_lock=prod_lock,
                route=qa2.retry_route,
                target_indices=flagged,
                demo_mode=demo_mode,
                eff_gflow=eff_gflow,
                voice_id=voice_id,
            )
            await _assemble()
            srt_text = final_srt.read_text(encoding="utf-8")
            # Mandatory re-audit after routed retry
            qa2 = await qa_auditor.audit_video_stage2(
                final_mp4, srt_text, prod_lock, self.agy, demo_mode=demo_mode
            )

        await self._finalize_run_after_qa2(run_id, qa2, qa2_did_retry=qa2_did_retry)

    async def _apply_stage2_retry_route(
        self,
        *,
        run: RunRecord,
        prod_lock: Any,
        route: str,
        target_indices: list[int],
        demo_mode: bool,
        eff_gflow: GflowRunner,
        voice_id: str,
    ) -> None:
        shots_by_idx = {s.shot_index: s for s in self.db.get_shots(run.id)}
        run_dir = self._run_dir(run.id)
        flow_project_id = run.flow_project_id or f"demo-{run.id}"

        if route == "audio_policy":
            for idx in target_indices:
                shot = shots_by_idx.get(idx)
                if shot is None:
                    continue
                sanitized = policy_filter.sanitize_text_deterministic(shot.script_vi)
                tts_out = Path(shot.tts_path) if shot.tts_path else run_dir / "tts" / f"shot_{idx:02d}.wav"
                tts_sec = await voice_tts.synthesize_shot_tts(
                    text=sanitized,
                    out_path=tts_out,
                    voice_id=voice_id,
                    demo_mode=demo_mode,
                )
                target_dur = voice_tts.compute_target_duration(tts_sec, video_model=run.video_model)
                self.db.update_shot(
                    run.id,
                    idx,
                    script_vi=sanitized,
                    tts_path=str(tts_out),
                    duration_sec=float(target_dur),
                    qa2_retries=shot.qa2_retries + 1,
                )
            return

        if route == "edge_watermark":
            for idx in target_indices:
                shot = shots_by_idx.get(idx)
                if shot is None or not shot.clip_path or not Path(shot.clip_path).is_file():
                    continue
                clip_path = Path(shot.clip_path)
                await asyncio.to_thread(assembler.crop_edge_watermark, clip_path, clip_path)
                self.db.update_shot(run.id, idx, qa2_retries=shot.qa2_retries + 1)
            return

        if route == "frame_watermark":
            prod_refs = [Path(p) for p in prod_lock.reference_images if Path(p).is_file()]
            char_refs, _ = await product_lock.resolve_character_refs(
                mode=run.character_mode,
                run_dir=run_dir / "character",
                db=self.db,
                gflow=eff_gflow,
                project_id=flow_project_id,
                profile=run.profile_name,
                persona_hint=run.extra_note,
                character_id=run.character_id,
            )
            qa_rules = self.db.list_qa_rules(category=prod_lock.category, enabled_only=True, limit=5)
            for idx in target_indices:
                shot = shots_by_idx.get(idx)
                if shot is None:
                    continue
                frame_out = Path(shot.frame_path) if shot.frame_path else run_dir / "frames" / f"shot_{idx:02d}.png"
                clip_out = Path(shot.clip_path) if shot.clip_path else run_dir / "clips" / f"shot_{idx:02d}.mp4"
                patched_prompt = prompt_compiler.compile_nano3_prompt(
                    shot=shot,
                    product_lock=prod_lock,
                    product_ref_count=len(prod_refs),
                    char_ref_count=len(char_refs),
                    qa_rules=qa_rules,
                    patch_instruction=(
                        "Completely remove any watermark, logo, stamp, or platform badge anywhere inside the frame."
                    ),
                    has_speaking_lips=False,
                )
                await eff_gflow.generate_image_i2i(
                    prompt=patched_prompt,
                    refs=[*prod_refs, *char_refs],
                    out_file=frame_out,
                    project_id=flow_project_id,
                    profile=run.profile_name,
                    model="nano3",
                    aspect="9:16",
                    shot_label=f"Cảnh {idx + 1}",
                    product_name=prod_lock.product_name,
                )
                dur_arg = (
                    None
                    if run.video_model == "veo-lite"
                    else int(round(max(3, min(15, shot.duration_sec))))
                )
                await eff_gflow.generate_video_i2v(
                    initial_frame=frame_out,
                    prompt=shot.motion_prompt_en or prompt_compiler.compile_motion_prompt(shot),
                    out_file=clip_out,
                    project_id=flow_project_id,
                    profile=run.profile_name,
                    model=run.video_model,
                    duration_sec=dur_arg,
                    aspect="9:16",
                )
                self.db.update_shot(
                    run.id,
                    idx,
                    frame_path=str(frame_out),
                    clip_path=str(clip_out),
                    image_prompt_en=patched_prompt,
                    qa2_retries=shot.qa2_retries + 1,
                )
            return

        if route == "motion_morph":
            for idx in target_indices:
                shot = shots_by_idx.get(idx)
                if shot is None or not shot.frame_path or not Path(shot.frame_path).is_file():
                    continue
                clip_out = Path(shot.clip_path) if shot.clip_path else run_dir / "clips" / f"shot_{idx:02d}.mp4"
                low_motion_prompt = prompt_compiler.compile_motion_prompt(shot, lowered_motion=True)
                dur_arg = (
                    None
                    if run.video_model == "veo-lite"
                    else int(round(max(3, min(15, shot.duration_sec))))
                )
                await eff_gflow.generate_video_i2v(
                    initial_frame=Path(shot.frame_path),
                    prompt=low_motion_prompt,
                    out_file=clip_out,
                    project_id=flow_project_id,
                    profile=run.profile_name,
                    model=run.video_model,
                    duration_sec=dur_arg,
                    aspect="9:16",
                )
                self.db.update_shot(
                    run.id,
                    idx,
                    clip_path=str(clip_out),
                    motion_prompt_en=low_motion_prompt,
                    qa2_retries=shot.qa2_retries + 1,
                )

    async def _finalize_run_after_qa2(
        self,
        run_id: str,
        qa2: QaStage2Result,
        *,
        qa2_did_retry: bool,
    ) -> RunRecord:
        run = self.db.get_run(run_id)
        if run is None:
            raise KeyError(f"Run not found: {run_id}")
        shots = self.db.get_shots(run_id)
        flagged_set = set(qa2.flagged_shot_indices)
        win_awarded = run.win_score_awarded

        if qa2.hard_blocked:
            final_status = "policy_blocked"
            qa_status = "policy_blocked"
            msg = qa2.summary_vi or "QA Chặng 2 chặn xuất cứng do vi phạm chính sách hoặc watermark."
            for s in shots:
                self.db.update_shot(
                    run_id,
                    s.shot_index,
                    qa2_status="blocked" if (not flagged_set or s.shot_index in flagged_set) else "passed",
                    status="blocked" if (not flagged_set or s.shot_index in flagged_set) else "completed",
                )
        elif qa2.has_soft_warnings:
            final_status = "completed_with_warnings"
            qa_status = "warnings"
            msg = qa2.summary_vi or "Hoàn tất kèm cảnh báo mềm. Cần xác nhận nếu vẫn muốn xuất video."
            for s in shots:
                self.db.update_shot(
                    run_id,
                    s.shot_index,
                    qa2_status="warning" if s.shot_index in flagged_set else "passed",
                    status="warning" if s.shot_index in flagged_set else "completed",
                )
        else:
            final_status = "completed"
            qa_status = "passed"
            msg = qa2.summary_vi or "Hoàn tất! Video đạt kiểm duyệt Chặng 2 và sẵn sàng xuất."
            for s in shots:
                self.db.update_shot(run_id, s.shot_index, qa2_status="passed", status="completed")

            # Spec §5.5: +1 win_score when BOTH Stage-1 and Stage-2 pass on first attempt.
            first_try_qa = (
                (not qa2_did_retry)
                and all(s.qa1_retries == 0 for s in shots)
                and all(s.qa2_retries == 0 for s in shots)
            )
            target_formula_id = run.pinned_formula_id or run.learned_formula_id
            if first_try_qa and target_formula_id and run.win_score_awarded == 0:
                self.db.award_formula_score(target_formula_id, delta=1, first_try_qa=True)
                win_awarded = 1

        return self._update_and_emit(
            run_id,
            "run_completed",
            msg,
            status=final_status,
            step=4,
            qa_status=qa_status,
            qa2_result=qa2,
            win_score_awarded=win_awarded,
            error=None,
            data={
                "qa_status": qa_status,
                "hard_blocked": qa2.hard_blocked,
                "has_soft_warnings": qa2.has_soft_warnings,
                "win_score_awarded": win_awarded,
            },
        )

    # ------------------------------------------------------------------
    # Single-Shot Edit & Regenerate
    # ------------------------------------------------------------------

    async def regenerate_single_shot(
        self,
        run_id: str,
        shot_index: int,
        script_vi: str | None = None,
        background_vi: str | None = None,
        image_prompt_en: str | None = None,
        duration_sec: float | None = None,
    ) -> RunRecord:
        """Edit and re-render only one shot without mutating sibling shots."""
        async with self._run_lock(run_id):
            run = self.db.get_run(run_id)
            if run is None:
                raise KeyError(f"Run not found: {run_id}")
            if run.status in {"queued", "running"}:
                raise RunStateError("Không thể sửa cảnh khi lượt chạy đang xử lý.")
            prod_lock = run.product_lock
            if prod_lock is None:
                raise RunStateError("Chưa có thông số khóa sản phẩm để dựng lại cảnh.")

            shots = self.db.get_shots(run_id)
            target = next((s for s in shots if s.shot_index == shot_index), None)
            if target is None:
                raise KeyError(f"Shot not found: run_id={run_id}, shot_index={shot_index}")

            demo_mode = run.run_mode == "demo"
            eff_gflow = self._effective_gflow(demo_mode)
            run_dir = self._run_dir(run_id)
            flow_project_id = run.flow_project_id
            if not flow_project_id:
                flow_project_id = await eff_gflow.create_project(
                    f"videolab-{run_id}", profile=run.profile_name
                )
                run = self.db.update_run(run_id, flow_project_id=flow_project_id)

            script_changed = script_vi is not None and script_vi.strip() != target.script_vi
            new_script = script_vi.strip() if script_vi is not None else target.script_vi
            new_bg = background_vi.strip() if background_vi is not None else target.background_vi
            new_dur = (
                round(max(2.0, min(15.0, float(duration_sec))), 2)
                if duration_sec is not None
                else target.duration_sec
            )

            # Work on a copy so DB & prior media remain untouched on partial failure.
            draft = target.model_copy(
                update={
                    "script_vi": new_script,
                    "background_vi": new_bg,
                    "duration_sec": new_dur,
                }
            )

            prod_refs = [Path(p) for p in prod_lock.reference_images if Path(p).is_file()]
            char_refs, _ = await product_lock.resolve_character_refs(
                mode=run.character_mode,
                run_dir=run_dir / "character",
                db=self.db,
                gflow=eff_gflow,
                project_id=flow_project_id,
                profile=run.profile_name,
                persona_hint=run.extra_note,
                character_id=run.character_id,
            )
            qa_rules = self.db.list_qa_rules(category=prod_lock.category, enabled_only=True, limit=5)

            bg_changed = new_bg != (target.background_vi or "").strip()
            prompt_override = image_prompt_en.strip() if image_prompt_en is not None else ""
            use_override = bool(prompt_override) and not (
                bg_changed and prompt_override == (target.image_prompt_en or "").strip()
            )
            if use_override:
                eff_prompt = prompt_override
            else:
                eff_prompt = prompt_compiler.compile_nano3_prompt(
                    shot=draft,
                    product_lock=prod_lock,
                    product_ref_count=len(prod_refs),
                    char_ref_count=len(char_refs),
                    qa_rules=qa_rules,
                    has_speaking_lips=False,
                )

            frame_out = run_dir / "frames" / f"shot_{shot_index:02d}.png"
            frame_out.parent.mkdir(parents=True, exist_ok=True)

            is_step4_rebuild = (
                run.step == 4
                and bool(run.output_mp4)
                and run.status in {"completed", "completed_with_warnings", "policy_blocked"}
            )
            if is_step4_rebuild:
                for s in shots:
                    if s.shot_index == shot_index:
                        continue
                    if not s.clip_path or not Path(s.clip_path).is_file():
                        raise RunStateError(
                            f"Thiếu file clip của Cảnh {s.shot_index + 1}, không thể dựng lại video cuối."
                        )
                    if not s.tts_path or not Path(s.tts_path).is_file():
                        raise RunStateError(
                            f"Thiếu file giọng đọc của Cảnh {s.shot_index + 1}, không thể dựng lại video cuối."
                        )

            if is_step4_rebuild:
                with tempfile.TemporaryDirectory(prefix=f"regen_{shot_index}_", dir=str(run_dir)) as tmp:
                    tmp_dir = Path(tmp)
                    staged_frame = tmp_dir / f"shot_{shot_index:02d}.png"
                    await eff_gflow.generate_image_i2i(
                        prompt=eff_prompt,
                        refs=[*prod_refs, *char_refs],
                        out_file=staged_frame,
                        project_id=flow_project_id,
                        profile=run.profile_name,
                        model="nano3",
                        aspect="9:16",
                        shot_label=f"Cảnh {shot_index + 1}",
                        product_name=prod_lock.product_name,
                    )
                    qa1 = await qa_auditor.audit_frame_stage1(
                        frame_path=staged_frame,
                        product_lock=prod_lock,
                        shot=draft,
                        agy=self.agy,
                        demo_mode=demo_mode,
                        simulated_fail_count=0,
                    )
                    if not qa1.passed:
                        self._emit(
                            run_id,
                            "shot_qa_failed",
                            f"Bản sửa Cảnh {shot_index + 1} chưa đạt QA Chặng 1; giữ nguyên video trước đó.",
                            step=run.step,
                            status=run.status,
                            data={
                                "shot_index": shot_index,
                                "passed": False,
                                "notes_vi": qa1.notes_vi,
                            },
                        )
                        return self.db.get_run(run_id) or run

                    voice_id = self._resolve_voice_id(run)
                    staged_tts = tmp_dir / f"shot_{shot_index:02d}.wav"
                    tts_dest = run_dir / "tts" / f"shot_{shot_index:02d}.wav"
                    if script_changed or not target.tts_path or not Path(target.tts_path).is_file():
                        tts_sec = await voice_tts.synthesize_shot_tts(
                            text=new_script,
                            out_path=staged_tts,
                            voice_id=voice_id,
                            demo_mode=demo_mode,
                        )
                        use_tts_for_asm = staged_tts
                        commit_tts = True
                    else:
                        use_tts_for_asm = Path(target.tts_path)
                        tts_dest = use_tts_for_asm
                        tts_sec = await asyncio.to_thread(voice_tts.probe_audio_duration, use_tts_for_asm)
                        commit_tts = False

                    target_dur = voice_tts.compute_target_duration(tts_sec, video_model=run.video_model)
                    staged_clip = tmp_dir / f"shot_{shot_index:02d}.mp4"
                    clip_dest = run_dir / "clips" / f"shot_{shot_index:02d}.mp4"
                    motion_prompt = draft.motion_prompt_en or prompt_compiler.compile_motion_prompt(draft)
                    dur_arg = None if run.video_model == "veo-lite" else int(round(max(3, min(15, target_dur))))
                    await eff_gflow.generate_video_i2v(
                        initial_frame=staged_frame,
                        prompt=motion_prompt,
                        out_file=staged_clip,
                        project_id=flow_project_id,
                        profile=run.profile_name,
                        model=run.video_model,
                        duration_sec=dur_arg,
                        aspect="9:16",
                    )

                    # Build staged shot lists without touching persisted DB rows yet.
                    asm_clips: list[Path] = []
                    asm_tts: list[Path] = []
                    for s in shots:
                        if s.shot_index == shot_index:
                            asm_clips.append(staged_clip)
                            asm_tts.append(use_tts_for_asm)
                        else:
                            if not s.clip_path or not Path(s.clip_path).is_file():
                                raise RunStateError(f"Thiếu file clip của Cảnh {s.shot_index + 1}.")
                            if not s.tts_path or not Path(s.tts_path).is_file():
                                raise RunStateError(f"Thiếu file giọng đọc của Cảnh {s.shot_index + 1}.")
                            asm_clips.append(Path(s.clip_path))
                            asm_tts.append(Path(s.tts_path))
                    asm_scripts = [
                        new_script if s.shot_index == shot_index else s.script_vi
                        for s in shots
                    ]

                    staged_mp4 = tmp_dir / "final.mp4"
                    staged_srt = tmp_dir / "subtitles.srt"
                    staged_ass = tmp_dir / "subtitles.ass"
                    bgm_path, bgm_volume = self._resolve_bgm_path()
                    await asyncio.to_thread(
                        assembler.assemble_final_video,
                        asm_clips,
                        asm_tts,
                        asm_scripts,
                        staged_mp4,
                        staged_srt,
                        staged_ass,
                        bgm_path,
                        bgm_volume,
                    )
                    srt_text = staged_srt.read_text(encoding="utf-8")
                    qa2 = await qa_auditor.audit_video_stage2(
                        staged_mp4, srt_text, prod_lock, self.agy, demo_mode=demo_mode
                    )

                    # Commit staged media atomically only after full rebuild + QA2 succeeded.
                    out_dir = run_dir / "output"
                    out_dir.mkdir(parents=True, exist_ok=True)
                    tts_dest.parent.mkdir(parents=True, exist_ok=True)
                    clip_dest.parent.mkdir(parents=True, exist_ok=True)
                    os.replace(staged_frame, frame_out)
                    if commit_tts:
                        os.replace(staged_tts, tts_dest)
                    os.replace(staged_clip, clip_dest)
                    final_mp4 = out_dir / "final.mp4"
                    final_srt = out_dir / "subtitles.srt"
                    final_ass = out_dir / "subtitles.ass"
                    os.replace(staged_mp4, final_mp4)
                    os.replace(staged_srt, final_srt)
                    os.replace(staged_ass, final_ass)

                    self.db.update_shot(
                        run_id,
                        shot_index,
                        script_vi=new_script,
                        background_vi=new_bg,
                        duration_sec=float(target_dur),
                        image_prompt_en=eff_prompt,
                        motion_prompt_en=motion_prompt,
                        frame_path=str(frame_out),
                        tts_path=str(tts_dest),
                        clip_path=str(clip_dest),
                        qa1_result=qa1,
                        status="clip_ready",
                    )
                    self.db.update_run(
                        run_id,
                        output_mp4=str(final_mp4),
                        output_srt=str(final_srt),
                        output_ass=str(final_ass),
                        exported=False,
                    )
                    return await self._finalize_run_after_qa2(run_id, qa2, qa2_did_retry=True)

            # Step 3 single-shot edit: stage frame cleanly, swap on completion, reset exported if set.
            await eff_gflow.generate_image_i2i(
                prompt=eff_prompt,
                refs=[*prod_refs, *char_refs],
                out_file=frame_out,
                project_id=flow_project_id,
                profile=run.profile_name,
                model="nano3",
                aspect="9:16",
                shot_label=f"Cảnh {shot_index + 1}",
                product_name=prod_lock.product_name,
            )

            qa1 = await qa_auditor.audit_frame_stage1(
                frame_path=frame_out,
                product_lock=prod_lock,
                shot=draft,
                agy=self.agy,
                demo_mode=demo_mode,
                simulated_fail_count=0,
            )

            updated_fields: dict[str, Any] = {
                "script_vi": new_script,
                "background_vi": new_bg,
                "duration_sec": new_dur,
                "image_prompt_en": eff_prompt,
                "frame_path": str(frame_out),
                "qa1_result": qa1,
                "clip_path": None,
                "status": "frame_ready" if qa1.passed else "needs_frame_fix",
            }
            if script_changed:
                updated_fields["tts_path"] = None

            self.db.update_shot(run_id, shot_index, **updated_fields)
            if run.exported:
                self.db.update_run(run_id, exported=False)

            # At Step 3: promote needs_frame_fix back to paused_step3 once all shots pass QA1.
            refreshed_shots = self.db.get_shots(run_id)
            if run.status == "needs_frame_fix" and all(
                s.qa1_result
                and s.qa1_result.passed
                and s.frame_path
                and Path(s.frame_path).is_file()
                for s in refreshed_shots
            ):
                updated_run = self._update_and_emit(
                    run_id,
                    "paused_step3",
                    f"Đã sửa xong Cảnh {shot_index + 1}. Toàn bộ frame đạt QA Chặng 1 — bấm Tiếp tục để dựng video.",
                    status="paused_step3",
                    step=3,
                    qa_status="stage1_passed",
                    data={"shot_index": shot_index},
                )
                return updated_run

            self._emit(
                run_id,
                "shot_updated",
                f"Đã tạo lại Cảnh {shot_index + 1}"
                + (" (đạt QA Chặng 1)." if qa1.passed else " (vẫn cần chỉnh thêm)."),
                step=run.step,
                status=run.status,
                data={
                    "shot_index": shot_index,
                    "passed": qa1.passed,
                    "frame_url": f"/api/runs/{run_id}/media/frames/{frame_out.name}",
                },
            )
            return self.db.get_run(run_id) or run
