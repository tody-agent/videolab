from __future__ import annotations

import json
import math
import re
import shutil
import subprocess
import tempfile
import textwrap
import zipfile
from pathlib import Path
from typing import Any

from backend.pipeline.ingestor import probe_video
from backend.pipeline.voice_tts import probe_audio_duration

TARGET_WIDTH = 1080
TARGET_HEIGHT = 1920
TARGET_FPS = 30
TARGET_SAMPLE_RATE = 44100
TARGET_CHANNELS = 2
AUDIO_TAIL_PAD_SEC = 0.25

# TikTok 9:16 safe zones (PlayRes 1080x1920):
# bottom >= 22% (422px) for captions/basket, right >= 15% (162px) for action column.
SAFE_MARGIN_L = 70
SAFE_MARGIN_R = 170
SAFE_MARGIN_V = 440
ASS_FONT_NAME = "DejaVu Sans"
ASS_FONT_SIZE = 52
ASS_WRAP_CHARS = 28


class AssemblerError(RuntimeError):
    """Error raised when building subtitles, assembling video, cropping, or zipping clips."""


def _format_srt_timestamp(seconds: float) -> str:
    total_ms = max(0, int(round(float(seconds) * 1000)))
    hours, rem = divmod(total_ms, 3_600_000)
    minutes, rem = divmod(rem, 60_000)
    secs, ms = divmod(rem, 1000)
    return f"{hours:02d}:{minutes:02d}:{secs:02d},{ms:03d}"


def _format_ass_timestamp(seconds: float) -> str:
    total_cs = max(0, int(round(float(seconds) * 100)))
    hours, rem = divmod(total_cs, 360_000)
    minutes, rem = divmod(rem, 6_000)
    secs, cs = divmod(rem, 100)
    return f"{hours:d}:{minutes:02d}:{secs:02d}.{cs:02d}"


def _wrap_caption_lines(text: str, width: int = ASS_WRAP_CHARS) -> list[str]:
    lines: list[str] = []
    for raw_line in re.split(r"\r\n|\r|\n", text.strip()):
        cleaned = re.sub(r"\s+", " ", raw_line).strip()
        if not cleaned:
            continue
        wrapped = textwrap.wrap(cleaned, width=width, break_long_words=False, break_on_hyphens=False)
        lines.extend(wrapped or [cleaned])
    return lines


def _escape_ass_text(text: str) -> str:
    lines = _wrap_caption_lines(text)
    escaped_lines: list[str] = []
    for line in lines:
        safe = (
            line.replace("\\", "⧵")
            .replace("{", "｛")
            .replace("}", "｝")
        )
        escaped_lines.append(safe)
    return r"\N".join(escaped_lines)


def format_srt(segments: list[tuple[float, float, str]]) -> str:
    """Format subtitle segments as UTF-8 SRT content."""
    blocks: list[str] = []
    cue_idx = 1
    for start_sec, end_sec, text in segments:
        cleaned = (text or "").strip()
        if not cleaned:
            continue
        start = max(0.0, float(start_sec))
        end = max(start + 0.05, float(end_sec))
        blocks.append(
            f"{cue_idx}\n"
            f"{_format_srt_timestamp(start)} --> {_format_srt_timestamp(end)}\n"
            f"{cleaned}"
        )
        cue_idx += 1
    return "\n\n".join(blocks) + ("\n" if blocks else "")


def format_ass(segments: list[tuple[float, float, str]]) -> str:
    """Format subtitle segments as TikTok 9:16 safe-zone ASS content."""
    header = (
        "[Script Info]\n"
        "ScriptType: v4.00+\n"
        f"PlayResX: {TARGET_WIDTH}\n"
        f"PlayResY: {TARGET_HEIGHT}\n"
        "WrapStyle: 0\n"
        "ScaledBorderAndShadow: yes\n"
        "\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, "
        "OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, "
        "ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, "
        "Alignment, MarginL, MarginR, MarginV, Encoding\n"
        f"Style: Default,{ASS_FONT_NAME},{ASS_FONT_SIZE},"
        "&H00FFFFFF,&H0000FFFF,&H80000000,&H80000000,"
        "-1,0,0,0,100,100,0,0,3,16,0,2,"
        f"{SAFE_MARGIN_L},{SAFE_MARGIN_R},{SAFE_MARGIN_V},1\n"
        "\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    )
    event_lines: list[str] = []
    for start_sec, end_sec, text in segments:
        cleaned = (text or "").strip()
        if not cleaned:
            continue
        start = max(0.0, float(start_sec))
        end = max(start + 0.05, float(end_sec))
        event_lines.append(
            f"Dialogue: 0,{_format_ass_timestamp(start)},{_format_ass_timestamp(end)},"
            f"Default,,0,0,0,,{_escape_ass_text(cleaned)}"
        )
    return header + "\n".join(event_lines) + ("\n" if event_lines else "")


def escape_subtitles_filter_path(path: Path) -> str:
    """Escape a filesystem path safely for FFmpeg's subtitles filtergraph option."""
    raw = str(Path(path).resolve())
    # Pass 1: escape for the filter's internal option parser (av_get_token on ':').
    opt_escaped = (
        raw.replace("\\", "\\\\")
        .replace(":", "\\:")
        .replace("'", "\\'")
    )
    # Pass 2: escape for the outer filtergraph syntax parser.
    graph_escaped = (
        opt_escaped.replace("\\", "\\\\")
        .replace(":", "\\:")
        .replace("'", "\\'")
        .replace("[", "\\[")
        .replace("]", "\\]")
        .replace(",", "\\,")
        .replace(";", "\\;")
        .replace(" ", "\\ ")
    )
    return graph_escaped


def _require_tool(name: str) -> str:
    tool = shutil.which(name)
    if not tool:
        raise AssemblerError(f"{name} is not installed or not on PATH")
    return tool


def _run_ffmpeg(cmd: list[str], *, timeout: int, label: str) -> None:
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise AssemblerError(f"{label} failed: {exc}") from exc
    if proc.returncode != 0:
        raise AssemblerError(
            f"{label} failed (exit {proc.returncode}): {(proc.stderr or '').strip()[:500]}"
        )


def _probe_audio_stream_info(media_path: Path) -> tuple[str, int, int]:
    ffprobe = _require_tool("ffprobe")
    try:
        proc = subprocess.run(
            [
                ffprobe,
                "-v",
                "error",
                "-print_format",
                "json",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=codec_name,sample_rate,channels",
                str(media_path),
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise AssemblerError(f"ffprobe audio check failed for {media_path}: {exc}") from exc

    if proc.returncode != 0:
        return ("", 0, 0)
    try:
        data = json.loads(proc.stdout or "{}")
    except json.JSONDecodeError:
        return ("", 0, 0)
    streams = data.get("streams") or []
    if not streams:
        return ("", 0, 0)
    s0 = streams[0]
    return (
        str(s0.get("codec_name") or ""),
        int(s0.get("sample_rate") or 0),
        int(s0.get("channels") or 0),
    )


def _normalize_segment(
    ffmpeg: str,
    clip_path: Path,
    tts_path: Path,
    out_seg: Path,
    clip_dur: float,
    tts_dur: float,
) -> float:
    min_needed = tts_dur + AUDIO_TAIL_PAD_SEC
    target_dur = max(clip_dur, min_needed)
    pad_dur = max(0.0, target_dur - clip_dur)

    vf_parts = [
        f"scale={TARGET_WIDTH}:{TARGET_HEIGHT}:force_original_aspect_ratio=increase",
        f"crop={TARGET_WIDTH}:{TARGET_HEIGHT}",
        "setsar=1",
        f"fps={TARGET_FPS}",
        "format=yuv420p",
    ]
    if pad_dur > 0.005:
        vf_parts.append(f"tpad=stop_mode=clone:stop_duration={pad_dur + 0.1:.3f}")
    vf_parts.append(f"trim=duration={target_dur:.3f}")
    vf_parts.append("setpts=PTS-STARTPTS")

    af = (
        f"[1:a]aresample={TARGET_SAMPLE_RATE},"
        f"aformat=sample_fmts=fltp:channel_layouts=stereo,"
        f"apad=whole_dur={target_dur + 0.1:.3f},"
        f"atrim=duration={target_dur:.3f},"
        "asetpts=PTS-STARTPTS[aout]"
    )
    filter_complex = f"[0:v]{','.join(vf_parts)}[vout];{af}"

    cmd = [
        ffmpeg,
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-i",
        str(clip_path),
        "-i",
        str(tts_path),
        "-filter_complex",
        filter_complex,
        "-map",
        "[vout]",
        "-map",
        "[aout]",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "20",
        "-pix_fmt",
        "yuv420p",
        "-r",
        str(TARGET_FPS),
        "-c:a",
        "aac",
        "-ar",
        str(TARGET_SAMPLE_RATE),
        "-ac",
        str(TARGET_CHANNELS),
        "-b:a",
        "128k",
        str(out_seg),
    ]
    _run_ffmpeg(cmd, timeout=120, label=f"ffmpeg normalize segment {clip_path.name}")
    return round(target_dur, 3)


def assemble_final_video(
    clips: list[Path],
    tts_files: list[Path],
    scripts: list[str],
    out_mp4: Path,
    out_srt: Path,
    out_ass: Path,
    bgm_path: Path | None = None,
    bgm_volume: float = 0.14,
) -> dict[str, Any]:
    """Normalize clips to 1080x1920 30fps, align TTS audio, write SRT/ASS, and render final MP4."""
    if not clips:
        raise AssemblerError("At least one clip is required to assemble the final video")
    if not (len(clips) == len(tts_files) == len(scripts)):
        raise AssemblerError("clips, tts_files, and scripts must have identical lengths")

    clip_paths = [Path(p) for p in clips]
    tts_paths = [Path(p) for p in tts_files]
    for p in clip_paths:
        if not p.is_file():
            raise AssemblerError(f"Clip file not found: {p}")
    for p in tts_paths:
        if not p.is_file():
            raise AssemblerError(f"TTS audio file not found: {p}")

    resolved_bgm: Path | None = None
    if bgm_path is not None:
        resolved_bgm = Path(bgm_path)
        if not resolved_bgm.is_file():
            raise AssemblerError(f"BGM file not found: {resolved_bgm}")

    ffmpeg = _require_tool("ffmpeg")
    final_mp4 = Path(out_mp4)
    final_srt = Path(out_srt)
    final_ass = Path(out_ass)
    final_mp4.parent.mkdir(parents=True, exist_ok=True)
    final_srt.parent.mkdir(parents=True, exist_ok=True)
    final_ass.parent.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="videolab_asm_") as tmp:
        tmp_dir = Path(tmp)
        normalized_paths: list[Path] = []
        segment_timings: list[tuple[float, float, str]] = []
        clip_durations: list[float] = []
        cursor = 0.0

        for idx, (clip_path, tts_path, script_text) in enumerate(
            zip(clip_paths, tts_paths, scripts, strict=True)
        ):
            clip_info = probe_video(clip_path)
            clip_dur = float(clip_info["duration_sec"])
            tts_dur = probe_audio_duration(tts_path)

            seg_out = tmp_dir / f"seg_{idx:02d}.mp4"
            actual_seg_dur = _normalize_segment(
                ffmpeg, clip_path, tts_path, seg_out, clip_dur, tts_dur
            )
            start = round(cursor, 3)
            end = round(cursor + actual_seg_dur, 3)
            cursor = end
            clip_durations.append(actual_seg_dur)
            segment_timings.append((start, end, script_text))
            normalized_paths.append(seg_out)

        srt_text = format_srt(segment_timings)
        ass_text = format_ass(segment_timings)
        final_srt.write_text(srt_text, encoding="utf-8")
        final_ass.write_text(ass_text, encoding="utf-8")

        cmd = [ffmpeg, "-y", "-hide_banner", "-loglevel", "error"]
        for seg_path in normalized_paths:
            cmd.extend(["-i", str(seg_path)])
        if resolved_bgm is not None:
            cmd.extend(["-stream_loop", "-1", "-i", str(resolved_bgm)])

        n = len(normalized_paths)
        concat_inputs = "".join(f"[{i}:v][{i}:a]" for i in range(n))
        escaped_ass = escape_subtitles_filter_path(final_ass)
        fc_parts = [
            f"{concat_inputs}concat=n={n}:v=1:a=1[vcat][acat]",
            f"[vcat]subtitles=filename={escaped_ass},format=yuv420p[vout]",
        ]

        if resolved_bgm is not None:
            try:
                raw_vol = float(bgm_volume)
            except (TypeError, ValueError):
                raw_vol = 0.14
            if not math.isfinite(raw_vol):
                raw_vol = 0.14
            vol = max(0.0, min(1.0, raw_vol))
            fc_parts.append(
                f"[{n}:a]aresample={TARGET_SAMPLE_RATE},"
                f"aformat=sample_fmts=fltp:channel_layouts=stereo,"
                f"volume={vol:.3f},"
                f"atrim=duration={cursor:.3f},"
                "asetpts=PTS-STARTPTS[bgm_a]"
            )
            fc_parts.append(
                "[acat][bgm_a]amix=inputs=2:duration=first:dropout_transition=0:normalize=0[aout]"
            )
            audio_map = "[aout]"
        else:
            audio_map = "[acat]"

        cmd.extend(
            [
                "-filter_complex",
                ";".join(fc_parts),
                "-map",
                "[vout]",
                "-map",
                audio_map,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "21",
                "-pix_fmt",
                "yuv420p",
                "-r",
                str(TARGET_FPS),
                "-c:a",
                "aac",
                "-ar",
                str(TARGET_SAMPLE_RATE),
                "-ac",
                str(TARGET_CHANNELS),
                "-b:a",
                "128k",
                "-movflags",
                "+faststart",
                str(final_mp4),
            ]
        )
        _run_ffmpeg(cmd, timeout=180, label="ffmpeg assemble final video")

    final_info = probe_video(final_mp4)
    audio_codec, sample_rate, channels = _probe_audio_stream_info(final_mp4)
    return {
        "output_mp4": str(final_mp4),
        "output_srt": str(final_srt),
        "output_ass": str(final_ass),
        "width": final_info["width"],
        "height": final_info["height"],
        "fps": final_info["fps"],
        "video_codec": final_info["video_codec"],
        "audio_codec": audio_codec,
        "audio_sample_rate": sample_rate,
        "audio_channels": channels,
        "duration_sec": final_info["duration_sec"],
        "clip_durations": clip_durations,
        "segment_timings": segment_timings,
        "bgm_applied": resolved_bgm is not None,
    }


def crop_edge_watermark(clip_in: Path, clip_out: Path) -> Path:
    """Crop a 4% margin from all edges and scale back to 1080x1920 H.264 yuv420p."""
    src = Path(clip_in)
    dst = Path(clip_out)
    if not src.is_file():
        raise AssemblerError(f"Input clip not found: {src}")
    dst.parent.mkdir(parents=True, exist_ok=True)

    ffmpeg = _require_tool("ffmpeg")
    info = probe_video(src)
    has_audio = bool(info.get("has_audio"))

    def _encode_to(target: Path) -> None:
        vf = (
            "crop=iw*0.92:ih*0.92:iw*0.04:ih*0.04,"
            f"scale={TARGET_WIDTH}:{TARGET_HEIGHT}:flags=lanczos,"
            "setsar=1,format=yuv420p"
        )
        cmd = [
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(src),
            "-vf",
            vf,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
        ]
        if has_audio:
            cmd.extend(
                [
                    "-c:a",
                    "aac",
                    "-ar",
                    str(TARGET_SAMPLE_RATE),
                    "-ac",
                    str(TARGET_CHANNELS),
                    "-b:a",
                    "128k",
                ]
            )
        else:
            cmd.append("-an")
        cmd.extend(["-movflags", "+faststart", str(target)])
        _run_ffmpeg(cmd, timeout=120, label=f"ffmpeg crop edge watermark {src.name}")

    if src.resolve() == dst.resolve():
        with tempfile.TemporaryDirectory(prefix="videolab_crop_") as tmp:
            tmp_out = Path(tmp) / dst.name
            _encode_to(tmp_out)
            shutil.move(str(tmp_out), str(dst))
    else:
        _encode_to(dst)
    return dst


def build_clips_zip(clips: list[Path], srt_path: Path, zip_out: Path) -> Path:
    """Package individual shot clips and subtitles.srt into a ZIP archive."""
    if not clips:
        raise AssemblerError("At least one clip is required to build the clips ZIP")

    srt_file = Path(srt_path)
    if not srt_file.is_file():
        raise AssemblerError(f"SRT file not found: {srt_file}")

    clip_paths = [Path(c) for c in clips]
    for clip_file in clip_paths:
        if not clip_file.is_file():
            raise AssemblerError(f"Clip file not found: {clip_file}")

    out_zip = Path(zip_out)
    out_zip.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for idx, clip_file in enumerate(clip_paths, start=1):
            suffix = clip_file.suffix.lower() or ".mp4"
            zf.write(clip_file, arcname=f"shot_{idx:02d}{suffix}")
        zf.write(srt_file, arcname="subtitles.srt")
    return out_zip
