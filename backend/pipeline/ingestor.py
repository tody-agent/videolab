from __future__ import annotations

import asyncio
import json
import math
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

from PIL import Image, ImageDraw, ImageFont

ALLOWED_TIKTOK_HOSTS = frozenset(
    {
        "tiktok.com",
        "www.tiktok.com",
        "m.tiktok.com",
        "vt.tiktok.com",
        "vm.tiktok.com",
    }
)


class IngestError(RuntimeError):
    """Error raised when validating, downloading, generating, or probing source media."""


def validate_tiktok_url(url: str) -> bool:
    """Return True iff url is a clean http/https TikTok URL on an allowlisted host."""
    if not isinstance(url, str) or not url.strip():
        return False
    if any(ord(ch) < 32 or ord(ch) == 127 for ch in url):
        return False

    cleaned = url.strip()
    try:
        parsed = urlsplit(cleaned)
    except ValueError:
        return False

    if parsed.scheme.lower() not in {"http", "https"}:
        return False
    if parsed.username or parsed.password or "@" in parsed.netloc:
        return False

    host = (parsed.hostname or "").lower().rstrip(".")
    return host in ALLOWED_TIKTOK_HOSTS


def _parse_fps(rate_str: str | None) -> float:
    if not rate_str:
        return 0.0
    if "/" in rate_str:
        num_str, den_str = rate_str.split("/", 1)
        try:
            num = float(num_str)
            den = float(den_str)
            return num / den if den else 0.0
        except ValueError:
            return 0.0
    try:
        return float(rate_str)
    except ValueError:
        return 0.0


def probe_video(path: Path) -> dict[str, Any]:
    """Inspect a local video file using ffprobe and return basic media metadata."""
    video_path = Path(path)
    if not video_path.is_file():
        raise IngestError(f"Video file not found: {video_path}")

    ffprobe = shutil.which("ffprobe")
    if not ffprobe:
        raise IngestError("ffprobe is not installed or not on PATH")

    try:
        proc = subprocess.run(
            [
                ffprobe,
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
                str(video_path),
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
    except subprocess.TimeoutExpired as exc:
        raise IngestError(f"ffprobe timed out after 30s for {video_path}") from exc
    if proc.returncode != 0:
        raise IngestError(
            f"ffprobe failed for {video_path}: {(proc.stderr or '').strip()[:300]}"
        )

    try:
        data = json.loads(proc.stdout or "{}")
    except json.JSONDecodeError as exc:
        raise IngestError(f"Could not parse ffprobe output for {video_path}") from exc

    streams = data.get("streams") or []
    fmt = data.get("format") or {}
    video_stream = next((s for s in streams if s.get("codec_type") == "video"), None)
    audio_stream = next((s for s in streams if s.get("codec_type") == "audio"), None)

    if video_stream is None:
        raise IngestError(f"No video stream found in {video_path}")

    duration_sec = 0.0
    for candidate in (fmt.get("duration"), video_stream.get("duration")):
        if candidate is None or candidate == "":
            continue
        try:
            parsed_dur = float(candidate)
        except (TypeError, ValueError):
            continue
        if math.isfinite(parsed_dur) and parsed_dur >= 0.0:
            duration_sec = parsed_dur
            break

    fps = _parse_fps(video_stream.get("avg_frame_rate") or video_stream.get("r_frame_rate"))

    return {
        "path": str(video_path),
        "width": int(video_stream.get("width") or 0),
        "height": int(video_stream.get("height") or 0),
        "duration_sec": round(duration_sec, 3),
        "fps": round(fps, 3),
        "video_codec": str(video_stream.get("codec_name") or ""),
        "audio_codec": str(audio_stream.get("codec_name") or "") if audio_stream else "",
        "has_audio": audio_stream is not None,
        "size_bytes": video_path.stat().st_size,
    }


def _load_demo_font(size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    for candidate in (
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    ):
        if Path(candidate).is_file():
            try:
                return ImageFont.truetype(candidate, size=size)
            except OSError:
                continue
    return ImageFont.load_default()


def _render_scene_card(
    out_png: Path,
    bg_rgb: tuple[int, int, int],
    accent_rgb: tuple[int, int, int],
    card_rgb: tuple[int, int, int],
    title: str,
    subtitle: str,
    fg_rgb: tuple[int, int, int],
) -> None:
    width, height = 1080, 1920
    img = Image.new("RGB", (width, height), color=bg_rgb)
    draw = ImageDraw.Draw(img)

    # High-contrast geometric editorial shapes so ffmpeg scdet detects clean cuts
    draw.rectangle((0, int(height * 0.68), width, height), fill=accent_rgb)
    draw.ellipse((140, 220, 940, 1020), fill=card_rgb)
    draw.rounded_rectangle((360, 420, 720, 1240), radius=64, fill=(142, 68, 18))
    draw.rounded_rectangle((430, 310, 650, 430), radius=24, fill=(32, 30, 28))
    draw.rounded_rectangle((390, 620, 690, 980), radius=18, fill=(252, 249, 242))

    title_font = _load_demo_font(62)
    sub_font = _load_demo_font(36)
    draw.text((540, 760), title, fill=(34, 30, 26), font=title_font, anchor="mm")
    draw.text((540, 848), subtitle, fill=(104, 92, 78), font=sub_font, anchor="mm")
    draw.text((540, 1460), "VIDEOLAB DEMO SOURCE", fill=fg_rgb, font=sub_font, anchor="mm")

    img.save(out_png, format="PNG")


def generate_demo_source_video(out_path: Path, duration_sec: float = 4.0) -> Path:
    """Generate a realistic 4s 1080x1920 H.264+AAC demo source video with 3 distinct scenes."""
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise IngestError("ffmpeg is not installed or not on PATH")

    target = Path(out_path)
    target.parent.mkdir(parents=True, exist_ok=True)

    total_dur = max(3.0, float(duration_sec))
    seg1 = round(total_dur * 0.35, 3)
    seg2 = round(total_dur * 0.325, 3)
    seg3 = round(total_dur - seg1 - seg2, 3)

    with tempfile.TemporaryDirectory(prefix="videolab_demo_src_") as tmp:
        tmp_dir = Path(tmp)
        s1 = tmp_dir / "scene_1.png"
        s2 = tmp_dir / "scene_2.png"
        s3 = tmp_dir / "scene_3.png"

        _render_scene_card(
            s1,
            bg_rgb=(245, 224, 200),
            accent_rgb=(196, 128, 76),
            card_rgb=(255, 246, 234),
            title="HOOK",
            subtitle="Scene 1",
            fg_rgb=(255, 250, 242),
        )
        _render_scene_card(
            s2,
            bg_rgb=(26, 72, 68),
            accent_rgb=(16, 48, 46),
            card_rgb=(64, 134, 122),
            title="DEMO",
            subtitle="Scene 2",
            fg_rgb=(228, 246, 242),
        )
        _render_scene_card(
            s3,
            bg_rgb=(232, 240, 252),
            accent_rgb=(42, 74, 136),
            card_rgb=(255, 255, 255),
            title="CTA",
            subtitle="Scene 3",
            fg_rgb=(240, 246, 255),
        )

        cmd = [
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-loop",
            "1",
            "-t",
            f"{seg1:.3f}",
            "-i",
            str(s1),
            "-loop",
            "1",
            "-t",
            f"{seg2:.3f}",
            "-i",
            str(s2),
            "-loop",
            "1",
            "-t",
            f"{seg3:.3f}",
            "-i",
            str(s3),
            "-f",
            "lavfi",
            "-i",
            "anullsrc=channel_layout=stereo:sample_rate=44100",
            "-filter_complex",
            "[0:v]fps=30,format=yuv420p[v0];"
            "[1:v]fps=30,format=yuv420p[v1];"
            "[2:v]fps=30,format=yuv420p[v2];"
            "[v0][v1][v2]concat=n=3:v=1:a=0[vout]",
            "-map",
            "[vout]",
            "-map",
            "3:a",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-t",
            f"{total_dur:.3f}",
            "-shortest",
            "-movflags",
            "+faststart",
            str(target),
        ]
        try:
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
        except subprocess.TimeoutExpired as exc:
            raise IngestError("ffmpeg demo source generation timed out after 120s") from exc
        if proc.returncode != 0:
            raise IngestError(
                f"ffmpeg demo source generation failed: {(proc.stderr or '').strip()[:400]}"
            )
    return target


def _ytdlp_base_cmd() -> list[str]:
    ytdlp = shutil.which("yt-dlp")
    if ytdlp:
        return [ytdlp]
    return [sys.executable, "-m", "yt_dlp"]


def _download_with_ytdlp(
    url: str,
    out_dir: Path,
    *,
    use_chrome_cookies: bool = False,
) -> Path:
    cmd = [
        *_ytdlp_base_cmd(),
        "--no-playlist",
        "--no-warnings",
        "--merge-output-format",
        "mp4",
        "-f",
        "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/b",
        "-o",
        str(out_dir / "source.%(ext)s"),
    ]
    if use_chrome_cookies:
        cmd.extend(["--cookies-from-browser", "chrome"])
    cmd.extend(["--", url])

    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=180)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise IngestError(f"yt-dlp failed to execute: {exc}") from exc

    if proc.returncode != 0:
        raise IngestError(
            f"yt-dlp download failed (exit {proc.returncode}): "
            f"{(proc.stderr or proc.stdout or '').strip()[:400]}"
        )

    expected = out_dir / "source.mp4"
    if expected.is_file():
        return expected

    video_exts = {".mp4", ".mov", ".m4v", ".webm", ".mkv"}
    candidates = sorted(
        p
        for p in out_dir.glob("source.*")
        if p.is_file() and p.suffix.lower() in video_exts
    )
    if not candidates:
        raise IngestError("yt-dlp exited successfully but no source video file was saved")

    found = candidates[0]
    ffmpeg = shutil.which("ffmpeg")
    if found.suffix.lower() != ".mp4" and ffmpeg:
        try:
            remux = subprocess.run(
                [
                    ffmpeg,
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-i",
                    str(found),
                    "-c",
                    "copy",
                    str(expected),
                ],
                capture_output=True,
                text=True,
                timeout=120,
            )
        except subprocess.TimeoutExpired as exc:
            raise IngestError(f"ffmpeg remux timed out after 120s for {found}") from exc
        if remux.returncode == 0 and expected.is_file():
            found.unlink(missing_ok=True)
            return expected

    shutil.move(str(found), str(expected))
    return expected


def _build_ingest_result(
    dest: Path, origin: str, source_url: str, info: dict[str, Any]
) -> dict[str, Any]:
    return {
        "source_video_path": str(dest),
        "origin": origin,
        "source_url": source_url,
        "width": info["width"],
        "height": info["height"],
        "duration_sec": info["duration_sec"],
        "fps": info["fps"],
        "video_codec": info["video_codec"],
        "audio_codec": info["audio_codec"],
        "has_audio": info["has_audio"],
        "size_bytes": info["size_bytes"],
        "probe": info,
    }


async def ingest_source(
    out_dir: Path,
    source_url: str | None = None,
    uploaded_file: Path | None = None,
    use_chrome_cookies: bool = False,
    demo_mode: bool = False,
) -> dict[str, Any]:
    """Ingest a source video via local upload, demo generator, or TikTok yt-dlp URL."""
    target_dir = Path(out_dir)
    target_dir.mkdir(parents=True, exist_ok=True)
    dest = target_dir / "source.mp4"
    cleaned_url = (source_url or "").strip()

    if cleaned_url and not validate_tiktok_url(cleaned_url):
        raise IngestError(f"Invalid or unsupported TikTok URL: {cleaned_url}")

    if uploaded_file is not None:
        src = Path(uploaded_file)
        if not src.is_file():
            raise IngestError(f"Uploaded video file not found: {src}")
        if src.resolve() != dest.resolve():
            await asyncio.to_thread(shutil.copy2, src, dest)
        info = await asyncio.to_thread(probe_video, dest)
        return _build_ingest_result(dest, "upload", cleaned_url, info)

    if demo_mode:
        await asyncio.to_thread(generate_demo_source_video, dest)
        info = await asyncio.to_thread(probe_video, dest)
        return _build_ingest_result(dest, "demo", cleaned_url, info)

    if not cleaned_url:
        raise IngestError("Provide either a valid TikTok source_url or an uploaded_file")

    try:
        downloaded = await asyncio.to_thread(
            _download_with_ytdlp,
            cleaned_url,
            target_dir,
            use_chrome_cookies=False,
        )
    except IngestError:
        if not use_chrome_cookies:
            raise
        downloaded = await asyncio.to_thread(
            _download_with_ytdlp,
            cleaned_url,
            target_dir,
            use_chrome_cookies=True,
        )

    info = await asyncio.to_thread(probe_video, downloaded)
    return _build_ingest_result(downloaded, "tiktok_url", cleaned_url, info)
