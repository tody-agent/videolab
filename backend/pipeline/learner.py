from __future__ import annotations

import asyncio
import json
import math
import re
import shutil
import subprocess
import tempfile
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw, ImageFont, ImageOps

from backend.db import Database
from backend.models import LessonCard, NarrativeBeat, TrendFormula
from backend.pipeline.agy_client import AgyClient
from backend.pipeline.ingestor import probe_video

_SCDET_TIME_RE = re.compile(r"lavfi\.scd\.time:\s*([0-9]+(?:\.[0-9]+)?)")
_FONT_CANDIDATES = (
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
)


def _load_font(size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    for candidate in _FONT_CANDIDATES:
        if Path(candidate).is_file():
            try:
                return ImageFont.truetype(candidate, size=size)
            except OSError:
                continue
    return ImageFont.load_default()


def _dedupe_timestamps(times: list[float], min_gap: float = 0.35) -> list[float]:
    result: list[float] = []
    for t in sorted(times):
        if not result or abs(t - result[-1]) >= min_gap:
            result.append(round(t, 3))
    return result


def _sample_timestamps_for_sheet(
    detected_cuts: list[float], duration_sec: float, max_tiles: int = 6
) -> list[float]:
    """Return sorted scene cut/sample timestamps (>= 2 and <= max_tiles)."""
    dur = max(0.5, float(duration_sec))
    cleaned_cuts = _dedupe_timestamps(
        [t for t in detected_cuts if 0.15 < t < max(0.2, dur - 0.15)]
    )

    if len(cleaned_cuts) >= 2:
        # Include opening frame before first cut + cuts, capped cleanly at max_tiles.
        combined = [min(0.25, dur * 0.1), *cleaned_cuts]
        if combined[-1] < dur * 0.85:
            combined.append(round(dur * 0.9, 3))
        combined = _dedupe_timestamps(combined, min_gap=0.35)
        if len(combined) > max_tiles:
            step = (len(combined) - 1) / (max_tiles - 1)
            combined = [combined[int(round(i * step))] for i in range(max_tiles)]
        return combined

    # Fallback: evenly spaced representative timestamps merged with any single cut detected.
    base_ratios = (0.12, 0.38, 0.64, 0.88)
    fallback = [round(dur * r, 3) for r in base_ratios]
    merged = _dedupe_timestamps([*cleaned_cuts, *fallback], min_gap=0.3)
    if len(merged) < 2:
        return [round(dur * 0.25, 3), round(dur * 0.75, 3)]
    return merged[:max_tiles]


def _extract_frame(ffmpeg: str, video_path: Path, timestamp: float, out_png: Path) -> bool:
    cmd = [
        ffmpeg,
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-ss",
        f"{max(0.0, timestamp):.3f}",
        "-i",
        str(video_path),
        "-frames:v",
        "1",
        str(out_png),
    ]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(
            f"ffmpeg frame extraction timed out after 30s for {video_path}"
        ) from exc
    return proc.returncode == 0 and out_png.is_file() and out_png.stat().st_size > 0


def _build_contact_sheet(
    tile_entries: list[tuple[float, Path]], out_path: Path
) -> Path:
    count = len(tile_entries)
    cols = 2 if count <= 4 else 3
    rows = max(1, math.ceil(count / cols))
    tile_w, tile_h = 320, 568
    gutter = 12
    sheet_w = cols * tile_w + (cols + 1) * gutter
    sheet_h = rows * tile_h + (rows + 1) * gutter

    canvas = Image.new("RGB", (sheet_w, sheet_h), color=(24, 26, 30))
    draw = ImageDraw.Draw(canvas)
    font = _load_font(22)

    for idx, (ts, frame_path) in enumerate(tile_entries):
        row = idx // cols
        col = idx % cols
        x0 = gutter + col * (tile_w + gutter)
        y0 = gutter + row * (tile_h + gutter)
        with Image.open(frame_path) as img:
            rgb = img.convert("RGB")
            fitted = ImageOps.pad(
                rgb,
                (tile_w, tile_h),
                method=Image.Resampling.LANCZOS,
                color=(32, 34, 38),
            )
        canvas.paste(fitted, (x0, y0))

        label = f"#{idx + 1} · {ts:.1f}s"
        bbox = draw.textbbox((0, 0), label, font=font)
        tw = bbox[2] - bbox[0]
        th = bbox[3] - bbox[1]
        draw.rounded_rectangle(
            (x0 + 10, y0 + 10, x0 + 10 + tw + 20, y0 + 10 + th + 12),
            radius=10,
            fill=(16, 18, 22),
        )
        draw.text((x0 + 20, y0 + 15), label, fill=(248, 250, 252), font=font)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(out_path, format="JPEG", quality=90)
    return out_path


def extract_scenes_ffmpeg(
    video_path: Path, out_dir: Path, threshold: float = 12.0
) -> tuple[list[float], Path]:
    """Detect scene cuts using ffmpeg scdet (with evenly spaced fallback) and build a contact sheet JPEG."""
    src = Path(video_path)
    if not src.is_file():
        raise FileNotFoundError(f"Source video not found: {src}")

    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("ffmpeg is not installed or not on PATH")

    info = probe_video(src)
    duration_sec = max(0.5, float(info.get("duration_sec") or 0.5))

    scdet_cmd = [
        ffmpeg,
        "-hide_banner",
        "-i",
        str(src),
        "-filter:v",
        f"scdet=threshold={threshold}:sc_pass=1",
        "-f",
        "null",
        "-",
    ]
    try:
        proc = subprocess.run(scdet_cmd, capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(
            f"ffmpeg scdet scene detection timed out after 120s for {src}"
        ) from exc
    stderr = proc.stderr or ""
    detected_cuts = [float(m.group(1)) for m in _SCDET_TIME_RE.finditer(stderr)]
    scene_times = _sample_timestamps_for_sheet(detected_cuts, duration_sec, max_tiles=6)

    target_dir = Path(out_dir)
    target_dir.mkdir(parents=True, exist_ok=True)
    contact_sheet_path = target_dir / "contact_sheet.jpg"

    tile_entries: list[tuple[float, Path]] = []
    with tempfile.TemporaryDirectory(prefix="videolab_scdet_") as tmp:
        tmp_dir = Path(tmp)
        for idx, ts in enumerate(scene_times, start=1):
            frame_png = tmp_dir / f"tile_{idx:02d}.png"
            if not _extract_frame(ffmpeg, src, ts, frame_png):
                _extract_frame(ffmpeg, src, max(0.0, duration_sec - 0.1), frame_png)
            if frame_png.is_file():
                tile_entries.append((ts, frame_png))

        if not tile_entries:
            raise RuntimeError(f"Failed to extract any frames from {src}")
        _build_contact_sheet(tile_entries, contact_sheet_path)

    return scene_times, contact_sheet_path


def _try_rea_video_extract(video_path: Path, out_dir: Path) -> tuple[list[float], Path] | None:
    """Optionally use rea-video if installed on PATH; return None to fall back to ffmpeg."""
    rea_bin = shutil.which("rea-video")
    if not rea_bin:
        return None
    target_dir = Path(out_dir)
    target_dir.mkdir(parents=True, exist_ok=True)
    rea_out = target_dir / "rea_scenes"
    try:
        proc = subprocess.run(
            [rea_bin, "decompose", str(video_path), "--out", str(rea_out)],
            capture_output=True,
            text=True,
            timeout=120,
        )
        if proc.returncode != 0:
            return None
        meta_file = rea_out / "scenes.json"
        sheet_candidates = list(rea_out.glob("*contact*.jpg")) + list(
            rea_out.glob("*sheet*.jpg")
        )
        if meta_file.is_file() and sheet_candidates:
            data = json.loads(meta_file.read_text(encoding="utf-8"))
            times = [float(s.get("start_sec", 0.0)) for s in (data.get("scenes") or [])]
            dest_sheet = target_dir / "contact_sheet.jpg"
            shutil.copy2(sheet_candidates[0], dest_sheet)
            if len(times) >= 2:
                return _dedupe_timestamps(times)[:6], dest_sheet
    except Exception:
        return None
    return None


def _default_lessons_for_category(category: str) -> list[LessonCard]:
    if category == "Gia dụng":
        return [
            LessonCard(
                title="Mở bằng tình huống quen thuộc",
                category="Hook",
                insight_vi="Cho thấy nhu cầu sắp xếp gọn gàng ngay 2 giây đầu giúp người xem dễ đồng cảm.",
                takeaway_vi="Mở cảnh 1 bằng góc bàn thực tế trước khi thao tác.",
            ),
            LessonCard(
                title="Thao tác 1 tay rõ ràng",
                category="Nhịp cắt",
                insight_vi="Chuyển động đơn giản dễ theo dõi giúp người xem hiểu nhanh cách dùng.",
                takeaway_vi="Dành hẳn 1 cảnh cận thao tác sản phẩm không rối mắt.",
            ),
            LessonCard(
                title="Neo kích thước bằng vật xung quanh",
                category="Khung hình",
                insight_vi="Đặt sản phẩm cạnh ly nước hoặc mặt kệ giúp tránh hiểu nhầm cỡ thật.",
                takeaway_vi="Giữ tỷ lệ sản phẩm nhất quán giữa các cảnh.",
            ),
            LessonCard(
                title="CTA trung thực, an toàn",
                category="CTA an toàn",
                insight_vi="Gợi ý người xem kiểm tra thông số kích thước giúp tăng tin tưởng.",
                takeaway_vi="Mời tham khảo giỏ hàng thay vì cam kết quá mức.",
            ),
        ]
    if category == "Thời trang":
        return [
            LessonCard(
                title="Soi chất liệu ngay khung đầu",
                category="Hook",
                insight_vi="Khách hàng quan tâm độ rũ và chất vải thật trước khi xem giá.",
                takeaway_vi="Mở cảnh 1 bằng góc cận bề mặt vải dưới ánh sáng tự nhiên.",
            ),
            LessonCard(
                title="Chuyển 3 góc nhanh đều nhịp",
                category="Nhịp cắt",
                insight_vi="Đổi góc cận, phẳng và tổng thể giúp video gọn gàng không nhàm chán.",
                takeaway_vi="Giữ mỗi cảnh khoảng 3.5–4.5 giây.",
            ),
            LessonCard(
                title="Màu thật dưới ánh sáng cửa sổ",
                category="Khung hình",
                insight_vi="Giảm filter đổi màu giúp hạn chế hoàn hàng do lệch tông.",
                takeaway_vi="Ưu tiên nền trung tính để nổi bật màu sản phẩm.",
            ),
            LessonCard(
                title="Nhắc xem bảng size ở giỏ hàng",
                category="CTA an toàn",
                insight_vi="Tư vấn đối chiếu số đo tạo cảm giác chân thật và đúng chính sách.",
                takeaway_vi="Không cam kết hợp tuyệt đối với mọi dáng người.",
            ),
        ]
    return [
        LessonCard(
            title="Hook trực diện trong 3 giây đầu",
            category="Hook",
            insight_vi="Đưa sản phẩm vào tay ngay khung đầu giúp dừng ngón tay lướt trên bảng tin.",
            takeaway_vi="Mở cảnh 1 bằng tay cầm chính diện kèm 1 câu gợi mở ngắn.",
        ),
        LessonCard(
            title="Nhịp cắt gọn 3.5–4.5 giây",
            category="Nhịp cắt",
            insight_vi="Mỗi cảnh chỉ truyền tải 1 thông tin hình ảnh giúp người xem theo dõi mượt.",
            takeaway_vi="Xen kẽ góc cận nhãn và góc thử kết cấu trên mu bàn tay.",
        ),
        LessonCard(
            title="Khóa tỷ lệ bàn tay thật",
            category="Khung hình",
            insight_vi="Người mua dễ tin kích cỡ thật khi chai nằm gọn trong lòng bàn tay.",
            takeaway_vi="Chừa thoáng 22% đáy và 15% mép phải cho giao diện TikTok.",
        ),
        LessonCard(
            title="CTA trải nghiệm an toàn chính sách",
            category="CTA an toàn",
            insight_vi="Lời chia sẻ cảm nhận dịu nhẹ giữ an toàn TikTok Shop mà vẫn thuyết phục.",
            takeaway_vi="Mời người xem đọc nhãn và tham khảo thông tin ở giỏ hàng.",
        ),
    ]


def _default_beats_from_times(
    scene_times: list[float], duration_sec: float, category: str
) -> list[NarrativeBeat]:
    dur = max(4.0, float(duration_sec or 16.0))
    boundaries = [0.0, *[t for t in scene_times if 0.2 < t < dur - 0.2], dur]
    boundaries = _dedupe_timestamps(boundaries, min_gap=0.4)
    if len(boundaries) < 3:
        boundaries = [0.0, round(dur * 0.25, 1), round(dur * 0.55, 1), round(dur * 0.8, 1), round(dur, 1)]

    roles = ("Hook", "Texture" if category == "Mỹ phẩm" else "Demo", "Label", "CTA")
    summaries = (
        "Cận cảnh sản phẩm trong tay dưới ánh sáng tự nhiên, mở câu hỏi ngắn.",
        "Trình diễn kết cấu và thao tác thực tế rõ nét.",
        "Giữ thẳng nhãn mặt trước để người xem tự kiểm chứng thông tin.",
        "Gợi ý xem chi tiết và thông tin sản phẩm trong giỏ hàng.",
    )
    camera_notes = (
        "POV cận, nền sáng gọn",
        "Macro 45 độ, chuyển động chậm",
        "Chính diện ổn định",
        "Tĩnh, chừa vùng đáy 22%",
    )

    beats: list[NarrativeBeat] = []
    for idx in range(min(4, len(boundaries) - 1)):
        start = boundaries[idx]
        end = boundaries[idx + 1] if idx < 3 else boundaries[-1]
        beats.append(
            NarrativeBeat(
                window_label=f"{start:.0f}–{end:.0f}s",
                start_sec=round(start, 2),
                end_sec=round(end, 2),
                role=roles[idx % len(roles)],
                summary_vi=summaries[idx % len(summaries)],
                camera_note=camera_notes[idx % len(camera_notes)],
            )
        )
    return beats


def _infer_demo_category(source_url: str) -> str:
    low = (source_url or "").lower()
    if any(k in low for k in ("gia-dung", "bep", "kitchen", "home", "noi", "hop")):
        return "Gia dụng"
    if any(k in low for k in ("thoi-trang", "fashion", "vay", "ao", "quan", "tui")):
        return "Thời trang"
    return "Mỹ phẩm"


def _normalize_lessons(raw_items: Any, category: str) -> list[LessonCard]:
    cards: list[LessonCard] = []
    if isinstance(raw_items, list):
        for item in raw_items:
            if isinstance(item, dict):
                cards.append(
                    LessonCard(
                        title=str(item.get("title") or "Bài học cấu trúc").strip(),
                        category=str(item.get("category") or "").strip(),
                        insight_vi=str(item.get("insight_vi") or item.get("insight") or "").strip(),
                        takeaway_vi=str(item.get("takeaway_vi") or item.get("takeaway") or "").strip(),
                    )
                )
    if len(cards) >= 4:
        return cards[:4]
    defaults = _default_lessons_for_category(category)
    for fallback in defaults:
        if len(cards) >= 4:
            break
        cards.append(fallback)
    return cards


def _normalize_beats(
    raw_items: Any, scene_times: list[float], duration_sec: float, category: str
) -> list[NarrativeBeat]:
    beats: list[NarrativeBeat] = []
    if isinstance(raw_items, list):
        for idx, item in enumerate(raw_items):
            if not isinstance(item, dict):
                continue
            try:
                start = float(item.get("start_sec") or 0.0)
            except (TypeError, ValueError):
                start = 0.0
            if not math.isfinite(start) or start < 0.0:
                start = 0.0
            raw_end = item.get("end_sec")
            try:
                end = float(raw_end) if raw_end is not None else start
            except (TypeError, ValueError):
                end = start
            if not math.isfinite(end) or end < start:
                end = start
            label = str(item.get("window_label") or f"{start:.0f}–{end:.0f}s").strip()
            beats.append(
                NarrativeBeat(
                    window_label=label,
                    start_sec=round(start, 2),
                    end_sec=round(max(start, end), 2),
                    role=str(item.get("role") or f"Beat {idx + 1}").strip(),
                    summary_vi=str(item.get("summary_vi") or item.get("summary") or "").strip(),
                    camera_note=str(item.get("camera_note") or "").strip(),
                )
            )
    return beats if beats else _default_beats_from_times(scene_times, duration_sec, category)


def _build_learner_prompt(duration_sec: float, scene_times: list[float]) -> str:
    cuts_str = ", ".join(f"{t:.2f}s" for t in scene_times)
    return (
        "Analyze the attached reference short-form affiliate video and its scene contact sheet.\n"
        f"Total duration: {duration_sec:.2f}s. Detected cut/sample timestamps: [{cuts_str}].\n"
        "IMPORTANT LANGUAGE & AUDIO RULES:\n"
        "- The source video may be in ANY language (Vietnamese, Chinese/Douyin, English, Thai, "
        "Korean, Japanese, etc.) OR may be silent / music-only with no spoken narration.\n"
        "- Detect the source_language code ('vi', 'zh', 'en', 'th', 'ko', 'ja', 'silent', or 'unknown').\n"
        "- Regardless of the source language, ALL analytical output fields (category, title, hook_pattern, "
        "why_it_works, lessons, and beat_map summary_vi/camera_note) MUST be written in clear, concise Vietnamese.\n"
        "- Do NOT copy unverified medical or absolute sales claims.\n\n"
        "Return ONLY a single JSON object with this exact schema:\n"
        "{\n"
        '  "category": "Mỹ phẩm | Gia dụng | Thời trang | Ẩm thực | Công nghệ | Khác",\n'
        '  "title": "Short Vietnamese formula title",\n'
        '  "hook_pattern": "Why the opening 3 seconds stop scrolling (Vietnamese)",\n'
        '  "pacing_sec_per_cut": 3.5,\n'
        '  "source_language": "vi|zh|en|th|silent|unknown",\n'
        '  "why_it_works": "Concise Vietnamese explanation of retention & conversion",\n'
        '  "beat_map": [\n'
        '    {"window_label": "0–3s", "start_sec": 0.0, "end_sec": 3.0, "role": "Hook", "summary_vi": "...", "camera_note": "..."}\n'
        "  ],\n"
        '  "lessons": [\n'
        '    {"title": "...", "category": "Hook", "insight_vi": "...", "takeaway_vi": "..."},\n'
        '    {"title": "...", "category": "Nhịp cắt", "insight_vi": "...", "takeaway_vi": "..."},\n'
        '    {"title": "...", "category": "Khung hình", "insight_vi": "...", "takeaway_vi": "..."},\n'
        '    {"title": "...", "category": "CTA an toàn", "insight_vi": "...", "takeaway_vi": "..."}\n'
        "  ]\n"
        "}"
    )


async def analyze_reference_video(
    video_path: Path,
    source_url: str,
    duration_sec: float,
    agy: AgyClient,
    db: Database,
    out_dir: Path,
    demo_mode: bool = False,
) -> TrendFormula:
    """Track A learner: decompose scenes, analyze via agy (or demo preset), and upsert TrendFormula."""
    src = Path(video_path)
    target_dir = Path(out_dir)

    rea_result = await asyncio.to_thread(_try_rea_video_extract, src, target_dir)
    if rea_result is not None:
        scene_times, contact_sheet_path = rea_result
    else:
        scene_times, contact_sheet_path = await asyncio.to_thread(
            extract_scenes_ffmpeg, src, target_dir
        )

    eff_duration = float(duration_sec or 0.0)
    if eff_duration <= 0.0:
        info = await asyncio.to_thread(probe_video, src)
        eff_duration = float(info.get("duration_sec") or 0.0)

    if demo_mode:
        category = _infer_demo_category(source_url)
        title_map = {
            "Gia dụng": "Mở cảnh góc bếp + thao tác gọn 4 nhịp",
            "Thời trang": "Cận chất vải + đổi 3 góc ánh sáng thật",
            "Mỹ phẩm": "Cận chai serum + kết cấu trên mu bàn tay",
        }
        formula = TrendFormula(
            source_url=source_url,
            category=category,
            title=title_map.get(category, title_map["Mỹ phẩm"]),
            hook_pattern="Mở bằng cận sản phẩm trên tay trong 3 giây đầu kèm câu hỏi ngắn",
            pacing_sec_per_cut=round(max(2.0, eff_duration / max(1, len(scene_times))), 2),
            beat_map=_default_beats_from_times(scene_times, eff_duration, category),
            lessons=_default_lessons_for_category(category),
            why_it_works=(
                "Cấu trúc nhịp gọn, giữ tỷ lệ sản phẩm chân thực và kết thúc bằng CTA mềm "
                "nên dễ giữ chân người xem và an toàn chính sách TikTok Shop."
            ),
            source_language="vi",
            duration_sec=round(eff_duration, 2),
        )
        return db.upsert_trend_formula(formula)

    prompt = _build_learner_prompt(eff_duration, scene_times)
    payload = await agy.ask_json(
        prompt,
        media=[
            (src, "Reference source video"),
            (contact_sheet_path, "Extracted scene contact sheet"),
        ],
    )

    category = str(payload.get("category") or "Khác").strip() or "Khác"
    raw_lessons = payload.get("lessons")
    if not raw_lessons:
        raw_lessons = payload.get("lessons_learned")
    raw_beats = payload.get("beat_map")
    if not raw_beats:
        raw_beats = payload.get("narrative_beats")

    pacing_raw = payload.get("pacing_sec_per_cut")
    try:
        pacing = float(pacing_raw) if pacing_raw is not None else eff_duration / max(1, len(scene_times))
    except (TypeError, ValueError):
        pacing = eff_duration / max(1, len(scene_times))

    formula = TrendFormula(
        source_url=source_url,
        category=category,
        title=str(payload.get("title") or "Công thức video tham khảo").strip(),
        hook_pattern=str(payload.get("hook_pattern") or "").strip(),
        pacing_sec_per_cut=round(max(1.0, pacing), 2),
        beat_map=_normalize_beats(raw_beats, scene_times, eff_duration, category),
        lessons=_normalize_lessons(raw_lessons, category),
        why_it_works=str(payload.get("why_it_works") or "").strip(),
        source_language=str(payload.get("source_language") or "unknown").strip().lower(),
        duration_sec=round(eff_duration, 2),
    )
    return db.upsert_trend_formula(formula)
