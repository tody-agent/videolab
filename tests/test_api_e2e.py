from __future__ import annotations

import asyncio
import io
import json
import shutil
import subprocess
import zipfile
from pathlib import Path
from typing import Any

import httpx
import pytest
from PIL import Image

from backend.config import AppConfig, load_config
from backend.db import Database
from backend.models import (
    ProductLockSpec,
    QaStage1Result,
    QaStage2Result,
    RunRecord,
    ShotSpec,
    TrendFormula,
)
from backend.pipeline import (
    agy_client,
    assembler,
    gflow_runner,
    ingestor,
    qa_auditor,
)


def _make_png_bytes(color: tuple[int, int, int] = (210, 140, 80), size: tuple[int, int] = (320, 480)) -> bytes:
    buf = io.BytesIO()
    Image.new("RGB", size, color=color).save(buf, format="PNG")
    return buf.getvalue()


def _ffprobe_video_info(path: Path) -> dict[str, Any]:
    ffprobe = shutil.which("ffprobe")
    assert ffprobe is not None, "ffprobe must be installed"
    proc = subprocess.run(
        [
            ffprobe,
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            str(path),
        ],
        capture_output=True,
        text=True,
        check=True,
    )
    data = json.loads(proc.stdout)
    streams = data.get("streams") or []
    video = next(s for s in streams if s.get("codec_type") == "video")
    audio = next((s for s in streams if s.get("codec_type") == "audio"), None)
    return {
        "width": int(video["width"]),
        "height": int(video["height"]),
        "video_codec": video["codec_name"],
        "has_audio": audio is not None,
        "duration": float(data["format"]["duration"]),
    }


def _make_test_env(
    tmp_path: Path,
    *,
    agy: agy_client.AgyClient | None = None,
    gflow: gflow_runner.GflowRunner | None = None,
    seed_defaults: bool = True,
) -> tuple[AppConfig, Database, Any, Any]:
    from backend.app import create_app
    from backend.pipeline.orchestrator import PipelineOrchestrator

    cfg = load_config(tmp_path)
    cfg.ensure_dirs()
    db = Database(cfg.db_path, characters_dir=cfg.characters_dir, seed_defaults=seed_defaults)
    agy_inst = agy or agy_client.AgyClient(cache_dir=cfg.cache_dir / "agy")
    gflow_inst = gflow or gflow_runner.GflowRunner(demo_mode=True)
    orch = PipelineOrchestrator(cfg, db, agy_inst, gflow_inst)
    app = create_app(config=cfg, db=db, orchestrator=orch)
    return cfg, db, orch, app


async def _wait_for_terminal_run(
    client: httpx.AsyncClient,
    run_id: str,
    target_statuses: set[str] | None = None,
    timeout_sec: float = 90.0,
) -> dict[str, Any]:
    targets = target_statuses or {
        "completed",
        "completed_with_warnings",
        "policy_blocked",
        "needs_frame_fix",
        "paused_step3",
        "failed",
        "cancelled",
    }
    loop = asyncio.get_running_loop()
    deadline = loop.time() + timeout_sec
    last_payload: dict[str, Any] = {}
    while loop.time() < deadline:
        resp = await client.get(f"/api/runs/{run_id}")
        assert resp.status_code == 200, resp.text
        last_payload = resp.json()
        if last_payload["status"] in targets:
            return last_payload
        await asyncio.sleep(0.15)
    raise AssertionError(
        f"Timed out waiting for run {run_id} to reach {targets}; last status={last_payload.get('status')} error={last_payload.get('error')}"
    )


async def test_full_1link_demo_run_produces_playable_mp4_and_learns_formula(
    tmp_path: Path,
) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            create_resp = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@beautyshop/video/740000111222",
                    "run_mode": "demo",
                    "pause_at_step3": False,
                },
            )
            assert create_resp.status_code in (200, 201, 202), create_resp.text
            created = create_resp.json()
            run_id = created["id"]

            finished = await _wait_for_terminal_run(client, run_id, timeout_sec=90.0)
            assert finished["status"] == "completed", finished
            assert finished["step"] == 4
            assert len(finished["shots"]) == 4
            assert [s["shot_index"] for s in finished["shots"]] == [0, 1, 2, 3]

            # Demo simulates 1 self-healed Stage-1 retry on Shot 2 (0-based index 2, "Cảnh 3")
            shot2 = finished["shots"][2]
            assert shot2["qa1_retries"] >= 1
            assert shot2["qa1_result"]["passed"] is True
            assert finished["shots"][0]["qa1_retries"] == 0
            assert finished["shots"][1]["qa1_retries"] == 0
            assert finished["shots"][3]["qa1_retries"] == 0

            # Learned QA fix rule persisted from the self-healed retry
            rules_resp = await client.get("/api/library/qa-rules")
            assert rules_resp.status_code == 200
            rules = rules_resp.json()
            assert len(rules) >= 1
            assert rules[0]["enabled"] is True

            # Learned trend formula persisted with 4 lessons
            learned_id = finished["learned_formula_id"]
            assert learned_id
            formulas_resp = await client.get("/api/library/formulas")
            assert formulas_resp.status_code == 200
            formulas = formulas_resp.json()
            learned = next(f for f in formulas if f["id"] == learned_id)
            assert len(learned["lessons"]) == 4
            # Because Shot 2 simulated a Stage-1 retry, first-try +1 win_score is NOT awarded in demo
            assert learned["win_score"] == 0
            assert finished["win_score_awarded"] == 0

            # Real playable 1080x1920 MP4 served over HTTP
            mp4_resp = await client.get(f"/api/runs/{run_id}/media/output/final.mp4")
            assert mp4_resp.status_code == 200
            saved_mp4 = tmp_path / "downloaded_final.mp4"
            saved_mp4.write_bytes(mp4_resp.content)
            info = _ffprobe_video_info(saved_mp4)
            assert info["width"] == 1080
            assert info["height"] == 1920
            assert info["video_codec"] == "h264"
            assert info["has_audio"] is True
            assert info["duration"] > 10.0

            # ASS captions enforce TikTok safe zone
            ass_resp = await client.get(f"/api/runs/{run_id}/media/output/subtitles.ass")
            assert ass_resp.status_code == 200
            assert "440" in ass_resp.text and "170" in ass_resp.text

            # Clips bundle ZIP works
            zip_resp = await client.get(f"/api/runs/{run_id}/bundle.zip")
            assert zip_resp.status_code == 200
            with zipfile.ZipFile(io.BytesIO(zip_resp.content)) as zf:
                names = set(zf.namelist())
                assert "subtitles.srt" in names
                assert len([n for n in names if n.endswith(".mp4")]) == 4

            # Clean export awards +2 win_score exactly once (no double award on repeat)
            exp1 = await client.post(f"/api/runs/{run_id}/export", json={"allow_warning": False})
            assert exp1.status_code == 200, exp1.text
            exp1_data = exp1.json()
            assert exp1_data["win_score_delta"] == 2
            assert exp1_data["download_url"] == f"/api/runs/{run_id}/media/output/final.mp4"

            learned_after = db.get_trend_formula(learned_id)
            assert learned_after is not None
            assert learned_after.win_score == 2

            exp2 = await client.post(f"/api/runs/{run_id}/export", json={"allow_warning": False})
            assert exp2.status_code == 200
            assert exp2.json()["win_score_delta"] == 0
            assert db.get_trend_formula(learned_id).win_score == 2

            await orch.shutdown()
    finally:
        db.close()


async def test_stage1_exhaustion_hard_stops_without_video_calls(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    video_calls = 0

    class SpyGflow(gflow_runner.GflowRunner):
        async def generate_video_i2v(self, *args: Any, **kwargs: Any) -> Path:
            nonlocal video_calls
            video_calls += 1
            return await super().generate_video_i2v(*args, **kwargs)

    shot0_qa_attempts = 0
    real_audit_s1 = qa_auditor.audit_frame_stage1

    async def failing_shot0_qa(*args: Any, **kwargs: Any) -> QaStage1Result:
        nonlocal shot0_qa_attempts
        shot = kwargs.get("shot") or args[2]
        if shot.shot_index == 0:
            shot0_qa_attempts += 1
            return QaStage1Result(
                passed=False,
                product_identity=62.0,
                label_visible=True,
                label_text_legibility=50.0,
                scale_accuracy=70.0,
                anatomy_and_artifacts=True,
                policy_visual_clean=True,
                failure_type="label_text_legibility",
                notes_vi="Nhãn sản phẩm bị mờ nghiêm trọng.",
                patch_instruction="Focus sharply on the front label.",
            )
        return await real_audit_s1(*args, **kwargs)

    monkeypatch.setattr(qa_auditor, "audit_frame_stage1", failing_shot0_qa)

    cfg, db, orch, app = _make_test_env(tmp_path, gflow=SpyGflow(demo_mode=True))
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            resp = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@shop/video/740000999888",
                    "run_mode": "demo",
                    "pause_at_step3": False,
                },
            )
            assert resp.status_code in (200, 201, 202)
            run_id = resp.json()["id"]

            stopped = await _wait_for_terminal_run(client, run_id, timeout_sec=60.0)
            assert stopped["status"] == "needs_frame_fix"
            assert stopped["step"] == 3
            assert shot0_qa_attempts == 3
            assert video_calls == 0
            assert stopped["shots"][0]["qa1_result"]["passed"] is False
            await orch.shutdown()
    finally:
        db.close()


async def test_pause_step3_edit_regenerate_and_continue(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            resp = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@shop/video/740000222333",
                    "run_mode": "demo",
                    "pause_at_step3": True,
                },
            )
            assert resp.status_code in (200, 201, 202)
            run_id = resp.json()["id"]

            paused = await _wait_for_terminal_run(client, run_id, timeout_sec=60.0)
            assert paused["status"] == "paused_step3"
            assert paused["step"] == 3
            assert len(paused["shots"]) == 4

            before_shots = {s["shot_index"]: s for s in paused["shots"]}
            before_mtimes = {
                idx: Path(s["frame_path"]).stat().st_mtime_ns
                for idx, s in before_shots.items()
            }

            regen_resp = await client.post(
                f"/api/runs/{run_id}/shots/1/regenerate",
                json={
                    "script_vi": "Cảnh hai đã được sửa tay gọn gàng hơn nhé.",
                    "background_vi": "Bàn đá cẩm thạch trắng cạnh cửa sổ sáng",
                },
            )
            assert regen_resp.status_code == 200, regen_resp.text
            after_regen = regen_resp.json()
            after_shots = {s["shot_index"]: s for s in after_regen["shots"]}

            assert after_shots[1]["script_vi"] == "Cảnh hai đã được sửa tay gọn gàng hơn nhé."
            assert after_shots[1]["background_vi"] == "Bàn đá cẩm thạch trắng cạnh cửa sổ sáng"
            for untouched in (0, 2, 3):
                assert after_shots[untouched]["script_vi"] == before_shots[untouched]["script_vi"]
                assert after_shots[untouched]["background_vi"] == before_shots[untouched]["background_vi"]
                assert Path(after_shots[untouched]["frame_path"]).stat().st_mtime_ns == before_mtimes[untouched]

            cont_resp = await client.post(f"/api/runs/{run_id}/continue")
            assert cont_resp.status_code in (200, 202), cont_resp.text
            assert cont_resp.json()["status"] == "running"

            done = await _wait_for_terminal_run(
                client,
                run_id,
                target_statuses={"completed", "completed_with_warnings", "policy_blocked", "failed", "needs_frame_fix"},
                timeout_sec=90.0,
            )
            assert done["status"] == "completed"
            assert done["step"] == 4
            assert done["output_mp4"] is not None
            await orch.shutdown()
    finally:
        db.close()


async def test_stage2_policy_block_and_soft_warning_export_gate(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Mode toggle per run via source_url marker
    async def stub_stage2(
        final_mp4: Path,
        srt_text: str,
        product_lock: ProductLockSpec,
        agy: agy_client.AgyClient,
        demo_mode: bool = False,
    ) -> QaStage2Result:
        if "blocked-run" in str(final_mp4.parent.parent) or "BLOCKED" in product_lock.product_name:
            return QaStage2Result(
                passed=False,
                temporal_product_consistency=True,
                audio_policy_clean=False,
                watermark_free=True,
                visual_flow_and_pacing=True,
                retry_route="audio_policy",
                hard_blocked=True,
                has_soft_warnings=False,
                flagged_shot_indices=[0],
                issues_vi=["Vi phạm chính sách cam kết tuyệt đối."],
                summary_vi="Chặn xuất cứng do lời thoại vi phạm chính sách.",
            )
        return QaStage2Result(
            passed=False,
            temporal_product_consistency=False,
            audio_policy_clean=True,
            watermark_free=True,
            visual_flow_and_pacing=True,
            retry_route="motion_morph",
            hard_blocked=False,
            has_soft_warnings=True,
            flagged_shot_indices=[1],
            issues_vi=["Sản phẩm rung nhẹ khi xoay tay ở cảnh 2."],
            summary_vi="Cảnh báo mềm về chuyển động ở cảnh 2.",
        )

    monkeypatch.setattr(qa_auditor, "audit_video_stage2", stub_stage2)

    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            # 1) Hard policy block -> 409 even when allow_warning=True
            r_blk = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@shop/video/740000333111",
                    "custom_product_note": "BLOCKED Serum",
                    "run_mode": "demo",
                },
            )
            assert r_blk.status_code in (200, 201, 202)
            blk_id = r_blk.json()["id"]
            blk_done = await _wait_for_terminal_run(client, blk_id, timeout_sec=90.0)
            assert blk_done["status"] == "policy_blocked"

            exp_blk = await client.post(
                f"/api/runs/{blk_id}/export",
                json={"allow_warning": True},
            )
            assert exp_blk.status_code == 409

            # 2) Soft warning -> 409 without allow_warning, 200 with allow_warning=True, +0 win_score
            r_warn = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@shop/video/740000333222",
                    "custom_product_note": "Serum Dịu Nhẹ",
                    "run_mode": "demo",
                },
            )
            assert r_warn.status_code in (200, 201, 202)
            warn_id = r_warn.json()["id"]
            warn_done = await _wait_for_terminal_run(client, warn_id, timeout_sec=90.0)
            assert warn_done["status"] == "completed_with_warnings"

            formula_id = warn_done["learned_formula_id"]
            before_score = db.get_trend_formula(formula_id).win_score

            exp_denied = await client.post(
                f"/api/runs/{warn_id}/export",
                json={"allow_warning": False},
            )
            assert exp_denied.status_code == 409

            exp_ok = await client.post(
                f"/api/runs/{warn_id}/export",
                json={"allow_warning": True},
            )
            assert exp_ok.status_code == 200
            assert exp_ok.json()["win_score_delta"] == 0
            assert exp_ok.json()["warning_confirmed"] is True
            assert db.get_trend_formula(formula_id).win_score == before_score

            await orch.shutdown()
    finally:
        db.close()


async def test_pinned_formula_with_custom_product_photos_skips_url_download(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    ingest_called = False

    async def fail_ingest(*args: Any, **kwargs: Any) -> dict[str, Any]:
        nonlocal ingest_called
        ingest_called = True
        raise AssertionError("ingestor.ingest_source must NOT be called")

    monkeypatch.setattr(ingestor, "ingest_source", fail_ingest)

    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        pinned = db.list_trend_formulas()[0]
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            png1 = _make_png_bytes((240, 200, 160))
            png2 = _make_png_bytes((220, 180, 140))
            resp = await client.post(
                "/api/runs",
                data={
                    "pinned_formula_id": pinned.id,
                    "custom_product_note": "Kem Chống Nắng SPF50+ PA++++",
                    "character_mode": "auto_pov",
                    "run_mode": "demo",
                },
                files=[
                    ("custom_product_photos", ("front.png", png1, "image/png")),
                    ("custom_product_photos", ("side.png", png2, "image/png")),
                ],
            )
            assert resp.status_code in (200, 201, 202), resp.text
            run_id = resp.json()["id"]

            done = await _wait_for_terminal_run(client, run_id, timeout_sec=90.0)
            assert done["status"] == "completed", done
            assert done["step"] == 4
            assert done["pinned_formula_id"] == pinned.id
            assert ingest_called is False
            assert done["product_lock"]["source_origin"] == "custom_upload"
            assert len(done["lessons"]) == len(pinned.lessons)
            await orch.shutdown()
    finally:
        db.close()


async def test_media_endpoint_blocks_path_traversal(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        run = db.create_run({"source_url": "https://www.tiktok.com/@u/video/1", "run_mode": "demo"})
        out_dir = cfg.runs_dir / run.id / "output"
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "ok.txt").write_text("ok", encoding="utf-8")

        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            for bad_path in (
                f"/api/runs/{run.id}/media/output/../db.sqlite",
                f"/api/runs/{run.id}/media/output/%2e%2e/videolab.db",
                f"/api/runs/{run.id}/media/output/%2e%2e%2f%2e%2e%2fvideolab.db",
                f"/api/runs/{run.id}/media/output/..%5C..%5Cvideolab.db",
                f"/api/runs/{run.id}/media/unknown_kind/ok.txt",
            ):
                resp = await client.get(bad_path)
                assert resp.status_code in (400, 403, 404), (bad_path, resp.status_code)

            ok_resp = await client.get(f"/api/runs/{run.id}/media/output/ok.txt")
            assert ok_resp.status_code == 200
            assert ok_resp.text == "ok"
            await orch.shutdown()
    finally:
        db.close()


async def test_health_preflight_settings_and_library_endpoints(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            h = await client.get("/api/health")
            assert h.status_code == 200
            assert h.json()["status"] == "ok"

            pf = await client.get("/api/preflight")
            assert pf.status_code == 200
            pf_json = pf.json()
            assert "ffmpeg" in pf_json and "gflow" in pf_json and "agy" in pf_json
            assert "yt_dlp" in pf_json

            s_get = await client.get("/api/settings")
            assert s_get.status_code == 200
            assert s_get.json()["default_video_model"] == "omni-1.2"

            s_put = await client.put(
                "/api/settings",
                json={
                    **s_get.json(),
                    "default_video_model": "veo-lite",
                    "agy_model": "gemini-3-flash",
                    "default_profile": "shop2",
                    "profiles": ["default", "shop2"],
                },
            )
            assert s_put.status_code == 200
            assert s_put.json()["default_video_model"] == "veo-lite"
            assert orch.agy.model == "gemini-3-flash"

            # Formulas search + category filter
            all_f = await client.get("/api/library/formulas")
            assert all_f.status_code == 200
            assert len(all_f.json()) == 3
            cos_f = await client.get("/api/library/formulas", params={"category": "Mỹ phẩm"})
            assert cos_f.status_code == 200
            assert all(f["category"] == "Mỹ phẩm" for f in cos_f.json())

            # QA rules toggle
            from backend.models import QaFixRule

            rule = db.add_or_bump_qa_rule(
                QaFixRule(
                    category="Mỹ phẩm",
                    failure_type="scale_accuracy",
                    rule_en="Keep bottle proportional to adult palm.",
                    source_note="manual test",
                )
            )
            rules_res = await client.get("/api/library/qa-rules")
            assert rules_res.status_code == 200
            assert any(r["id"] == rule.id for r in rules_res.json())

            patch_res = await client.patch(
                f"/api/library/qa-rules/{rule.id}",
                json={"enabled": False},
            )
            assert patch_res.status_code == 200
            assert patch_res.json()["enabled"] is False
            await orch.shutdown()
    finally:
        db.close()


async def test_characters_crud_multipart_and_avatar_media_guard(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            initial = await client.get("/api/characters")
            assert initial.status_code == 200
            assert len(initial.json()) == 3
            linh = initial.json()[0]
            avatar_resp = await client.get(linh["face_url"])
            assert avatar_resp.status_code == 200

            create_resp = await client.post(
                "/api/characters",
                data={
                    "name": "Mai",
                    "notes": "Review đồ gia dụng nhẹ nhàng",
                    "voice_id": "vi-VN-HoaiMyNeural",
                },
                files={
                    "face_file": ("mai_face.png", _make_png_bytes((230, 200, 190)), "image/png"),
                    "body_file": ("mai_body.png", _make_png_bytes((190, 200, 220)), "image/png"),
                },
            )
            assert create_resp.status_code == 201, create_resp.text
            mai = create_resp.json()
            assert mai["name"] == "Mai"
            assert mai["face_url"] and mai["body_url"]

            face_res = await client.get(mai["face_url"])
            assert face_res.status_code == 200
            bad_kind = await client.get(f"/api/characters/{mai['id']}/media/..%2fvideolab.db")
            assert bad_kind.status_code in (400, 403, 404)

            del_resp = await client.delete(f"/api/characters/{mai['id']}")
            assert del_resp.status_code == 200
            after_del = await client.get("/api/characters")
            assert all(c["id"] != mai["id"] for c in after_del.json())
            await orch.shutdown()
    finally:
        db.close()


async def test_sse_events_replay_and_startup_interrupted_run_recovery(tmp_path: Path) -> None:
    from backend.app import create_app
    from backend.pipeline.orchestrator import PipelineOrchestrator

    cfg = load_config(tmp_path)
    cfg.ensure_dirs()
    db = Database(cfg.db_path, characters_dir=cfg.characters_dir, seed_defaults=True)
    try:
        stale_running = db.create_run(
            {"source_url": "https://www.tiktok.com/@u/video/111", "status": "running", "step": 2}
        )
        stale_queued = db.create_run(
            {"source_url": "https://www.tiktok.com/@u/video/222", "status": "queued", "step": 1}
        )
        stale_paused = db.create_run(
            {"source_url": "https://www.tiktok.com/@u/video/333", "status": "paused_step3", "step": 3}
        )

        orch = PipelineOrchestrator(
            cfg, db, agy_client.AgyClient(cache_dir=cfg.cache_dir), gflow_runner.GflowRunner(demo_mode=True)
        )
        app = create_app(config=cfg, db=db, orchestrator=orch)

        # Trigger lifespan startup recovery cleanly
        async with app.router.lifespan_context(app):
            r_run = db.get_run(stale_running.id)
            r_que = db.get_run(stale_queued.id)
            r_pau = db.get_run(stale_paused.id)
            assert r_run.status == "failed"
            assert (r_run.error or "").startswith("interrupted:")
            assert r_que.status == "failed"
            assert (r_que.error or "").startswith("interrupted:")
            # Paused at step 3 stays paused waiting for user action
            assert r_pau.status == "paused_step3"

            transport = httpx.ASGITransport(app=app)
            async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
                rec = await client.get(f"/api/runs/{stale_running.id}")
                assert rec.status_code == 200
                assert rec.json()["interrupted"] is True

                # Run a demo job and verify SSE replay works AFTER completion
                create_resp = await client.post(
                    "/api/runs",
                    json={
                        "source_url": "https://www.tiktok.com/@u/video/740000444555",
                        "run_mode": "demo",
                        "pause_at_step3": True,
                    },
                )
                run_id = create_resp.json()["id"]
                await _wait_for_terminal_run(client, run_id, timeout_sec=60.0)

                async with client.stream("GET", f"/api/runs/{run_id}/events") as sse_resp:
                    assert sse_resp.status_code == 200
                    assert "text/event-stream" in sse_resp.headers["content-type"]
                    body = (await sse_resp.aread()).decode("utf-8")
                assert "data:" in body
                assert "lessons_ready" in body or "product_lock_ready" in body
                assert "paused_step3" in body

                await orch.shutdown()
    finally:
        db.close()


async def test_auto_mode_fails_loudly_when_clis_missing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    real_which = shutil.which
    monkeypatch.setattr(
        shutil,
        "which",
        lambda name: None if name in {"gflow", "agy"} else real_which(name),
    )

    cfg = load_config(tmp_path)
    cfg.ensure_dirs()
    db = Database(cfg.db_path, characters_dir=cfg.characters_dir, seed_defaults=True)
    try:
        from backend.app import create_app
        from backend.pipeline.orchestrator import PipelineOrchestrator

        agy = agy_client.AgyClient(cache_dir=cfg.cache_dir / "agy")
        gflow = gflow_runner.GflowRunner(demo_mode=False)
        orch = PipelineOrchestrator(cfg, db, agy, gflow)
        app = create_app(config=cfg, db=db, orchestrator=orch)

        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            resp = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@u/video/740000555666",
                    "run_mode": "auto",
                },
            )
            assert resp.status_code in (200, 201, 202)
            run_id = resp.json()["id"]
            failed = await _wait_for_terminal_run(client, run_id, timeout_sec=15.0)
            assert failed["status"] == "failed"
            assert "gflow" in (failed["error"] or "").lower() or "agy" in (failed["error"] or "").lower()
            await orch.shutdown()
    finally:
        db.close()


async def test_stage2_routed_retries_audio_edge_and_motion(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    crop_calls: list[Path] = []
    real_crop = assembler.crop_edge_watermark

    def spy_crop(clip_in: Path, clip_out: Path) -> Path:
        crop_calls.append(clip_in)
        return real_crop(clip_in, clip_out)

    monkeypatch.setattr(assembler, "crop_edge_watermark", spy_crop)

    qa2_attempts = 0

    async def route_once_edge_then_pass(
        final_mp4: Path,
        srt_text: str,
        product_lock: ProductLockSpec,
        agy: agy_client.AgyClient,
        demo_mode: bool = False,
    ) -> QaStage2Result:
        nonlocal qa2_attempts
        qa2_attempts += 1
        if qa2_attempts == 1:
            return QaStage2Result(
                passed=False,
                temporal_product_consistency=True,
                audio_policy_clean=True,
                watermark_free=False,
                visual_flow_and_pacing=True,
                retry_route="edge_watermark",
                hard_blocked=True,
                has_soft_warnings=False,
                flagged_shot_indices=[0],
                issues_vi=["Phát hiện watermark nhỏ ở mép khung hình cảnh 1."],
                summary_vi="Cần crop nhẹ mép cảnh 1.",
            )
        return QaStage2Result(
            passed=True,
            temporal_product_consistency=True,
            audio_policy_clean=True,
            watermark_free=True,
            visual_flow_and_pacing=True,
            retry_route="none",
            hard_blocked=False,
            has_soft_warnings=False,
            summary_vi="Đã sạch watermark sau khi crop và tái kiểm duyệt.",
        )

    monkeypatch.setattr(qa_auditor, "audit_video_stage2", route_once_edge_then_pass)

    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            resp = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@shop/video/740000777888",
                    "run_mode": "demo",
                },
            )
            run_id = resp.json()["id"]
            done = await _wait_for_terminal_run(client, run_id, timeout_sec=90.0)
            assert done["status"] == "completed"
            assert qa2_attempts == 2
            assert len(crop_calls) == 1
            assert done["shots"][0]["qa2_retries"] == 1
            assert done["win_score_awarded"] == 0  # Retried Stage 2 => no first-try +1
            await orch.shutdown()
    finally:
        db.close()


async def test_spa_fallback_does_not_swallow_api_404(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        cfg.frontend_dist_dir.mkdir(parents=True, exist_ok=True)
        (cfg.frontend_dist_dir / "index.html").write_text("<html><body>VideoLab SPA</body></html>", encoding="utf-8")
        # Rebuild app after dist exists
        from backend.app import create_app

        spa_app = create_app(config=cfg, db=db, orchestrator=orch)
        transport = httpx.ASGITransport(app=spa_app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            root = await client.get("/")
            assert root.status_code == 200
            assert "VideoLab SPA" in root.text

            route = await client.get("/library/trends")
            assert route.status_code == 200
            assert "VideoLab SPA" in route.text

            missing_api = await client.get("/api/does-not-exist")
            assert missing_api.status_code == 404
            await orch.shutdown()
    finally:
        db.close()


async def test_first_try_qa_awards_plus_1_and_clean_export_awards_plus_2(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Stub stage1 & stage2 to pass cleanly on attempt 0 without simulated demo retry.
    async def clean_s1(*args: Any, **kwargs: Any) -> QaStage1Result:
        return QaStage1Result(
            passed=True,
            product_identity=97.0,
            label_visible=True,
            label_text_legibility=94.0,
            scale_accuracy=95.0,
            anatomy_and_artifacts=True,
            policy_visual_clean=True,
        )

    async def clean_s2(*args: Any, **kwargs: Any) -> QaStage2Result:
        return QaStage2Result(
            passed=True,
            temporal_product_consistency=True,
            audio_policy_clean=True,
            watermark_free=True,
            visual_flow_and_pacing=True,
            retry_route="none",
            hard_blocked=False,
            has_soft_warnings=False,
        )

    monkeypatch.setattr(qa_auditor, "audit_frame_stage1", clean_s1)
    monkeypatch.setattr(qa_auditor, "audit_video_stage2", clean_s2)

    class FastGflow(gflow_runner.GflowRunner):
        async def generate_video_i2v(self, *args: Any, **kwargs: Any) -> Path:
            out_file = Path(kwargs["out_file"])
            out_file.parent.mkdir(parents=True, exist_ok=True)
            out_file.write_bytes(b"fake-clip")
            return out_file

    def fast_assemble(clips, tts_files, scripts, out_mp4, out_srt, out_ass, bgm_path=None, bgm_volume=0.14):
        Path(out_mp4).parent.mkdir(parents=True, exist_ok=True)
        Path(out_mp4).write_bytes(b"fake-final-mp4")
        Path(out_srt).write_text("1\n00:00:00,000 --> 00:00:02,000\nXin chào\n", encoding="utf-8")
        Path(out_ass).write_text("[Script Info]\nMarginV: 440\n", encoding="utf-8")
        return {"duration_sec": 16.0}

    monkeypatch.setattr(assembler, "assemble_final_video", fast_assemble)

    cfg, db, orch, app = _make_test_env(tmp_path, gflow=FastGflow(demo_mode=True))
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            resp = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@shop/video/740000123456",
                    "run_mode": "demo",
                },
            )
            run_id = resp.json()["id"]
            done = await _wait_for_terminal_run(client, run_id, timeout_sec=60.0)
            assert done["status"] == "completed"
            assert done["win_score_awarded"] == 1

            learned_id = done["learned_formula_id"]
            assert db.get_trend_formula(learned_id).win_score == 1

            exp = await client.post(f"/api/runs/{run_id}/export", json={"allow_warning": False})
            assert exp.status_code == 200
            assert exp.json()["win_score_delta"] == 2
            assert db.get_trend_formula(learned_id).win_score == 3
            await orch.shutdown()
    finally:
        db.close()


async def test_audio_policy_and_motion_morph_retry_routes(tmp_path: Path) -> None:
    video_prompts: list[str] = []

    class RecordingGflow(gflow_runner.GflowRunner):
        async def generate_video_i2v(self, *args: Any, **kwargs: Any) -> Path:
            video_prompts.append(kwargs.get("prompt") or "")
            out_file = Path(kwargs["out_file"])
            out_file.parent.mkdir(parents=True, exist_ok=True)
            out_file.write_bytes(b"clip")
            return out_file

    cfg, db, orch, _app = _make_test_env(tmp_path, gflow=RecordingGflow(demo_mode=True))
    try:
        run_dir = cfg.runs_dir / "run_routes"
        (run_dir / "frames").mkdir(parents=True, exist_ok=True)
        (run_dir / "tts").mkdir(parents=True, exist_ok=True)
        (run_dir / "clips").mkdir(parents=True, exist_ok=True)
        frame = run_dir / "frames" / "shot_00.png"
        frame.write_bytes(_make_png_bytes())

        prod_lock = ProductLockSpec(category="Mỹ phẩm", product_name="Serum Test")
        run = db.create_run(
            {
                "id": "run_routes",
                "source_url": "https://www.tiktok.com/@shop/video/1",
                "run_mode": "demo",
                "product_lock": prod_lock,
                "flow_project_id": "demo-proj",
            }
        )
        db.upsert_shots(
            run.id,
            [
                ShotSpec(
                    shot_index=0,
                    duration_sec=4.0,
                    script_vi="cam kết khỏi 100% sau 3 ngày, inbox qua Zalo",
                    frame_path=str(frame),
                )
            ],
        )

        # audio_policy route sanitizes narration and re-synthesizes TTS with zero video calls
        await orch._apply_stage2_retry_route(
            run=run,
            prod_lock=prod_lock,
            route="audio_policy",
            target_indices=[0],
            demo_mode=True,
            eff_gflow=orch.gflow,
            voice_id="vi-VN-HoaiMyNeural",
        )
        after_audio = db.get_shots(run.id)[0]
        assert "100%" not in after_audio.script_vi
        assert "zalo" not in after_audio.script_vi.lower()
        assert Path(after_audio.tts_path).is_file()
        assert after_audio.qa2_retries == 1
        assert len(video_prompts) == 0

        # motion_morph route calls i2v with lowered-motion locked-off tripod prompt
        await orch._apply_stage2_retry_route(
            run=run,
            prod_lock=prod_lock,
            route="motion_morph",
            target_indices=[0],
            demo_mode=True,
            eff_gflow=orch.gflow,
            voice_id="vi-VN-HoaiMyNeural",
        )
        after_motion = db.get_shots(run.id)[0]
        assert len(video_prompts) == 1
        assert "locked-off" in video_prompts[0].lower() or "static" in video_prompts[0].lower()
        assert after_motion.qa2_retries == 2
        await orch.shutdown()
    finally:
        db.close()


async def test_json_rejects_local_photo_paths_and_non_json_content_type(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            bad_photos = await client.post(
                "/api/runs",
                json={
                    "source_url": "https://www.tiktok.com/@shop/video/111222",
                    "custom_product_photos": ["/etc/passwd"],
                    "run_mode": "demo",
                },
            )
            assert bad_photos.status_code == 400

            text_run = await client.post(
                "/api/runs",
                content='{"source_url":"https://www.tiktok.com/@shop/video/111222"}',
                headers={"Content-Type": "text/plain"},
            )
            assert text_run.status_code == 415

            text_settings = await client.put(
                "/api/settings",
                content='{"default_video_model":"veo-lite"}',
                headers={"Content-Type": "text/plain"},
            )
            assert text_settings.status_code == 415
            await orch.shutdown()
    finally:
        db.close()


async def test_export_gates_block_download_and_bundle_zip_for_policy_blocked_and_unconfirmed_warning(
    tmp_path: Path,
) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        def _seed_finished(run_id: str, status: str, qa2: QaStage2Result) -> None:
            rdir = cfg.runs_dir / run_id
            (rdir / "output").mkdir(parents=True, exist_ok=True)
            (rdir / "clips").mkdir(parents=True, exist_ok=True)
            mp4 = rdir / "output" / "final.mp4"
            srt = rdir / "output" / "subtitles.srt"
            clip = rdir / "clips" / "shot_00.mp4"
            mp4.write_bytes(b"mp4-bytes")
            srt.write_text("1\n00:00:00,000 --> 00:00:02,000\nXin chào\n", encoding="utf-8")
            clip.write_bytes(b"clip-bytes")
            db.create_run(
                {
                    "id": run_id,
                    "source_url": f"https://www.tiktok.com/@shop/video/{run_id}",
                    "status": status,
                    "step": 4,
                    "output_mp4": str(mp4),
                    "output_srt": str(srt),
                    "qa2_result": qa2,
                }
            )
            db.upsert_shots(
                run_id,
                [ShotSpec(shot_index=0, duration_sec=3.0, script_vi="Xin chào", clip_path=str(clip))],
            )

        _seed_finished(
            "run_blk",
            "policy_blocked",
            QaStage2Result(passed=False, hard_blocked=True, audio_policy_clean=False, retry_route="audio_policy"),
        )
        _seed_finished(
            "run_warn",
            "completed_with_warnings",
            QaStage2Result(passed=False, hard_blocked=False, has_soft_warnings=True, retry_route="motion_morph"),
        )

        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            blk_detail = await client.get("/api/runs/run_blk")
            assert blk_detail.status_code == 200
            assert blk_detail.json()["bundle_zip_url"] is None

            blk_dl = await client.get("/api/runs/run_blk/media/output/final.mp4?download=1")
            assert blk_dl.status_code == 409
            blk_zip = await client.get("/api/runs/run_blk/bundle.zip")
            assert blk_zip.status_code == 409
            # Inline preview remains accessible for review
            blk_inline = await client.get("/api/runs/run_blk/media/output/final.mp4")
            assert blk_inline.status_code == 200
            assert blk_inline.headers.get("x-content-type-options") == "nosniff"

            warn_dl = await client.get("/api/runs/run_warn/media/output/final.mp4?download=1")
            assert warn_dl.status_code == 409
            warn_zip = await client.get("/api/runs/run_warn/bundle.zip")
            assert warn_zip.status_code == 409
            # Query-level ack or POST /export allows download
            warn_dl_ok = await client.get(
                "/api/runs/run_warn/media/output/final.mp4?download=true&allow_warning=true"
            )
            assert warn_dl_ok.status_code == 200
            exp_warn = await client.post("/api/runs/run_warn/export", json={"allow_warning": True})
            assert exp_warn.status_code == 200
            assert (await client.get("/api/runs/run_warn/bundle.zip")).status_code == 200
            await orch.shutdown()
    finally:
        db.close()


async def test_active_run_reports_interrupted_false_in_list_runs(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        db.create_run(
            {
                "id": "run_active_check",
                "source_url": "https://www.tiktok.com/@u/video/99",
                "status": "running",
                "step": 2,
            }
        )
        gate = asyncio.Event()

        async def hold() -> None:
            await gate.wait()

        task = orch._spawn_task("run_active_check", hold())
        await asyncio.sleep(0)
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            runs = (await client.get("/api/runs")).json()
            entry = next(r for r in runs if r["id"] == "run_active_check")
            assert entry["active"] is True
            assert entry["interrupted"] is False
        gate.set()
        await task
        await orch.shutdown()
    finally:
        db.close()


async def test_invalid_uploads_and_payloads_return_4xx_without_orphan_dirs(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            bad_json = await client.post(
                "/api/runs",
                content="{bad json",
                headers={"Content-Type": "application/json"},
            )
            assert bad_json.status_code == 400

            bad_settings_json = await client.put(
                "/api/settings",
                content="{bad",
                headers={"Content-Type": "application/json"},
            )
            assert bad_settings_json.status_code == 400

            bad_settings_val = await client.put(
                "/api/settings",
                json={"default_video_model": "invalid-model"},
            )
            assert bad_settings_val.status_code == 422

            form_urlencoded = await client.post(
                "/api/runs",
                data={
                    "source_url": "https://www.tiktok.com/@shop/video/123",
                    "character_mode": "bogus_mode",
                    "run_mode": "bogus_run",
                },
            )
            assert form_urlencoded.status_code == 415

            bad_mp = await client.post(
                "/api/runs",
                data={
                    "source_url": "https://www.tiktok.com/@shop/video/123",
                    "character_mode": "bogus_mode",
                    "run_mode": "bogus_run",
                },
                files=[("custom_product_photos", ("ok.png", _make_png_bytes(), "image/png"))],
            )
            assert bad_mp.status_code == 422
            assert list(cfg.runs_dir.glob("run_*")) == []

            spoof_png = await client.post(
                "/api/runs",
                data={
                    "source_url": "https://www.tiktok.com/@shop/video/123",
                    "run_mode": "demo",
                },
                files=[("custom_product_photos", ("fake.png", b"not-a-real-png", "image/png"))],
            )
            assert spoof_png.status_code == 400
            assert list(cfg.runs_dir.glob("run_*")) == []

            # Character upload cleans up face file if body file is spoofed
            before_chars = set(cfg.characters_dir.glob("*"))
            spoof_char = await client.post(
                "/api/characters",
                data={"name": "BadChar"},
                files={
                    "face_file": ("face.png", _make_png_bytes(), "image/png"),
                    "body_file": ("body.png", b"corrupt-body", "image/png"),
                },
            )
            assert spoof_char.status_code == 400
            assert set(cfg.characters_dir.glob("*")) == before_chars
            await orch.shutdown()
    finally:
        db.close()


async def test_concurrent_double_export_awards_plus_2_once(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        formula = db.list_trend_formulas()[0]
        base_score = formula.win_score
        rdir = cfg.runs_dir / "run_race_exp" / "output"
        rdir.mkdir(parents=True, exist_ok=True)
        mp4 = rdir / "final.mp4"
        mp4.write_bytes(b"final-mp4")
        db.create_run(
            {
                "id": "run_race_exp",
                "source_url": "https://www.tiktok.com/@shop/video/555",
                "learned_formula_id": formula.id,
                "status": "completed",
                "step": 4,
                "output_mp4": str(mp4),
            }
        )

        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            r1, r2 = await asyncio.gather(
                client.post("/api/runs/run_race_exp/export", json={"allow_warning": False}),
                client.post("/api/runs/run_race_exp/export", json={"allow_warning": False}),
            )
            assert r1.status_code == 200 and r2.status_code == 200
            deltas = sorted([r1.json()["win_score_delta"], r2.json()["win_score_delta"]])
            assert deltas == [0, 2]
            assert db.get_trend_formula(formula.id).win_score == base_score + 2
            await orch.shutdown()
    finally:
        db.close()


async def test_regenerate_and_continue_lock_guards(tmp_path: Path) -> None:
    cfg, db, orch, app = _make_test_env(tmp_path)
    try:
        db.create_run(
            {
                "id": "run_busy",
                "source_url": "https://www.tiktok.com/@u/video/1",
                "status": "running",
                "step": 3,
                "product_lock": ProductLockSpec(category="Mỹ phẩm", product_name="Serum"),
            }
        )
        db.upsert_shots("run_busy", [ShotSpec(shot_index=0, script_vi="Test")])

        db.create_run(
            {
                "id": "run_empty_shots",
                "source_url": "https://www.tiktok.com/@u/video/2",
                "status": "paused_step3",
                "step": 3,
            }
        )

        db.create_run(
            {
                "id": "run_locked",
                "source_url": "https://www.tiktok.com/@u/video/3",
                "status": "paused_step3",
                "step": 3,
            }
        )
        db.upsert_shots("run_locked", [ShotSpec(shot_index=0, script_vi="Locked")])

        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            regen_busy = await client.post(
                "/api/runs/run_busy/shots/0/regenerate",
                json={"script_vi": "Nope"},
            )
            assert regen_busy.status_code == 409

            cont_empty = await client.post("/api/runs/run_empty_shots/continue")
            assert cont_empty.status_code == 409

            async with orch.get_run_lock("run_locked"):
                assert (await client.post("/api/runs/run_locked/continue")).status_code == 409
                assert (await client.post("/api/runs/run_locked/resume")).status_code == 409
                assert (
                    await client.post("/api/runs/run_locked/shots/0/regenerate", json={"script_vi": "x"})
                ).status_code == 409
            await orch.shutdown()
    finally:
        db.close()


async def test_auto_synth_reuses_portrait_and_track_a_skips_on_resume(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from backend.pipeline import learner, product_lock

    synth_calls = 0

    class CountingGflow(gflow_runner.GflowRunner):
        async def generate_image_i2i(self, *args: Any, **kwargs: Any) -> Path:
            nonlocal synth_calls
            if kwargs.get("shot_label") == "CHAR":
                synth_calls += 1
            out_file = Path(kwargs["out_file"])
            out_file.parent.mkdir(parents=True, exist_ok=True)
            out_file.write_bytes(_make_png_bytes())
            return out_file

        async def generate_video_i2v(self, *args: Any, **kwargs: Any) -> Path:
            out_file = Path(kwargs["out_file"])
            out_file.parent.mkdir(parents=True, exist_ok=True)
            out_file.write_bytes(b"clip")
            return out_file

    cfg, db, orch, _app = _make_test_env(tmp_path, gflow=CountingGflow(demo_mode=True))
    try:
        char_dir = cfg.runs_dir / "run_synth" / "character"
        refs1, _ = await product_lock.resolve_character_refs(
            mode="auto_synth",
            run_dir=char_dir,
            db=db,
            gflow=orch.gflow,
            project_id="demo-proj",
        )
        refs2, _ = await product_lock.resolve_character_refs(
            mode="auto_synth",
            run_dir=char_dir,
            db=db,
            gflow=orch.gflow,
            project_id="demo-proj",
        )
        assert refs1 == refs2
        assert synth_calls == 1

        # Track A must be skipped on resume when learned_formula_id and lessons are already persisted.
        async def fail_learner(*args: Any, **kwargs: Any) -> TrendFormula:
            raise AssertionError("Track A learner must be skipped on resume when already learned")

        monkeypatch.setattr(learner, "analyze_reference_video", fail_learner)
        seeded_formula = db.list_trend_formulas()[0]
        src_video = cfg.runs_dir / "run_resume_skip" / "source" / "source.mp4"
        src_video.parent.mkdir(parents=True, exist_ok=True)
        ingestor.generate_demo_source_video(src_video)

        run = db.create_run(
            {
                "id": "run_resume_skip",
                "source_url": seeded_formula.source_url,
                "source_video_path": str(src_video),
                "source_duration_sec": 4.0,
                "learned_formula_id": seeded_formula.id,
                "lessons": seeded_formula.lessons,
                "product_lock": ProductLockSpec(category="Mỹ phẩm", product_name="Serum Resume"),
                "status": "failed",
                "step": 2,
                "run_mode": "demo",
                "pause_at_step3": True,
                "error": "interrupted: simulated restart",
            }
        )
        await orch.resume_run(run.id)
        after = db.get_run(run.id)
        assert after is not None and after.status == "paused_step3"
        assert after.learned_formula_id == seeded_formula.id
        await orch.shutdown()
    finally:
        db.close()


async def test_step4_regenerate_preserves_prior_video_on_qa1_fail_and_resets_exported_on_success(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    cfg, db, orch, _app = _make_test_env(tmp_path)
    try:
        rdir = cfg.runs_dir / "run_step4_regen"
        for sub in ("frames", "tts", "clips", "output"):
            (rdir / sub).mkdir(parents=True, exist_ok=True)
        frame = rdir / "frames" / "shot_00.png"
        frame.write_bytes(_make_png_bytes((200, 180, 160)))
        tts = rdir / "tts" / "shot_00.wav"
        from backend.pipeline import voice_tts

        await voice_tts.synthesize_shot_tts("Xin chào", tts, demo_mode=True)
        clip = rdir / "clips" / "shot_00.mp4"
        clip.write_bytes(b"old-clip")
        mp4 = rdir / "output" / "final.mp4"
        mp4.write_bytes(b"old-final-mp4")
        srt = rdir / "output" / "subtitles.srt"
        srt.write_text("1\n00:00:00,000 --> 00:00:02,000\nXin chào\n", encoding="utf-8")
        ass = rdir / "output" / "subtitles.ass"
        ass.write_text("[Script Info]\n", encoding="utf-8")

        prod_lock = ProductLockSpec(category="Mỹ phẩm", product_name="Serum Atomic")
        db.create_run(
            {
                "id": "run_step4_regen",
                "source_url": "https://www.tiktok.com/@shop/video/777",
                "product_lock": prod_lock,
                "status": "completed",
                "step": 4,
                "run_mode": "demo",
                "exported": True,
                "output_mp4": str(mp4),
                "output_srt": str(srt),
                "output_ass": str(ass),
            }
        )
        db.upsert_shots(
            "run_step4_regen",
            [
                ShotSpec(
                    shot_index=0,
                    duration_sec=3.0,
                    script_vi="Xin chào",
                    frame_path=str(frame),
                    tts_path=str(tts),
                    clip_path=str(clip),
                    status="completed",
                )
            ],
        )

        # 1) QA1 fail during Step-4 regen leaves prior final.mp4 & exported untouched
        async def fail_qa1(*args: Any, **kwargs: Any) -> QaStage1Result:
            return QaStage1Result(passed=False, notes_vi="Frame mới lỗi.")

        monkeypatch.setattr(qa_auditor, "audit_frame_stage1", fail_qa1)
        res_fail = await orch.regenerate_single_shot("run_step4_regen", 0, script_vi="Câu mới lỗi")
        assert mp4.read_bytes() == b"old-final-mp4"
        assert res_fail.exported is True
        assert db.get_shots("run_step4_regen")[0].script_vi == "Xin chào"

        # 2) Passing Step-4 regen commits atomically and resets exported=False
        async def pass_qa1(*args: Any, **kwargs: Any) -> QaStage1Result:
            return QaStage1Result(
                passed=True,
                product_identity=96.0,
                label_visible=True,
                label_text_legibility=94.0,
                scale_accuracy=95.0,
            )

        async def warn_qa2(*args: Any, **kwargs: Any) -> QaStage2Result:
            return QaStage2Result(
                passed=False,
                hard_blocked=False,
                has_soft_warnings=True,
                retry_route="motion_morph",
            )

        def fast_asm(clips, tts_files, scripts, out_mp4, out_srt, out_ass, bgm_path=None, bgm_volume=0.14):
            Path(out_mp4).write_bytes(b"new-final-mp4")
            Path(out_srt).write_text("1\n00:00:00,000 --> 00:00:02,000\nCâu mới\n", encoding="utf-8")
            Path(out_ass).write_text("[Script Info]\nnew\n", encoding="utf-8")
            return {"duration_sec": 3.0}

        monkeypatch.setattr(qa_auditor, "audit_frame_stage1", pass_qa1)
        monkeypatch.setattr(qa_auditor, "audit_video_stage2", warn_qa2)
        monkeypatch.setattr(assembler, "assemble_final_video", fast_asm)

        res_ok = await orch.regenerate_single_shot("run_step4_regen", 0, script_vi="Câu mới")
        assert mp4.read_bytes() == b"new-final-mp4"
        assert res_ok.exported is False
        assert res_ok.status == "completed_with_warnings"
        assert db.get_shots("run_step4_regen")[0].script_vi == "Câu mới"
        await orch.shutdown()
    finally:
        db.close()


async def test_reexport_after_step4_regenerate_does_not_double_award_and_missing_export_skips_lock(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from backend.pipeline import voice_tts

    async def pass_qa1(*args: Any, **kwargs: Any) -> QaStage1Result:
        return QaStage1Result(
            passed=True,
            product_identity=96.0,
            label_visible=True,
            label_text_legibility=94.0,
            scale_accuracy=95.0,
        )

    async def pass_qa2(*args: Any, **kwargs: Any) -> QaStage2Result:
        return QaStage2Result(
            passed=True,
            temporal_product_consistency=True,
            audio_policy_clean=True,
            watermark_free=True,
            visual_flow_and_pacing=True,
            retry_route="none",
            hard_blocked=False,
            has_soft_warnings=False,
        )

    def fast_asm(clips, tts_files, scripts, out_mp4, out_srt, out_ass, bgm_path=None, bgm_volume=0.14):
        Path(out_mp4).write_bytes(b"regen-final-mp4")
        Path(out_srt).write_text("1\n00:00:00,000 --> 00:00:02,000\nĐã sửa\n", encoding="utf-8")
        Path(out_ass).write_text("[Script Info]\n", encoding="utf-8")
        return {"duration_sec": 3.0}

    monkeypatch.setattr(qa_auditor, "audit_frame_stage1", pass_qa1)
    monkeypatch.setattr(qa_auditor, "audit_video_stage2", pass_qa2)
    monkeypatch.setattr(assembler, "assemble_final_video", fast_asm)

    class FastGflow(gflow_runner.GflowRunner):
        async def generate_image_i2i(self, *args: Any, **kwargs: Any) -> Path:
            out_file = Path(kwargs["out_file"])
            out_file.parent.mkdir(parents=True, exist_ok=True)
            out_file.write_bytes(_make_png_bytes((200, 180, 160)))
            return out_file

        async def generate_video_i2v(self, *args: Any, **kwargs: Any) -> Path:
            out_file = Path(kwargs["out_file"])
            out_file.parent.mkdir(parents=True, exist_ok=True)
            out_file.write_bytes(b"clip")
            return out_file

    cfg, db, orch, app = _make_test_env(tmp_path, gflow=FastGflow(demo_mode=True))
    try:
        formula = db.list_trend_formulas()[0]
        base_score = formula.win_score

        async def _seed_run(run_id: str, initial_score: int) -> None:
            rdir = cfg.runs_dir / run_id
            for sub in ("frames", "tts", "clips", "output"):
                (rdir / sub).mkdir(parents=True, exist_ok=True)
            frame = rdir / "frames" / "shot_00.png"
            frame.write_bytes(_make_png_bytes())
            tts = rdir / "tts" / "shot_00.wav"
            await voice_tts.synthesize_shot_tts("Ban đầu", tts, demo_mode=True)
            clip = rdir / "clips" / "shot_00.mp4"
            clip.write_bytes(b"old-clip")
            mp4 = rdir / "output" / "final.mp4"
            mp4.write_bytes(b"old-final-mp4")
            srt = rdir / "output" / "subtitles.srt"
            srt.write_text("1\n00:00:00,000 --> 00:00:02,000\nBan đầu\n", encoding="utf-8")
            ass = rdir / "output" / "subtitles.ass"
            ass.write_text("[Script Info]\n", encoding="utf-8")
            db.create_run(
                {
                    "id": run_id,
                    "source_url": f"https://www.tiktok.com/@shop/video/{run_id}",
                    "learned_formula_id": formula.id,
                    "product_lock": ProductLockSpec(category="Mỹ phẩm", product_name="Serum Reexport"),
                    "status": "completed",
                    "step": 4,
                    "run_mode": "demo",
                    "win_score_awarded": initial_score,
                    "output_mp4": str(mp4),
                    "output_srt": str(srt),
                    "output_ass": str(ass),
                }
            )
            db.upsert_shots(
                run_id,
                [
                    ShotSpec(
                        shot_index=0,
                        duration_sec=3.0,
                        script_vi="Ban đầu",
                        frame_path=str(frame),
                        tts_path=str(tts),
                        clip_path=str(clip),
                        status="completed",
                    )
                ],
            )

        await _seed_run("run_reexp_clean", initial_score=1)
        await _seed_run("run_reexp_demo", initial_score=0)

        transport = httpx.ASGITransport(app=app)
        async with httpx.AsyncClient(transport=transport, base_url="http://test") as client:
            # Nonexistent run must 404 without allocating a lock entry
            missing = await client.post("/api/runs/run_never_existed/export", json={})
            assert missing.status_code == 404
            assert "run_never_existed" not in orch._run_locks

            # Clean run: win_score_awarded=1 -> export (+2 => 3) -> regen (exported=False, still 3) -> re-export (+0 => 3)
            e1 = await client.post("/api/runs/run_reexp_clean/export", json={"allow_warning": False})
            assert e1.status_code == 200 and e1.json()["win_score_delta"] == 2
            assert db.get_run("run_reexp_clean").win_score_awarded == 3
            assert db.get_trend_formula(formula.id).win_score == base_score + 2

            reg1 = await client.post(
                "/api/runs/run_reexp_clean/shots/0/regenerate",
                json={"script_vi": "Câu đã chỉnh"},
            )
            assert reg1.status_code == 200
            assert reg1.json()["exported"] is False
            assert reg1.json()["win_score_awarded"] == 3

            e2 = await client.post("/api/runs/run_reexp_clean/export", json={"allow_warning": False})
            assert e2.status_code == 200 and e2.json()["win_score_delta"] == 0
            assert db.get_run("run_reexp_clean").exported is True
            assert db.get_run("run_reexp_clean").win_score_awarded == 3
            assert db.get_trend_formula(formula.id).win_score == base_score + 2

            # Demo run: win_score_awarded=0 -> export (+2 => 2) -> regen (exported=False, still 2) -> re-export (+0 => 2)
            d1 = await client.post("/api/runs/run_reexp_demo/export", json={"allow_warning": False})
            assert d1.status_code == 200 and d1.json()["win_score_delta"] == 2
            assert db.get_run("run_reexp_demo").win_score_awarded == 2
            assert db.get_trend_formula(formula.id).win_score == base_score + 4

            reg2 = await client.post(
                "/api/runs/run_reexp_demo/shots/0/regenerate",
                json={"script_vi": "Câu demo đã chỉnh"},
            )
            assert reg2.status_code == 200
            assert reg2.json()["exported"] is False
            assert reg2.json()["win_score_awarded"] == 2

            d2 = await client.post("/api/runs/run_reexp_demo/export", json={"allow_warning": False})
            assert d2.status_code == 200 and d2.json()["win_score_delta"] == 0
            assert db.get_run("run_reexp_demo").exported is True
            assert db.get_run("run_reexp_demo").win_score_awarded == 2
            assert db.get_trend_formula(formula.id).win_score == base_score + 4

            await orch.shutdown()
    finally:
        db.close()



