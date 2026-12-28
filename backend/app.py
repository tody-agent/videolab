from __future__ import annotations

import asyncio
import importlib.util
import json
import mimetypes
import shutil
import uuid
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Any

from fastapi import FastAPI, File, Form, HTTPException, Query, Request, UploadFile
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import FileResponse, StreamingResponse
from PIL import Image, UnidentifiedImageError
from pydantic import BaseModel, ValidationError
from starlette.datastructures import UploadFile as StarletteUploadFile

from backend.config import AppConfig, load_config
from backend.db import INTERRUPTED_STATUSES, Database
from backend.models import (
    AppSettings,
    CharacterProfile,
    CreateRunRequest,
    ExportRequest,
    RegenerateShotRequest,
    RunRecord,
    ShotSpec,
)
from backend.pipeline import assembler, ingestor
from backend.pipeline.agy_client import AgyClient
from backend.pipeline.gflow_runner import GflowRunner
from backend.pipeline.ingestor import IngestError
from backend.pipeline.orchestrator import (
    TERMINAL_STATUSES,
    PipelineOrchestrator,
    RunStateError,
)
from backend.pipeline.product_lock import MAX_CUSTOM_PRODUCT_PHOTOS

ALLOWED_MEDIA_KINDS = frozenset(
    {"frames", "clips", "tts", "output", "product_refs", "character", "learn", "source"}
)
ALLOWED_IMAGE_EXTS = frozenset({".png", ".jpg", ".jpeg", ".webp"})
ALLOWED_VIDEO_EXTS = frozenset({".mp4", ".mov", ".m4v", ".webm"})
MAX_UPLOAD_IMAGE_BYTES = 15 * 1024 * 1024
MAX_UPLOAD_VIDEO_BYTES = 250 * 1024 * 1024
_INTERRUPTED_PREFIX = "interrupted:"
_NOSNIFF_HEADERS = {"X-Content-Type-Options": "nosniff"}


class PatchQaRuleRequest(BaseModel):
    enabled: bool


def _is_hard_blocked(run: RunRecord) -> bool:
    return run.status == "policy_blocked" or bool(run.qa2_result and run.qa2_result.hard_blocked)


def _has_soft_warnings(run: RunRecord) -> bool:
    return run.status == "completed_with_warnings" or bool(
        run.qa2_result and run.qa2_result.has_soft_warnings
    )


def _is_interrupted_run(run: RunRecord, *, active: bool = False) -> bool:
    if active:
        return False
    if run.status in INTERRUPTED_STATUSES:
        return True
    return run.status == "failed" and (run.error or "").startswith(_INTERRUPTED_PREFIX)


def _base_content_type(request: Request) -> str:
    return (request.headers.get("content-type") or "").split(";", 1)[0].strip().lower()


def _require_json_content_type(request: Request) -> None:
    if _base_content_type(request) != "application/json":
        raise HTTPException(
            status_code=415,
            detail="Content-Type phải là application/json.",
        )


def _enforce_download_gate(run: RunRecord, *, allow_warning: bool = False) -> None:
    if _is_hard_blocked(run):
        raise HTTPException(
            status_code=409,
            detail="Không thể xuất/tải video: QA Chặng 2 chặn cứng do vi phạm chính sách lời thoại hoặc watermark.",
        )
    if _has_soft_warnings(run):
        if not run.exported and not allow_warning:
            raise HTTPException(
                status_code=409,
                detail="Video còn cảnh báo mềm từ QA Chặng 2. Cần xác nhận xuất kèm cảnh báo trước khi tải (+0 win_score).",
            )
        return
    if run.status != "completed":
        raise HTTPException(
            status_code=409,
            detail=f"Video chưa hoàn tất kiểm duyệt (status='{run.status}').",
        )


def _validate_identifier(raw: str, label: str = "id") -> str:
    if not raw or "\x00" in raw or "/" in raw or "\\" in raw or raw in {".", ".."} or ".." in raw:
        raise HTTPException(status_code=400, detail=f"Invalid {label}")
    return raw


def _safe_resolve_child(base_dir: Path, filename: str) -> Path:
    if not filename or "\x00" in filename:
        raise HTTPException(status_code=400, detail="Invalid filename")
    if "/" in filename or "\\" in filename or filename in {".", ".."} or ".." in Path(filename).parts:
        raise HTTPException(status_code=400, detail="Invalid filename")
    base_resolved = base_dir.resolve()
    candidate = (base_resolved / filename).resolve()
    if not candidate.is_relative_to(base_resolved) or candidate == base_resolved:
        raise HTTPException(status_code=403, detail="Access denied")
    if not candidate.is_file():
        raise HTTPException(status_code=404, detail="File not found")
    return candidate


def _guess_media_type(path: Path) -> str:
    suffix = path.suffix.lower()
    if suffix == ".mp4":
        return "video/mp4"
    if suffix == ".png":
        return "image/png"
    if suffix in {".jpg", ".jpeg"}:
        return "image/jpeg"
    if suffix == ".webp":
        return "image/webp"
    if suffix == ".wav":
        return "audio/wav"
    if suffix == ".mp3":
        return "audio/mpeg"
    if suffix in {".srt", ".ass", ".txt"}:
        return "text/plain; charset=utf-8"
    if suffix == ".zip":
        return "application/zip"
    guessed, _ = mimetypes.guess_type(str(path))
    return guessed or "application/octet-stream"


def _verify_image_bytes(path: Path) -> None:
    try:
        with Image.open(path) as img:
            img.verify()
    except (UnidentifiedImageError, OSError, SyntaxError, ValueError) as exc:
        raise ValueError(f"Invalid image file: {exc}") from exc


async def _save_upload_file(
    upload: UploadFile,
    dest: Path,
    *,
    allowed_exts: frozenset[str],
    max_bytes: int,
    media_kind: str = "image",
) -> Path:
    raw_name = Path(upload.filename or "").name
    ext = Path(raw_name).suffix.lower()
    if ext not in allowed_exts:
        raise HTTPException(
            status_code=400,
            detail=f"Định dạng file không được hỗ trợ ({ext or 'unknown'}). Cho phép: {sorted(allowed_exts)}",
        )
    dest.parent.mkdir(parents=True, exist_ok=True)
    written = 0
    try:
        with dest.open("wb") as handle:
            while True:
                chunk = await upload.read(1024 * 1024)
                if not chunk:
                    break
                written += len(chunk)
                if written > max_bytes:
                    raise HTTPException(
                        status_code=400,
                        detail=f"File tải lên vượt quá giới hạn {max_bytes // (1024 * 1024)}MB.",
                    )
                handle.write(chunk)
    except HTTPException:
        dest.unlink(missing_ok=True)
        raise
    finally:
        await upload.close()
    if written == 0:
        dest.unlink(missing_ok=True)
        raise HTTPException(status_code=400, detail="File tải lên rỗng.")

    if media_kind == "image":
        try:
            await asyncio.to_thread(_verify_image_bytes, dest)
        except ValueError:
            dest.unlink(missing_ok=True)
            raise HTTPException(status_code=400, detail="File ảnh không hợp lệ hoặc bị hỏng.")
    elif media_kind == "video":
        try:
            await asyncio.to_thread(ingestor.probe_video, dest)
        except IngestError:
            dest.unlink(missing_ok=True)
            raise HTTPException(status_code=400, detail="File video không hợp lệ hoặc không có luồng hình.")
    return dest


def _serialize_character(char: CharacterProfile) -> dict[str, Any]:
    data = char.model_dump()
    data["face_url"] = (
        f"/api/characters/{char.id}/media/face"
        if char.face_path and Path(char.face_path).is_file()
        else None
    )
    data["body_url"] = (
        f"/api/characters/{char.id}/media/body"
        if char.body_path and Path(char.body_path).is_file()
        else None
    )
    return data


def _media_url_from_path(run_id: str, kind: str, raw_path: str | None) -> str | None:
    if not raw_path:
        return None
    p = Path(raw_path)
    if not p.is_file():
        return None
    return f"/api/runs/{run_id}/media/{kind}/{p.name}"


def _serialize_shot(run_id: str, shot: ShotSpec) -> dict[str, Any]:
    data = shot.model_dump()
    data["frame_url"] = _media_url_from_path(run_id, "frames", shot.frame_path)
    data["clip_url"] = _media_url_from_path(run_id, "clips", shot.clip_path)
    data["tts_url"] = _media_url_from_path(run_id, "tts", shot.tts_path)
    return data


def _serialize_run_detail(
    run: RunRecord,
    db: Database,
    orchestrator: PipelineOrchestrator,
) -> dict[str, Any]:
    data = run.model_dump()
    shots = db.get_shots(run.id)
    active = orchestrator.is_run_active(run.id)
    data["shots"] = [_serialize_shot(run.id, s) for s in shots]
    data["active"] = active
    data["interrupted"] = _is_interrupted_run(run, active=active)

    if run.product_lock is not None and data.get("product_lock") is not None:
        data["product_lock"]["reference_image_urls"] = [
            url
            for p in run.product_lock.reference_images
            if (url := _media_url_from_path(run.id, "product_refs", p)) is not None
        ]

    data["contact_sheet_url"] = _media_url_from_path(run.id, "learn", run.contact_sheet_path)
    data["source_video_url"] = _media_url_from_path(run.id, "source", run.source_video_path)
    data["output_mp4_url"] = _media_url_from_path(run.id, "output", run.output_mp4)
    data["output_srt_url"] = _media_url_from_path(run.id, "output", run.output_srt)
    data["output_ass_url"] = _media_url_from_path(run.id, "output", run.output_ass)
    data["bundle_zip_url"] = (
        f"/api/runs/{run.id}/bundle.zip"
        if (
            not _is_hard_blocked(run)
            and run.output_srt
            and Path(run.output_srt).is_file()
            and any(s.clip_path for s in shots)
        )
        else None
    )

    pinned = db.get_trend_formula(run.pinned_formula_id) if run.pinned_formula_id else None
    learned = db.get_trend_formula(run.learned_formula_id) if run.learned_formula_id else None
    data["pinned_formula"] = pinned.model_dump() if pinned else None
    data["learned_formula"] = learned.model_dump() if learned else None
    data["formula"] = (learned or pinned).model_dump() if (learned or pinned) else None
    data["events"] = orchestrator.get_event_history(run.id)
    return data


def _serialize_run_summary(
    run: RunRecord,
    db: Database,
    orchestrator: PipelineOrchestrator,
) -> dict[str, Any]:
    shots = db.get_shots(run.id)
    thumb = _media_url_from_path(run.id, "frames", shots[0].frame_path) if shots else None
    active = orchestrator.is_run_active(run.id)
    return {
        "id": run.id,
        "source_url": run.source_url,
        "status": run.status,
        "step": run.step,
        "run_mode": run.run_mode,
        "video_model": run.video_model,
        "product_name": run.product_lock.product_name if run.product_lock else run.custom_product_note,
        "category": run.product_lock.category if run.product_lock else "",
        "active": active,
        "interrupted": _is_interrupted_run(run, active=active),
        "exported": run.exported,
        "win_score_awarded": run.win_score_awarded,
        "qa_status": run.qa_status,
        "progress_message": run.progress_message,
        "error": run.error,
        "output_mp4_url": _media_url_from_path(run.id, "output", run.output_mp4),
        "thumbnail_url": thumb,
        "created_at": run.created_at,
        "updated_at": run.updated_at,
    }


def _parse_bool_form(val: Any) -> bool:
    if isinstance(val, bool):
        return val
    return str(val or "").strip().lower() in {"1", "true", "yes", "on"}


def create_app(
    config: AppConfig | None = None,
    db: Database | None = None,
    orchestrator: PipelineOrchestrator | None = None,
) -> FastAPI:
    """Create the FastAPI application with REST, SSE, safe media serving, and optional SPA mount."""
    cfg = config or load_config()
    cfg.ensure_dirs()

    owns_db = db is None
    database = db or Database(cfg.db_path, characters_dir=cfg.characters_dir, seed_defaults=True)

    if orchestrator is None:
        settings = database.get_settings()
        agy = AgyClient(cache_dir=cfg.cache_dir / "agy", model=settings.agy_model)
        gflow = GflowRunner(demo_mode=False)
        orch = PipelineOrchestrator(cfg, database, agy, gflow)
    else:
        orch = orchestrator

    @asynccontextmanager
    async def lifespan(_app: FastAPI):
        cfg.ensure_dirs()
        # Recover crashed queued/running runs cleanly without disturbing paused_step3/needs_frame_fix.
        for stale in database.list_interrupted_runs():
            if stale.status in {"queued", "running"}:
                database.update_run(
                    stale.id,
                    status="failed",
                    progress_message="Bị gián đoạn khi khởi động lại máy chủ — bấm Tiếp tục để chạy tiếp",
                    error=(
                        f"{_INTERRUPTED_PREFIX} Lượt chạy bị gián đoạn khi khởi động lại máy chủ. "
                        "Bạn có thể bấm Tiếp tục để chạy tiếp các bước chưa xong."
                    ),
                )
        yield
        await orch.shutdown()
        if owns_db:
            database.close()

    app = FastAPI(
        title="VideoLab Studio API",
        version="0.1.0",
        lifespan=lifespan,
        redirect_slashes=False,
    )
    app.state.config = cfg
    app.state.db = database
    app.state.orchestrator = orch

    app.add_middleware(
        CORSMiddleware,
        allow_origins=[
            "http://127.0.0.1:5173",
            "http://localhost:5173",
            "http://127.0.0.1:8420",
            "http://localhost:8420",
        ],
        allow_credentials=True,
        allow_methods=["*"],
        allow_headers=["*"],
    )

    # ------------------------------------------------------------------
    # Health, Preflight & Settings
    # ------------------------------------------------------------------

    @app.get("/api/health")
    async def health() -> dict[str, Any]:
        return {"status": "ok", "version": "0.1.0", "demo_available": True}

    @app.get("/api/preflight")
    async def preflight(profile: str | None = Query(default=None)) -> dict[str, Any]:
        settings = database.get_settings()
        target_profile = (profile or settings.default_profile or "default").strip()
        result = await orch.gflow.preflight_check(profile=target_profile)
        yt_dlp_spec = importlib.util.find_spec("yt_dlp")
        edge_tts_spec = importlib.util.find_spec("edge_tts")
        rea_path = shutil.which("rea-video")
        if not result["yt_dlp"]["installed"] and yt_dlp_spec is not None:
            result["yt_dlp"] = {"installed": True, "path": "python -m yt_dlp"}
        result["edge_tts"] = {"installed": edge_tts_spec is not None}
        result["rea_video"] = {"installed": bool(rea_path), "path": rea_path}
        result["settings"] = settings.model_dump()
        return result

    @app.get("/api/settings")
    async def get_settings() -> dict[str, Any]:
        return database.get_settings().model_dump()

    @app.put("/api/settings")
    async def put_settings(request: Request) -> dict[str, Any]:
        _require_json_content_type(request)
        try:
            payload = await request.json()
        except json.JSONDecodeError:
            raise HTTPException(status_code=400, detail="JSON không hợp lệ.")
        current = database.get_settings().model_dump()
        if not isinstance(payload, dict):
            raise HTTPException(status_code=400, detail="Invalid settings payload")
        merged = {**current, **payload}
        try:
            updated = AppSettings.model_validate(merged)
        except ValidationError as exc:
            raise HTTPException(status_code=422, detail=exc.errors())
        saved = database.update_settings(updated)
        orch.agy.model = saved.agy_model
        return saved.model_dump()

    # ------------------------------------------------------------------
    # Characters CRUD + Safe Avatar Serving
    # ------------------------------------------------------------------

    @app.get("/api/characters")
    async def list_characters() -> list[dict[str, Any]]:
        return [_serialize_character(c) for c in database.list_characters()]

    @app.post("/api/characters", status_code=201)
    async def create_character(
        name: str = Form(...),
        notes: str = Form(default=""),
        voice_id: str = Form(default="vi-VN-HoaiMyNeural"),
        face_file: UploadFile = File(...),
        body_file: UploadFile | None = File(default=None),
    ) -> dict[str, Any]:
        cleaned_name = name.strip()
        if not cleaned_name:
            raise HTTPException(status_code=400, detail="Tên nhân vật không được để trống.")
        char_id = f"char_{uuid.uuid4().hex[:10]}"
        saved_paths: list[Path] = []
        try:
            face_ext = Path(face_file.filename or "face.png").suffix.lower() or ".png"
            face_dest = cfg.characters_dir / f"{char_id}_face{face_ext}"
            await _save_upload_file(
                face_file,
                face_dest,
                allowed_exts=ALLOWED_IMAGE_EXTS,
                max_bytes=MAX_UPLOAD_IMAGE_BYTES,
                media_kind="image",
            )
            saved_paths.append(face_dest)

            body_path_str: str | None = None
            if body_file is not None and (body_file.filename or "").strip():
                body_ext = Path(body_file.filename or "body.png").suffix.lower() or ".png"
                body_dest = cfg.characters_dir / f"{char_id}_body{body_ext}"
                await _save_upload_file(
                    body_file,
                    body_dest,
                    allowed_exts=ALLOWED_IMAGE_EXTS,
                    max_bytes=MAX_UPLOAD_IMAGE_BYTES,
                    media_kind="image",
                )
                saved_paths.append(body_dest)
                body_path_str = str(body_dest.resolve())

            profile = CharacterProfile(
                id=char_id,
                name=cleaned_name,
                face_path=str(face_dest.resolve()),
                body_path=body_path_str,
                voice_id=voice_id.strip() or "vi-VN-HoaiMyNeural",
                notes=notes.strip(),
                source="local",
            )
            database.create_character(profile)
            return _serialize_character(profile)
        except Exception:
            for p in saved_paths:
                p.unlink(missing_ok=True)
            raise

    @app.get("/api/characters/{character_id}/media/{kind:path}")
    async def get_character_media(character_id: str, kind: str) -> FileResponse:
        _validate_identifier(character_id, "character_id")
        if kind not in {"face", "body"}:
            raise HTTPException(status_code=400, detail="Invalid character media kind")
        char = database.get_character(character_id)
        if char is None:
            raise HTTPException(status_code=404, detail="Character not found")
        raw_path = char.face_path if kind == "face" else char.body_path
        if not raw_path:
            raise HTTPException(status_code=404, detail="Media not found")
        target = _safe_resolve_child(cfg.characters_dir, Path(raw_path).name)
        return FileResponse(target, media_type=_guess_media_type(target), headers=_NOSNIFF_HEADERS)

    @app.delete("/api/characters/{character_id}")
    async def delete_character(character_id: str) -> dict[str, Any]:
        _validate_identifier(character_id, "character_id")
        char = database.get_character(character_id)
        if char is None:
            raise HTTPException(status_code=404, detail="Character not found")
        database.delete_character(character_id)
        chars_root = cfg.characters_dir.resolve()
        for raw in (char.face_path, char.body_path):
            if not raw:
                continue
            try:
                p = Path(raw).resolve()
                if p.is_relative_to(chars_root) and p.is_file():
                    p.unlink(missing_ok=True)
            except OSError:
                pass
        return {"deleted": True, "id": character_id}

    # ------------------------------------------------------------------
    # Trend Library & QA Fix Rules
    # ------------------------------------------------------------------

    @app.get("/api/library/formulas")
    async def list_formulas(
        q: str | None = Query(default=None),
        category: str | None = Query(default=None),
    ) -> list[dict[str, Any]]:
        return [
            f.model_dump() for f in database.list_trend_formulas(category=category, query=q)
        ]

    @app.get("/api/library/qa-rules")
    async def list_qa_rules(
        category: str | None = Query(default=None),
        enabled_only: bool = Query(default=False),
    ) -> list[dict[str, Any]]:
        return [
            r.model_dump()
            for r in database.list_qa_rules(category=category, enabled_only=enabled_only)
        ]

    @app.patch("/api/library/qa-rules/{rule_id}")
    async def patch_qa_rule(rule_id: str, body: PatchQaRuleRequest) -> dict[str, Any]:
        _validate_identifier(rule_id, "rule_id")
        try:
            updated = database.toggle_qa_rule(rule_id, body.enabled)
        except KeyError:
            raise HTTPException(status_code=404, detail="QA rule not found")
        return updated.model_dump()

    # ------------------------------------------------------------------
    # Runs Lifecycle, SSE, Regenerate, Export & Media
    # ------------------------------------------------------------------

    @app.post("/api/runs", status_code=201)
    async def create_run(request: Request) -> dict[str, Any]:
        base_ct = _base_content_type(request)
        if base_ct not in {"multipart/form-data", "application/json"}:
            raise HTTPException(
                status_code=415,
                detail="Content-Type phải là application/json hoặc multipart/form-data.",
            )

        settings = database.get_settings()
        run_id = f"run_{uuid.uuid4().hex[:10]}"
        run_dir = cfg.runs_dir / run_id

        source_url = ""
        pinned_formula_id: str | None = None
        character_mode = "auto_pov"
        character_id: str | None = None
        custom_product_note = ""
        extra_note = ""
        pause_at_step3 = False
        video_model: str | None = None
        profile_name: str | None = None
        run_mode = "auto"
        source_video_path: str | None = None
        saved_custom_photos: list[str] = []

        try:
            if base_ct == "multipart/form-data":
                form = await request.form()
                source_url = str(form.get("source_url") or "").strip()
                pinned_raw = str(form.get("pinned_formula_id") or "").strip()
                pinned_formula_id = pinned_raw or None
                character_mode = str(form.get("character_mode") or "auto_pov").strip() or "auto_pov"
                char_raw = str(form.get("character_id") or "").strip()
                character_id = char_raw or None
                custom_product_note = str(form.get("custom_product_note") or "").strip()
                extra_note = str(form.get("extra_note") or "").strip()
                pause_at_step3 = _parse_bool_form(form.get("pause_at_step3"))
                vm_raw = str(form.get("video_model") or "").strip()
                video_model = vm_raw or None
                prof_raw = str(form.get("profile_name") or "").strip()
                profile_name = prof_raw or None
                rm_raw = str(form.get("run_mode") or "").strip()
                run_mode = rm_raw or settings.default_run_mode

                # Support either uploaded_video or source_video field name.
                video_upload = form.get("uploaded_video") or form.get("source_video")
                if isinstance(video_upload, StarletteUploadFile) and (video_upload.filename or "").strip():
                    v_ext = Path(video_upload.filename or "source.mp4").suffix.lower() or ".mp4"
                    v_dest = run_dir / "source" / f"source{v_ext}"
                    await _save_upload_file(
                        video_upload,
                        v_dest,
                        allowed_exts=ALLOWED_VIDEO_EXTS,
                        max_bytes=MAX_UPLOAD_VIDEO_BYTES,
                        media_kind="video",
                    )
                    source_video_path = str(v_dest.resolve())

                photo_uploads = [
                    item
                    for item in form.getlist("custom_product_photos")
                    if isinstance(item, StarletteUploadFile) and (item.filename or "").strip()
                ]
                if len(photo_uploads) > MAX_CUSTOM_PRODUCT_PHOTOS:
                    raise HTTPException(
                        status_code=400,
                        detail=f"Tối đa {MAX_CUSTOM_PRODUCT_PHOTOS} ảnh sản phẩm tải lên.",
                    )
                for idx, photo in enumerate(photo_uploads, start=1):
                    p_ext = Path(photo.filename or f"product_{idx}.png").suffix.lower() or ".png"
                    p_dest = run_dir / "product_refs" / f"upload_{idx:02d}{p_ext}"
                    await _save_upload_file(
                        photo,
                        p_dest,
                        allowed_exts=ALLOWED_IMAGE_EXTS,
                        max_bytes=MAX_UPLOAD_IMAGE_BYTES,
                        media_kind="image",
                    )
                    saved_custom_photos.append(str(p_dest.resolve()))
            else:
                try:
                    raw_body = await request.json()
                except json.JSONDecodeError:
                    raise HTTPException(status_code=400, detail="JSON không hợp lệ.")
                try:
                    req = CreateRunRequest.model_validate(raw_body)
                except ValidationError as exc:
                    raise HTTPException(status_code=422, detail=exc.errors())
                if req.custom_product_photos:
                    raise HTTPException(
                        status_code=400,
                        detail="Vui lòng tải ảnh sản phẩm qua multipart/form-data thay vì gửi đường dẫn cục bộ.",
                    )
                source_url = req.source_url.strip()
                pinned_formula_id = req.pinned_formula_id
                character_mode = req.character_mode
                character_id = req.character_id
                custom_product_note = req.custom_product_note.strip()
                extra_note = req.extra_note.strip()
                pause_at_step3 = req.pause_at_step3
                video_model = req.video_model
                profile_name = req.profile_name
                run_mode = req.run_mode

            if source_url and not ingestor.validate_tiktok_url(source_url):
                raise HTTPException(
                    status_code=400,
                    detail="Link TikTok không hợp lệ. Vui lòng dán link tiktok.com hoặc tải file .mp4.",
                )

            if pinned_formula_id and database.get_trend_formula(pinned_formula_id) is None:
                raise HTTPException(status_code=404, detail="Không tìm thấy công thức đã ghim.")

            if character_mode == "saved":
                if not character_id or database.get_character(character_id) is None:
                    raise HTTPException(status_code=404, detail="Không tìm thấy nhân vật đã chọn.")

            if not source_url and not source_video_path and not (saved_custom_photos and pinned_formula_id):
                raise HTTPException(
                    status_code=400,
                    detail="Vui lòng dán link TikTok mẫu, tải video .mp4, hoặc ghim công thức kèm ảnh sản phẩm riêng.",
                )

            try:
                record = RunRecord(
                    id=run_id,
                    source_url=source_url,
                    source_video_path=source_video_path,
                    pinned_formula_id=pinned_formula_id,
                    character_mode=character_mode,  # type: ignore[arg-type]
                    character_id=character_id,
                    custom_product_photos=saved_custom_photos,
                    custom_product_note=custom_product_note,
                    extra_note=extra_note,
                    profile_name=profile_name or settings.default_profile,
                    status="queued",
                    step=1,
                    pause_at_step3=pause_at_step3,
                    run_mode=run_mode,  # type: ignore[arg-type]
                    video_model=video_model or settings.default_video_model,  # type: ignore[arg-type]
                    progress_message="Đã tiếp nhận yêu cầu, đang khởi chạy...",
                )
            except ValidationError as exc:
                raise HTTPException(status_code=422, detail=exc.errors())

            database.create_run(record)
            orch.spawn_run(run_id)
            return _serialize_run_detail(record, database, orch)
        except Exception:
            if run_dir.exists():
                shutil.rmtree(run_dir, ignore_errors=True)
            raise

    @app.get("/api/runs")
    async def list_runs(limit: int = Query(default=10, ge=1, le=50)) -> list[dict[str, Any]]:
        return [
            _serialize_run_summary(r, database, orch)
            for r in database.list_recent_runs(limit=limit)
        ]

    @app.get("/api/runs/{run_id}")
    async def get_run(run_id: str) -> dict[str, Any]:
        _validate_identifier(run_id, "run_id")
        run = database.get_run(run_id)
        if run is None:
            raise HTTPException(status_code=404, detail="Run not found")
        return _serialize_run_detail(run, database, orch)

    @app.get("/api/runs/{run_id}/events")
    async def stream_run_events(run_id: str, request: Request) -> StreamingResponse:
        _validate_identifier(run_id, "run_id")
        run = database.get_run(run_id)
        if run is None:
            raise HTTPException(status_code=404, detail="Run not found")

        queue = orch.subscribe(run_id, replay=True)

        async def _event_gen():
            try:
                # Immediately flush replayed events, closing cleanly once a terminal state is drained.
                while True:
                    if await request.is_disconnected():
                        break
                    try:
                        event = await asyncio.wait_for(queue.get(), timeout=0.5)
                        event_name = event.get("type") or "message"
                        payload = json.dumps(event, ensure_ascii=False)
                        yield f"event: {event_name}\ndata: {payload}\n\n"
                        if (
                            event.get("status") in TERMINAL_STATUSES
                            and not orch.is_run_active(run_id)
                            and queue.empty()
                        ):
                            break
                    except asyncio.TimeoutError:
                        current = database.get_run(run_id)
                        if (
                            current is not None
                            and current.status in TERMINAL_STATUSES
                            and not orch.is_run_active(run_id)
                            and queue.empty()
                        ):
                            snapshot = {
                                "seq": 0,
                                "type": "snapshot",
                                "run_id": run_id,
                                "step": current.step,
                                "status": current.status,
                                "message": current.progress_message,
                                "data": {},
                            }
                            yield f"event: snapshot\ndata: {json.dumps(snapshot, ensure_ascii=False)}\n\n"
                            break
                        yield ": keepalive\n\n"
            finally:
                orch.unsubscribe(run_id, queue)

        return StreamingResponse(
            _event_gen(),
            media_type="text/event-stream",
            headers={
                "Cache-Control": "no-cache",
                "Connection": "keep-alive",
                "X-Accel-Buffering": "no",
            },
        )

    @app.post("/api/runs/{run_id}/continue", status_code=202)
    async def continue_run(run_id: str) -> dict[str, Any]:
        _validate_identifier(run_id, "run_id")
        run = database.get_run(run_id)
        if run is None:
            raise HTTPException(status_code=404, detail="Run not found")
        if orch.is_run_active(run_id) or orch.is_run_locked(run_id):
            raise HTTPException(
                status_code=409,
                detail=f"Lượt chạy {run_id} đang được xử lý.",
            )
        if run.status not in {"paused_step3", "needs_frame_fix"}:
            raise HTTPException(
                status_code=409,
                detail=f"Không thể tiếp tục từ trạng thái '{run.status}'.",
            )
        shots = database.get_shots(run_id)
        if not shots:
            raise HTTPException(
                status_code=409,
                detail="Chưa có cảnh storyboard nào để tiếp tục.",
            )
        failing = [
            s.shot_index + 1
            for s in shots
            if not s.frame_path or not Path(s.frame_path).is_file() or not (s.qa1_result and s.qa1_result.passed)
        ]
        if failing:
            raise HTTPException(
                status_code=409,
                detail=f"Cảnh {failing} chưa đạt QA Chặng 1 — vui lòng sửa trước khi tạo video.",
            )
        prev_state = {
            "status": run.status,
            "step": run.step,
            "progress_message": run.progress_message,
            "error": run.error,
        }
        database.update_run(
            run_id,
            status="running",
            step=4,
            progress_message="Tiếp tục sang Bước 4: Tạo giọng đọc, dựng clip & kiểm duyệt cuối...",
            error=None,
        )
        try:
            orch.spawn_continue(run_id)
        except RunStateError as exc:
            database.update_run(run_id, **prev_state)
            raise HTTPException(status_code=409, detail=str(exc))
        return _serialize_run_detail(database.get_run(run_id) or run, database, orch)

    @app.post("/api/runs/{run_id}/resume", status_code=202)
    async def resume_run(run_id: str) -> dict[str, Any]:
        _validate_identifier(run_id, "run_id")
        run = database.get_run(run_id)
        if run is None:
            raise HTTPException(status_code=404, detail="Run not found")
        if orch.is_run_active(run_id) or orch.is_run_locked(run_id):
            raise HTTPException(
                status_code=409,
                detail=f"Lượt chạy {run_id} đang được xử lý.",
            )
        if run.status in {"completed", "completed_with_warnings", "policy_blocked"}:
            raise HTTPException(
                status_code=409,
                detail="Lượt chạy đã hoàn tất bước xuất video.",
            )
        prev_state = {
            "status": run.status,
            "step": run.step,
            "progress_message": run.progress_message,
            "error": run.error,
        }
        target_step = 4 if (run.status == "paused_step3" and run.step == 3) else run.step
        next_status = "running"
        database.update_run(
            run_id,
            status=next_status,
            step=target_step,
            progress_message="Đang tiếp tục lượt chạy từ bước gần nhất...",
            error=None,
        )
        try:
            if prev_state["status"] == "paused_step3" and prev_state["step"] == 3:
                orch.spawn_continue(run_id)
            else:
                orch.spawn_resume(run_id)
        except RunStateError as exc:
            database.update_run(run_id, **prev_state)
            raise HTTPException(status_code=409, detail=str(exc))
        return _serialize_run_detail(database.get_run(run_id) or run, database, orch)

    @app.post("/api/runs/{run_id}/shots/{shot_index}/regenerate")
    async def regenerate_shot(
        run_id: str,
        shot_index: int,
        body: RegenerateShotRequest,
    ) -> dict[str, Any]:
        _validate_identifier(run_id, "run_id")
        run = database.get_run(run_id)
        if run is None:
            raise HTTPException(status_code=404, detail="Run not found")
        if run.status in {"queued", "running"} or orch.is_run_active(run_id) or orch.is_run_locked(run_id):
            raise HTTPException(
                status_code=409,
                detail="Không thể sửa cảnh khi lượt chạy đang xử lý.",
            )
        try:
            updated = await orch.regenerate_single_shot(
                run_id=run_id,
                shot_index=shot_index,
                script_vi=body.script_vi,
                background_vi=body.background_vi,
                image_prompt_en=body.image_prompt_en,
                duration_sec=body.duration_sec,
            )
        except KeyError:
            raise HTTPException(status_code=404, detail="Shot not found")
        except RunStateError as exc:
            raise HTTPException(status_code=409, detail=str(exc))
        return _serialize_run_detail(updated, database, orch)

    @app.post("/api/runs/{run_id}/export")
    async def export_run(run_id: str, body: ExportRequest | None = None) -> dict[str, Any]:
        _validate_identifier(run_id, "run_id")
        if database.get_run(run_id) is None:
            raise HTTPException(status_code=404, detail="Run not found")
        req = body or ExportRequest()
        if orch.is_run_active(run_id) or orch.is_run_locked(run_id):
            raise HTTPException(
                status_code=409,
                detail="Lượt chạy đang được xử lý, vui lòng chờ hoàn tất.",
            )
        async with orch.get_run_lock(run_id):
            run = database.get_run(run_id)
            if run is None:
                raise HTTPException(status_code=404, detail="Run not found")

            if _is_hard_blocked(run):
                raise HTTPException(
                    status_code=409,
                    detail="Không thể xuất video: QA Chặng 2 chặn cứng do vi phạm chính sách lời thoại hoặc watermark.",
                )

            if not run.output_mp4 or not Path(run.output_mp4).is_file():
                raise HTTPException(status_code=409, detail="Video final.mp4 chưa sẵn sàng để xuất.")

            if _has_soft_warnings(run):
                if not req.allow_warning:
                    raise HTTPException(
                        status_code=409,
                        detail="Video còn cảnh báo mềm từ QA Chặng 2. Cần xác nhận allow_warning=true nếu vẫn muốn xuất (+0 win_score).",
                    )
                if not run.exported:
                    database.update_run(run_id, exported=True)
                return {
                    "download_url": f"/api/runs/{run_id}/media/output/{Path(run.output_mp4).name}",
                    "filename": f"videolab-{run_id}.mp4",
                    "win_score_delta": 0,
                    "warning_confirmed": True,
                    "exported": True,
                    "bundle_zip_url": f"/api/runs/{run_id}/bundle.zip",
                }

            if run.status != "completed":
                raise HTTPException(
                    status_code=409,
                    detail=f"Video chưa hoàn tất kiểm duyệt (status='{run.status}').",
                )

            delta = 0
            if not run.exported:
                if run.win_score_awarded < 2:
                    target_formula_id = run.pinned_formula_id or run.learned_formula_id
                    if target_formula_id:
                        database.award_formula_score(target_formula_id, delta=2, first_try_qa=False)
                        delta = 2
                database.update_run(
                    run_id,
                    exported=True,
                    win_score_awarded=run.win_score_awarded + delta,
                )

            return {
                "download_url": f"/api/runs/{run_id}/media/output/{Path(run.output_mp4).name}",
                "filename": f"videolab-{run_id}.mp4",
                "win_score_delta": delta,
                "warning_confirmed": False,
                "exported": True,
                "bundle_zip_url": f"/api/runs/{run_id}/bundle.zip",
            }

    @app.get("/api/runs/{run_id}/bundle.zip")
    async def download_bundle_zip(
        run_id: str,
        allow_warning: bool = Query(default=False),
    ) -> FileResponse:
        _validate_identifier(run_id, "run_id")
        run = database.get_run(run_id)
        if run is None:
            raise HTTPException(status_code=404, detail="Run not found")
        _enforce_download_gate(run, allow_warning=allow_warning)
        if not run.output_srt or not Path(run.output_srt).is_file():
            raise HTTPException(status_code=409, detail="Chưa có file phụ đề SRT để đóng gói ZIP.")
        shots = database.get_shots(run_id)
        clip_paths = [Path(s.clip_path) for s in shots if s.clip_path and Path(s.clip_path).is_file()]
        if not clip_paths:
            raise HTTPException(status_code=409, detail="Chưa có clip rời nào để đóng gói ZIP.")
        zip_path = cfg.runs_dir / run_id / "output" / "bundle.zip"
        await asyncio.to_thread(
            assembler.build_clips_zip,
            clip_paths,
            Path(run.output_srt),
            zip_path,
        )
        return FileResponse(
            zip_path,
            media_type="application/zip",
            filename=f"videolab-{run_id}-clips.zip",
            headers=_NOSNIFF_HEADERS,
        )

    @app.get("/api/runs/{run_id}/media/{kind}/{filename:path}")
    async def serve_run_media(
        run_id: str,
        kind: str,
        filename: str,
        download: str = Query(default=""),
        allow_warning: bool = Query(default=False),
    ) -> FileResponse:
        _validate_identifier(run_id, "run_id")
        if kind not in ALLOWED_MEDIA_KINDS:
            raise HTTPException(status_code=400, detail="Invalid media kind")
        is_download = _parse_bool_form(download)
        if is_download and kind == "output":
            run = database.get_run(run_id)
            if run is None:
                raise HTTPException(status_code=404, detail="Run not found")
            _enforce_download_gate(run, allow_warning=allow_warning)
        runs_root = cfg.runs_dir.resolve()
        run_dir = (runs_root / run_id).resolve()
        if not run_dir.is_relative_to(runs_root) or run_dir == runs_root:
            raise HTTPException(status_code=403, detail="Access denied")
        target = _safe_resolve_child(run_dir / kind, filename)
        media_type = _guess_media_type(target)
        if is_download:
            return FileResponse(
                target,
                media_type=media_type,
                filename=target.name,
                content_disposition_type="attachment",
                headers=_NOSNIFF_HEADERS,
            )
        return FileResponse(
            target,
            media_type=media_type,
            content_disposition_type="inline",
            headers=_NOSNIFF_HEADERS,
        )

    # ------------------------------------------------------------------
    # Optional Built Frontend SPA Mount
    # ------------------------------------------------------------------

    dist_dir = cfg.frontend_dist_dir.resolve()
    if dist_dir.is_dir() and (dist_dir / "index.html").is_file():
        @app.get("/{full_path:path}")
        async def spa_fallback(full_path: str) -> FileResponse:
            if full_path == "api" or full_path.startswith("api/"):
                raise HTTPException(status_code=404, detail="Not found")
            if full_path:
                candidate = (dist_dir / full_path).resolve()
                if candidate.is_relative_to(dist_dir) and candidate.is_file():
                    return FileResponse(candidate)
            return FileResponse(dist_dir / "index.html")

    return app


app = create_app()
