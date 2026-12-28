from __future__ import annotations

import asyncio
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw, ImageOps

from backend.db import Database
from backend.models import ProductLockSpec
from backend.pipeline.agy_client import AgyClient
from backend.pipeline.gflow_runner import GflowRunner
from backend.pipeline.ingestor import probe_video

MAX_CUSTOM_PRODUCT_PHOTOS = 4
_MAX_REF_EDGE = 1600
_TOKEN_RE = re.compile(r"\b[A-Z0-9][A-Z0-9%+\-]{1,15}\b")


def _normalize_image_to_png(src_path: Path, dest_path: Path) -> Path:
    dest_path.parent.mkdir(parents=True, exist_ok=True)
    with Image.open(src_path) as img:
        has_palette_alpha = img.mode == "P" and "transparency" in img.info
        transposed = ImageOps.exif_transpose(img)
        if transposed.mode in ("RGBA", "LA", "PA") or (
            transposed.mode == "P" and (has_palette_alpha or "transparency" in transposed.info)
        ):
            rgba = transposed.convert("RGBA")
            bg = Image.new("RGBA", rgba.size, (246, 244, 240, 255))
            normalized = Image.alpha_composite(bg, rgba).convert("RGB")
        else:
            normalized = transposed.convert("RGB")
        if max(normalized.size) > _MAX_REF_EDGE:
            normalized.thumbnail((_MAX_REF_EDGE, _MAX_REF_EDGE), Image.Resampling.LANCZOS)
        normalized.save(dest_path, format="PNG")
    return dest_path


def _extract_candidate_frames(source_video: Path, refs_dir: Path) -> list[Path]:
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("ffmpeg is not installed or not on PATH")

    info = probe_video(source_video)
    duration = max(0.5, float(info.get("duration_sec") or 0.5))
    timestamps = (round(duration * 0.22, 3), round(duration * 0.58, 3))

    refs_dir.mkdir(parents=True, exist_ok=True)
    candidates: list[Path] = []
    for idx, ts in enumerate(timestamps, start=1):
        out_png = refs_dir / f"candidate_{idx:02d}.png"
        cmd = [
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            f"{ts:.3f}",
            "-i",
            str(source_video),
            "-frames:v",
            "1",
            str(out_png),
        ]
        try:
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
        except subprocess.TimeoutExpired as exc:
            raise RuntimeError(
                f"ffmpeg candidate frame extraction timed out after 30s for {source_video}"
            ) from exc
        if proc.returncode == 0 and out_png.is_file():
            candidates.append(out_png)
    if not candidates:
        raise RuntimeError(f"Could not extract candidate frames from {source_video}")
    return candidates


def _crop_with_safe_margin(
    src_path: Path,
    dest_path: Path,
    bbox: Any = None,
    margin_ratio: float = 0.12,
) -> Path:
    with Image.open(src_path) as img:
        rgb = img.convert("RGB")
        w, h = rgb.size
        if (
            isinstance(bbox, (list, tuple))
            and len(bbox) == 4
            and all(isinstance(v, (int, float)) for v in bbox)
        ):
            x1, y1, x2, y2 = (float(v) for v in bbox)
            # Support normalized [0..1] or pixel coordinates.
            if max(abs(x1), abs(y1), abs(x2), abs(y2)) <= 1.05:
                x1, x2 = x1 * w, x2 * w
                y1, y2 = y1 * h, y2 * h
            if x2 > x1 + 8 and y2 > y1 + 8:
                pad_x = (x2 - x1) * margin_ratio
                pad_y = (y2 - y1) * margin_ratio
                crop_box = (
                    max(0, int(round(x1 - pad_x))),
                    max(0, int(round(y1 - pad_y))),
                    min(w, int(round(x2 + pad_x))),
                    min(h, int(round(y2 + pad_y))),
                )
                rgb = rgb.crop(crop_box)
        dest_path.parent.mkdir(parents=True, exist_ok=True)
        rgb.save(dest_path, format="PNG")
    return dest_path


def _infer_category(text: str) -> str:
    low = (text or "").lower()
    if any(k in low for k in ("nồi", "bếp", "hộp", "ly", "gia dụng", "kệ", "bình nước")):
        return "Gia dụng"
    if any(k in low for k in ("áo", "váy", "quần", "túi", "giày", "thời trang", "vải")):
        return "Thời trang"
    if any(k in low for k in ("bánh", "trà", "cà phê", "snack", "ăn")):
        return "Ẩm thực"
    if any(k in low for k in ("tai nghe", "sạc", "điện thoại", "cáp", "chuột", "bàn phím")):
        return "Công nghệ"
    return "Mỹ phẩm"


def _parse_dimensions(raw: Any) -> dict[str, float]:
    defaults = {"height": 9.5, "width": 3.2, "depth": 3.2}
    if not isinstance(raw, dict):
        return defaults
    out: dict[str, float] = {}
    for key, fallback in defaults.items():
        val = raw.get(key)
        try:
            num = float(val)
            out[key] = round(num, 2) if num > 0 else fallback
        except (TypeError, ValueError):
            out[key] = fallback
    return out


def _parse_scale_anchors(raw: Any) -> dict[str, Any]:
    default_ratio = 0.55
    default_prop = "Fits comfortably in an adult palm"
    if not isinstance(raw, dict):
        return {"hand_height_ratio": default_ratio, "prop_comparison": default_prop}
    ratio_val = raw.get("hand_height_ratio", default_ratio)
    try:
        ratio = max(0.1, min(1.2, round(float(ratio_val), 2)))
    except (TypeError, ValueError):
        ratio = default_ratio
    prop = str(raw.get("prop_comparison") or default_prop).strip()
    return {"hand_height_ratio": ratio, "prop_comparison": prop}


def _build_custom_lock_prompt(custom_product_note: str) -> str:
    note_line = custom_product_note.strip() or "(none provided)"
    return (
        "Inspect ONLY the attached user-uploaded ground-truth product photos.\n"
        f"User product note: {note_line}\n"
        "Strict grounding rules:\n"
        "- Do NOT reference, guess, or copy any product name or claim from any external video.\n"
        "- Transcribe exact_label_text strictly verbatim from what is visible on the packaging (plus explicit model/spec tokens in the user note).\n"
        "- Describe shape/geometry, colors, materials, realistic dimensions in cm, and hand scale ratio.\n\n"
        "Return ONLY a single JSON object:\n"
        "{\n"
        '  "category": "Mỹ phẩm | Gia dụng | Thời trang | Ẩm thực | Công nghệ | Khác",\n'
        '  "product_name": "...",\n'
        '  "exact_label_text": ["..."],\n'
        '  "geometry": "...",\n'
        '  "colors_materials": "...",\n'
        '  "estimated_dimensions_cm": {"height": 10.0, "width": 4.0, "depth": 4.0},\n'
        '  "scale_anchors": {"hand_height_ratio": 0.6, "prop_comparison": "..."},\n'
        '  "immutable_invariants": ["..."]\n'
        "}"
    )


def _build_video_lock_prompt() -> str:
    return (
        "Inspect the two attached candidate video frames and identify the clearest product view.\n"
        "Estimate a tight bounding box [x1, y1, x2, y2] (normalized 0.0 to 1.0) around the hero product "
        "in the best frame (best_frame_index is 0 or 1).\n"
        "Transcribe exact_label_text verbatim from the packaging only; do not invent claims.\n\n"
        "Return ONLY a single JSON object:\n"
        "{\n"
        '  "best_frame_index": 0,\n'
        '  "bbox": [0.2, 0.2, 0.8, 0.85],\n'
        '  "category": "Mỹ phẩm | Gia dụng | Thời trang | Ẩm thực | Công nghệ | Khác",\n'
        '  "product_name": "...",\n'
        '  "exact_label_text": ["..."],\n'
        '  "geometry": "...",\n'
        '  "colors_materials": "...",\n'
        '  "estimated_dimensions_cm": {"height": 9.5, "width": 3.2, "depth": 3.2},\n'
        '  "scale_anchors": {"hand_height_ratio": 0.55, "prop_comparison": "..."},\n'
        '  "immutable_invariants": ["..."]\n'
        "}"
    )


async def build_product_lock(
    run_dir: Path,
    agy: AgyClient,
    source_video: Path | None = None,
    custom_product_photos: list[Path] | None = None,
    custom_product_note: str = "",
    demo_mode: bool = False,
) -> ProductLockSpec:
    """Build a strict ProductLockSpec from uploaded custom photos or source video frames."""
    refs_dir = Path(run_dir) / "product_refs"
    refs_dir.mkdir(parents=True, exist_ok=True)
    note = (custom_product_note or "").strip()

    # Mode A: Uploaded custom product photos take absolute priority; ignore source_video completely.
    if custom_product_photos:
        if len(custom_product_photos) > MAX_CUSTOM_PRODUCT_PHOTOS:
            raise ValueError(
                f"At most {MAX_CUSTOM_PRODUCT_PHOTOS} custom product photos are supported"
            )
        norm_paths: list[Path] = []
        for idx, raw_photo in enumerate(custom_product_photos, start=1):
            src = Path(raw_photo)
            if not src.is_file():
                raise FileNotFoundError(f"Custom product photo not found: {src}")
            dest = refs_dir / f"custom_ref_{idx:02d}.png"
            await asyncio.to_thread(_normalize_image_to_png, src, dest)
            norm_paths.append(dest)

        if demo_mode:
            product_name = note or "Sản phẩm tải lên"
            tokens = _TOKEN_RE.findall(note)
            label_tokens = tokens if tokens else ([product_name] if product_name else [])
            return ProductLockSpec(
                category=_infer_category(product_name),
                product_name=product_name,
                reference_images=[str(p) for p in norm_paths],
                exact_label_text=label_tokens,
                geometry="Giữ nguyên đúng hình khối và tỷ lệ từ ảnh sản phẩm tải lên",
                colors_materials="Giữ nguyên màu sắc, chất liệu và bố cục nhãn theo ảnh tải lên",
                estimated_dimensions_cm={"height": 11.0, "width": 4.2, "depth": 3.5},
                scale_anchors={
                    "hand_height_ratio": 0.6,
                    "prop_comparison": "Nằm gọn vừa phải trong lòng bàn tay người lớn",
                },
                immutable_invariants=[
                    "Chỉ dùng đúng bao bì và màu sắc từ ảnh sản phẩm người dùng tải lên",
                    "Không thêm tem giảm giá, huy hiệu chứng nhận hay logo hãng khác",
                ],
                source_origin="custom_upload",
            )

        payload = await agy.ask_json(
            _build_custom_lock_prompt(note),
            media=[
                (p, f"Uploaded ground-truth product photo {idx}")
                for idx, p in enumerate(norm_paths, start=1)
            ],
        )
        product_name = str(payload.get("product_name") or "").strip() or note or "Sản phẩm tải lên"
        raw_labels = payload.get("exact_label_text")
        labels = (
            [str(t).strip() for t in raw_labels if str(t).strip()]
            if isinstance(raw_labels, list)
            else []
        )
        if not labels and note:
            labels = _TOKEN_RE.findall(note) or [note]
        invariants = (
            [str(t).strip() for t in (payload.get("immutable_invariants") or []) if str(t).strip()]
        ) or ["Preserve exact packaging shape, colors, and front label spelling from uploaded photos"]
        return ProductLockSpec(
            category=str(payload.get("category") or _infer_category(product_name)).strip(),
            product_name=product_name,
            reference_images=[str(p) for p in norm_paths],
            exact_label_text=labels,
            geometry=str(payload.get("geometry") or "").strip(),
            colors_materials=str(payload.get("colors_materials") or "").strip(),
            estimated_dimensions_cm=_parse_dimensions(payload.get("estimated_dimensions_cm")),
            scale_anchors=_parse_scale_anchors(payload.get("scale_anchors")),
            immutable_invariants=invariants,
            source_origin="custom_upload",
        )

    # Mode B: Source video only — extract 2 candidate frames and crop cleanly.
    if source_video is None:
        raise ValueError("Provide either custom_product_photos or source_video")
    src_video = Path(source_video)
    if not src_video.is_file():
        raise FileNotFoundError(f"Source video not found: {src_video}")

    candidates = await asyncio.to_thread(_extract_candidate_frames, src_video, refs_dir)
    if demo_mode:
        crop_path = refs_dir / "ref_front.png"
        scale_path = refs_dir / "ref_scale.png"
        await asyncio.to_thread(
            _crop_with_safe_margin, candidates[0], crop_path, [0.18, 0.16, 0.82, 0.84], 0.08
        )
        second_src = candidates[1] if len(candidates) > 1 else candidates[0]
        await asyncio.to_thread(_normalize_image_to_png, second_src, scale_path)
        return ProductLockSpec(
            category="Mỹ phẩm",
            product_name=note or "Serum Vitamin C 15%",
            reference_images=[str(crop_path), str(scale_path)],
            exact_label_text=["VITAMIN C", "15% SERUM", "30ML"],
            geometry="Chai thủy tinh hình trụ đứng, vai bo tròn, nắp ống nhỏ giọt",
            colors_materials="Thân thủy tinh nâu hổ phách bán trong suốt, nắp cao su đen mờ, nhãn giấy kem chữ đen",
            estimated_dimensions_cm={"height": 9.5, "width": 3.2, "depth": 3.2},
            scale_anchors={
                "hand_height_ratio": 0.55,
                "prop_comparison": "Cao khoảng 2/3 lon nước ngọt 330ml, nằm gọn trong lòng bàn tay",
            },
            immutable_invariants=[
                "Giữ nguyên chính tả và bố cục nhãn mặt trước",
                "Không đổi màu thân chai nâu hổ phách sang trong suốt",
                "Không tự thêm tem giảm giá hay huy hiệu chứng nhận",
            ],
            source_origin="source_video",
        )

    payload = await agy.ask_json(
        _build_video_lock_prompt(),
        media=[
            (p, f"Candidate frame {idx}") for idx, p in enumerate(candidates, start=1)
        ],
    )
    try:
        best_idx = int(payload.get("best_frame_index") or 0)
    except (TypeError, ValueError):
        best_idx = 0
    best_idx = max(0, min(len(candidates) - 1, best_idx))
    other_idx = 1 - best_idx if len(candidates) > 1 else best_idx

    crop_path = refs_dir / "ref_front.png"
    scale_path = refs_dir / "ref_scale.png"
    await asyncio.to_thread(
        _crop_with_safe_margin,
        candidates[best_idx],
        crop_path,
        payload.get("bbox"),
        0.12,
    )
    await asyncio.to_thread(_normalize_image_to_png, candidates[other_idx], scale_path)

    product_name = str(payload.get("product_name") or note or "Sản phẩm tham khảo").strip()
    raw_labels = payload.get("exact_label_text")
    labels = (
        [str(t).strip() for t in raw_labels if str(t).strip()]
        if isinstance(raw_labels, list)
        else []
    )
    invariants = (
        [str(t).strip() for t in (payload.get("immutable_invariants") or []) if str(t).strip()]
    ) or ["Preserve exact packaging shape, colors, and front label spelling"]
    return ProductLockSpec(
        category=str(payload.get("category") or _infer_category(product_name)).strip(),
        product_name=product_name,
        reference_images=[str(crop_path), str(scale_path)],
        exact_label_text=labels,
        geometry=str(payload.get("geometry") or "").strip(),
        colors_materials=str(payload.get("colors_materials") or "").strip(),
        estimated_dimensions_cm=_parse_dimensions(payload.get("estimated_dimensions_cm")),
        scale_anchors=_parse_scale_anchors(payload.get("scale_anchors")),
        immutable_invariants=invariants,
        source_origin="source_video",
    )


def _create_neutral_seed_png(path: Path) -> Path:
    """Create a neutral studio portrait silhouette seed image for auto_synth character generation."""
    path.parent.mkdir(parents=True, exist_ok=True)
    width, height = 768, 1344
    img = Image.new("RGB", (width, height), color=(244, 238, 229))
    draw = ImageDraw.Draw(img)

    # Subtle warm studio card & halo behind the neutral portrait silhouette
    draw.rounded_rectangle(
        (56, 80, width - 56, height - 80),
        radius=56,
        fill=(250, 246, 240),
        outline=(226, 214, 198),
        width=4,
    )
    draw.ellipse((144, 250, 624, 730), fill=(235, 225, 212))

    # Minimal head + neck + shoulders silhouette in calm neutral taupe-slate
    silhouette_rgb = (138, 126, 118)
    draw.ellipse((286, 360, 482, 578), fill=silhouette_rgb)
    draw.rounded_rectangle((344, 548, 424, 652), radius=24, fill=silhouette_rgb)
    draw.pieslice((156, 622, 612, 1190), start=180, end=360, fill=silhouette_rgb)
    draw.rectangle((156, 906, 612, 1080), fill=silhouette_rgb)
    draw.rounded_rectangle((156, 980, 612, 1130), radius=48, fill=(250, 246, 240))

    img.save(path, format="PNG")
    return path


async def resolve_character_refs(
    mode: str,
    run_dir: Path,
    db: Database,
    gflow: GflowRunner,
    project_id: str,
    profile: str = "default",
    persona_hint: str = "",
    character_id: str | None = None,
) -> tuple[list[Path], str]:
    """Resolve local character reference paths and persona description for Nano Banana 3."""
    norm_mode = (mode or "auto_pov").strip()

    if norm_mode == "auto_pov":
        return ([], "hands-only POV, no human face visible")

    if norm_mode == "auto_synth":
        target_dir = Path(run_dir)
        target_dir.mkdir(parents=True, exist_ok=True)
        synth_path = target_dir / "synth_char.png"
        persona_desc = (
            persona_hint.strip()
            or "Young Vietnamese UGC reviewer, natural soft daylight, warm minimal style"
        )
        if synth_path.is_file() and synth_path.stat().st_size > 0:
            return ([synth_path], persona_desc)
        synth_prompt = (
            "Neutral studio portrait reference of a fictional adult creator for consistent UGC product reviews. "
            f"Persona: {persona_desc}. Natural skin texture, relaxed closed-lip gentle smile, "
            "soft window daylight, clean cream background, 9:16 vertical framing, no text, no watermark."
        )
        seed_path = target_dir / "char_seed.png"
        await asyncio.to_thread(_create_neutral_seed_png, seed_path)

        result = await gflow.generate_image_i2i(
            prompt=synth_prompt,
            refs=[seed_path],
            out_file=synth_path,
            project_id=project_id,
            profile=profile,
            model="nano3",
            aspect="9:16",
            shot_label="CHAR",
            product_name=persona_desc[:28],
        )
        return ([Path(result)], persona_desc)

    lookup_id = character_id if norm_mode == "saved" and character_id else norm_mode
    character = db.get_character(lookup_id)
    if character is None:
        raise KeyError(f"Saved character not found: {lookup_id}")

    char_refs: list[Path] = []
    if character.face_path:
        face = Path(character.face_path)
        if face.is_file():
            char_refs.append(face)
    if character.body_path:
        body = Path(character.body_path)
        if body.is_file():
            char_refs.append(body)
    if not char_refs:
        raise FileNotFoundError(
            f"Saved character '{character.name}' has no accessible local reference images"
        )

    notes = character.notes.strip() or f"Creator {character.name}"
    return (char_refs, notes)
