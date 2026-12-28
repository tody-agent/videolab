from __future__ import annotations

import asyncio
import json
import logging
import math
import shutil
import struct
import subprocess
import tempfile
import wave
from pathlib import Path

import edge_tts

logger = logging.getLogger(__name__)

DEFAULT_VOICE_ID = "vi-VN-HoaiMyNeural"
VEO_LITE_DURATION_SEC = 8
VEO_LITE_SAFE_SPEECH_SEC = 7.5
OMNI_MIN_DURATION_SEC = 3
OMNI_MAX_DURATION_SEC = 15
TTS_TAIL_PAD_SEC = 0.4


class VoiceTtsError(RuntimeError):
    """Error raised when synthesizing or probing TTS audio."""


def probe_audio_duration(audio_path: Path) -> float:
    """Measure exact audio duration in seconds using ffprobe."""
    target = Path(audio_path)
    if not target.is_file():
        raise VoiceTtsError(f"Audio file not found: {target}")

    ffprobe = shutil.which("ffprobe")
    if not ffprobe:
        raise VoiceTtsError("ffprobe is not installed or not on PATH")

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
                str(target),
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise VoiceTtsError(f"ffprobe failed for {target}: {exc}") from exc

    if proc.returncode != 0:
        raise VoiceTtsError(
            f"ffprobe failed for {target}: {(proc.stderr or '').strip()[:300]}"
        )

    try:
        data = json.loads(proc.stdout or "{}")
    except json.JSONDecodeError as exc:
        raise VoiceTtsError(f"Could not parse ffprobe JSON for {target}") from exc

    streams = data.get("streams") or []
    fmt = data.get("format") or {}
    audio_stream = next((s for s in streams if s.get("codec_type") == "audio"), None)
    if audio_stream is None:
        raise VoiceTtsError(f"No audio stream found in {target}")

    duration: float | None = None
    for candidate in (fmt.get("duration"), audio_stream.get("duration")):
        if candidate is None or candidate == "":
            continue
        try:
            parsed = float(candidate)
        except (TypeError, ValueError):
            continue
        if math.isfinite(parsed) and parsed > 0:
            duration = parsed
            break

    if duration is None:
        raise VoiceTtsError(f"Invalid or non-positive audio duration for {target}")
    return round(duration, 3)


def compute_target_duration(tts_sec: float, video_model: str = "omni-1.2") -> int:
    """Compute target video generation duration in seconds from measured TTS length."""
    try:
        parsed_sec = float(tts_sec)
    except (TypeError, ValueError) as exc:
        raise VoiceTtsError(f"Invalid TTS duration: {tts_sec!r}") from exc
    if not math.isfinite(parsed_sec):
        raise VoiceTtsError(f"Non-finite TTS duration: {tts_sec!r}")
    spoken_sec = max(0.0, parsed_sec)
    model = (video_model or "omni-1.2").strip().lower()
    if model == "veo-lite":
        if spoken_sec > VEO_LITE_SAFE_SPEECH_SEC:
            logger.warning(
                "TTS duration %.2fs exceeds veo-lite recommended %.1fs limit; capping clip request at %ds",
                spoken_sec,
                VEO_LITE_SAFE_SPEECH_SEC,
                VEO_LITE_DURATION_SEC,
            )
        return VEO_LITE_DURATION_SEC

    padded = round(spoken_sec + TTS_TAIL_PAD_SEC, 6)
    return max(OMNI_MIN_DURATION_SEC, min(OMNI_MAX_DURATION_SEC, math.ceil(padded)))


def _transcode_audio(src: Path, dst: Path) -> None:
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise VoiceTtsError("ffmpeg is not installed or not on PATH")

    suffix = dst.suffix.lower()
    cmd = [
        ffmpeg,
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-i",
        str(src),
    ]
    if suffix in {".wav", ""}:
        cmd.extend(["-ar", "24000", "-ac", "1", "-c:a", "pcm_s16le", "-f", "wav"])
    elif suffix == ".mp3":
        cmd.extend(["-ar", "44100", "-ac", "2", "-c:a", "libmp3lame", "-b:a", "128k"])
    else:
        cmd.extend(["-ar", "44100", "-ac", "2"])
    cmd.append(str(dst))

    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise VoiceTtsError(f"ffmpeg audio transcode failed for {dst}: {exc}") from exc

    if proc.returncode != 0:
        raise VoiceTtsError(
            f"ffmpeg audio transcode failed for {dst}: {(proc.stderr or '').strip()[:300]}"
        )


def _write_cadence_wav(text: str, wav_path: Path, sample_rate: int = 24000) -> float:
    """Generate a deterministic speech-cadence WAV file with syllable-like envelopes."""
    words = [w for w in (text or "").split() if w.strip()]
    word_count = max(1, len(words))
    # Approximate Vietnamese speaking cadence (~2.8 words/s) within practical bounds.
    duration_sec = max(1.2, min(12.0, round(word_count / 2.8, 2)))
    total_samples = int(round(duration_sec * sample_rate))
    syllable_len = max(1, total_samples // word_count)

    frames = bytearray()
    for i in range(total_samples):
        t = i / sample_rate
        word_idx = min(word_count - 1, i // syllable_len)
        local_pos = (i % syllable_len) / syllable_len
        word_token = words[word_idx] if words else ""
        is_pause_tail = word_token.endswith((",", ".", "!", "?", ";", ":"))

        # Gentle raised-sine envelope with brief breath gaps between words.
        active_span = 0.72 if is_pause_tail else 0.86
        if local_pos >= active_span:
            env = 0.0
        else:
            env = math.sin(math.pi * (local_pos / active_span)) ** 0.8

        # Slight pitch contour variation per word for natural cadence.
        base_freq = 195.0 + (word_idx % 5) * 14.0
        sample_val = (
            0.62 * math.sin(2.0 * math.pi * base_freq * t)
            + 0.25 * math.sin(2.0 * math.pi * (base_freq * 2.0) * t)
            + 0.13 * math.sin(2.0 * math.pi * (base_freq * 3.0) * t)
        )
        pcm = int(max(-32767, min(32767, sample_val * env * 6500.0)))
        frames.extend(struct.pack("<h", pcm))

    with wave.open(str(wav_path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sample_rate)
        wf.writeframes(bytes(frames))
    return duration_sec


def _synthesize_fallback_audio(text: str, out_path: Path, sample_rate: int = 24000) -> Path:
    target = Path(out_path)
    target.parent.mkdir(parents=True, exist_ok=True)
    if target.suffix.lower() in {".wav", ""}:
        _write_cadence_wav(text, target, sample_rate=sample_rate)
        return target

    with tempfile.TemporaryDirectory(prefix="videolab_tts_fb_") as tmp:
        tmp_wav = Path(tmp) / "fallback.wav"
        _write_cadence_wav(text, tmp_wav, sample_rate=sample_rate)
        _transcode_audio(tmp_wav, target)
    return target


async def _synthesize_edge_tts(text: str, out_path: Path, voice_id: str) -> None:
    target = Path(out_path)
    if target.suffix.lower() == ".mp3":
        communicate = edge_tts.Communicate(text, voice_id)
        await asyncio.wait_for(communicate.save(str(target)), timeout=45)
        if not target.is_file() or target.stat().st_size == 0:
            raise VoiceTtsError("edge-tts produced an empty audio file")
        return

    with tempfile.TemporaryDirectory(prefix="videolab_edge_tts_") as tmp:
        tmp_mp3 = Path(tmp) / "voice.mp3"
        communicate = edge_tts.Communicate(text, voice_id)
        await asyncio.wait_for(communicate.save(str(tmp_mp3)), timeout=45)
        if not tmp_mp3.is_file() or tmp_mp3.stat().st_size == 0:
            raise VoiceTtsError("edge-tts produced an empty audio file")
        await asyncio.to_thread(_transcode_audio, tmp_mp3, target)


async def synthesize_shot_tts(
    text: str,
    out_path: Path,
    voice_id: str = DEFAULT_VOICE_ID,
    demo_mode: bool = False,
) -> float:
    """Synthesize Vietnamese voiceover for a shot and return measured ffprobe duration (sec)."""
    target = Path(out_path)
    target.parent.mkdir(parents=True, exist_ok=True)
    cleaned_text = (text or "").strip() or "Xem chi tiết thông tin sản phẩm trên nhãn."
    selected_voice = (voice_id or DEFAULT_VOICE_ID).strip() or DEFAULT_VOICE_ID

    if demo_mode:
        await asyncio.to_thread(_synthesize_fallback_audio, cleaned_text, target)
    else:
        try:
            await _synthesize_edge_tts(cleaned_text, target, selected_voice)
        except Exception as exc:
            logger.warning(
                "edge-tts failed (%s); falling back to deterministic cadence audio at %s",
                exc,
                target,
            )
            await asyncio.to_thread(_synthesize_fallback_audio, cleaned_text, target)

    return await asyncio.to_thread(probe_audio_duration, target)
