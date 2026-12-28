from __future__ import annotations

import inspect
import json
import re
import shutil
import subprocess
import wave
import zipfile
from pathlib import Path

import pytest

from backend.models import ProductLockSpec, ShotSpec
from backend.pipeline.agy_client import AgyClient
from backend.pipeline.assembler import (
    assemble_final_video,
    build_clips_zip,
    crop_edge_watermark,
    format_ass,
    format_srt,
)
from backend.pipeline.ingestor import probe_video
from backend.pipeline.qa_auditor import (
    _evaluate_stage2,
    audit_frame_stage1,
    audit_video_stage2,
)
from backend.pipeline.voice_tts import (
    compute_target_duration,
    probe_audio_duration,
    synthesize_shot_tts,
)


def _ffprobe_json(path: Path) -> dict:
    ffprobe = shutil.which("ffprobe")
    assert ffprobe, "ffprobe must be installed"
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
        timeout=30,
        check=True,
    )
    return json.loads(proc.stdout)


def _make_color_clip(out_path: Path, color: str, duration_sec: float = 3.0) -> Path:
    ffmpeg = shutil.which("ffmpeg")
    assert ffmpeg, "ffmpeg must be installed"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            f"color=c={color}:s=1080x1920:r=30:d={duration_sec:.3f}",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=channel_layout=stereo:sample_rate=44100",
            "-t",
            f"{duration_sec:.3f}",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-ar",
            "44100",
            "-ac",
            "2",
            "-shortest",
            str(out_path),
        ],
        capture_output=True,
        text=True,
        timeout=60,
        check=True,
    )
    return out_path


def _make_tone_wav(out_path: Path, duration_sec: float = 1.6, freq: float = 330.0) -> Path:
    ffmpeg = shutil.which("ffmpeg")
    assert ffmpeg, "ffmpeg must be installed"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            f"sine=frequency={freq}:sample_rate=24000:duration={duration_sec:.3f}",
            "-c:a",
            "pcm_s16le",
            str(out_path),
        ],
        capture_output=True,
        text=True,
        timeout=30,
        check=True,
    )
    return out_path


async def test_synthesize_shot_tts_demo_mode_and_fallback(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    wav_path = tmp_path / "shot_01.wav"
    dur_wav = await synthesize_shot_tts(
        "Da xỉn màu? Thử ngay chai serum nhẹ tênh!",
        wav_path,
        demo_mode=True,
    )
    assert wav_path.is_file()
    assert dur_wav > 0.5
    assert abs(dur_wav - probe_audio_duration(wav_path)) < 0.05
    with wave.open(str(wav_path), "rb") as wf:
        assert wf.getnframes() > 0

    mp3_path = tmp_path / "shot_02.mp3"
    dur_mp3 = await synthesize_shot_tts(
        "Kết cấu mỏng nhẹ, thấm nhanh trên da.",
        mp3_path,
        demo_mode=True,
    )
    assert mp3_path.is_file()
    assert dur_mp3 > 0.5
    mp3_info = _ffprobe_json(mp3_path)
    audio_stream = next(s for s in mp3_info["streams"] if s["codec_type"] == "audio")
    assert audio_stream["codec_name"] == "mp3"

    # Simulate offline edge-tts failure when demo_mode=False; verify clean fallback.
    class _FailingCommunicate:
        def __init__(self, text: str, voice: str) -> None:
            self.text = text
            self.voice = voice

        async def save(self, path: str) -> None:
            raise RuntimeError("offline network error")

    import backend.pipeline.voice_tts as voice_tts_mod

    monkeypatch.setattr(voice_tts_mod.edge_tts, "Communicate", _FailingCommunicate)
    fallback_path = tmp_path / "offline_fallback.wav"
    dur_fb = await synthesize_shot_tts("Dùng đều đặn mỗi tối nhé.", fallback_path, demo_mode=False)
    assert fallback_path.is_file()
    assert dur_fb > 0.5


def test_compute_target_duration() -> None:
    assert compute_target_duration(0.2, "omni-1.2") == 3
    assert compute_target_duration(2.6, "omni-1.2") == 3
    assert compute_target_duration(2.61, "omni-1.2") == 4
    assert compute_target_duration(5.2, "omni-1.2") == 6
    assert compute_target_duration(14.5, "omni-1.2") == 15
    assert compute_target_duration(22.0, "omni-1.2") == 15

    assert compute_target_duration(1.0, "veo-lite") == 8
    assert compute_target_duration(7.4, "veo-lite") == 8
    assert compute_target_duration(12.0, "veo-lite") == 8


def test_format_srt_and_ass_safe_zone() -> None:
    segments = [
        (0.0, 2.5, "Da xỉn màu? Thử ngay chai serum nhẹ tênh!"),
        (2.5, 5.125, "Dùng thử thấy dịu nhẹ\nnhãn in rõ nét."),
    ]
    srt = format_srt(segments)
    assert "00:00:00,000 --> 00:00:02,500" in srt
    assert "00:00:02,500 --> 00:00:05,125" in srt
    assert "Da xỉn màu? Thử ngay chai serum nhẹ tênh!" in srt

    ass = format_ass(segments)
    assert "PlayResX: 1080" in ass
    assert "PlayResY: 1920" in ass
    style_line = next(line for line in ass.splitlines() if line.startswith("Style: Default,"))
    fields = style_line.split(",")
    # ASS V4+ Style fields: MarginL=[19], MarginR=[20], MarginV=[21]
    margin_r = int(fields[20])
    margin_v = int(fields[21])
    assert margin_v >= 422
    assert margin_r >= 162
    assert "Da xỉn màu?" in ass
    assert "\\N" in ass


def test_assembler_builds_1080x1920_mp4_with_safe_zone_ass(tmp_path: Path) -> None:
    sig = inspect.signature(assemble_final_video)
    assert sig.parameters["bgm_path"].default is None

    clip1 = _make_color_clip(tmp_path / "clip_1.mp4", "#d9a377", duration_sec=2.6)
    clip2 = _make_color_clip(tmp_path / "clip_2.mp4", "#24554d", duration_sec=2.4)
    tts1 = _make_tone_wav(tmp_path / "tts_1.wav", duration_sec=1.4, freq=260.0)
    tts2 = _make_tone_wav(tmp_path / "tts_2.wav", duration_sec=1.2, freq=340.0)

    expected_duration = (
        probe_video(clip1)["duration_sec"] + probe_video(clip2)["duration_sec"]
    )

    out_dir = tmp_path / "out dir:v1"
    out_mp4 = out_dir / "final.mp4"
    out_srt = out_dir / "final.srt"
    out_ass = out_dir / "final:safe zone.ass"
    scripts = [
        "Da xỉn màu? Thử ngay chai serum nhẹ tênh!",
        "Xem thông tin thành phần ngay trên nhãn chai nhé.",
    ]

    result = assemble_final_video(
        clips=[clip1, clip2],
        tts_files=[tts1, tts2],
        scripts=scripts,
        out_mp4=out_mp4,
        out_srt=out_srt,
        out_ass=out_ass,
    )

    assert out_mp4.is_file()
    assert out_srt.is_file()
    assert out_ass.is_file()
    assert result["bgm_applied"] is False

    probe = _ffprobe_json(out_mp4)
    v_stream = next(s for s in probe["streams"] if s["codec_type"] == "video")
    a_stream = next(s for s in probe["streams"] if s["codec_type"] == "audio")
    assert int(v_stream["width"]) == 1080
    assert int(v_stream["height"]) == 1920
    assert v_stream["codec_name"] == "h264"
    assert a_stream["codec_name"] == "aac"
    assert int(a_stream["sample_rate"]) == 44100
    assert int(a_stream["channels"]) == 2

    actual_duration = float(probe["format"]["duration"])
    assert abs(actual_duration - expected_duration) < 0.25

    srt_content = out_srt.read_text(encoding="utf-8")
    assert "Da xỉn màu? Thử ngay chai serum nhẹ tênh!" in srt_content

    ass_content = out_ass.read_text(encoding="utf-8")
    style_line = next(line for line in ass_content.splitlines() if line.startswith("Style: Default,"))
    fields = style_line.split(",")
    assert int(fields[20]) >= 162
    assert int(fields[21]) >= 422
    assert re.search(r"PlayResX:\s*1080", ass_content)
    assert re.search(r"PlayResY:\s*1920", ass_content)

    zip_path = tmp_path / "bundle.zip"
    build_clips_zip([clip1, clip2], out_srt, zip_path)
    assert zip_path.is_file()
    with zipfile.ZipFile(zip_path, "r") as zf:
        names = set(zf.namelist())
        assert "shot_01.mp4" in names
        assert "shot_02.mp4" in names
        assert "subtitles.srt" in names


def test_assembler_pads_short_clip_with_tpad(tmp_path: Path) -> None:
    short_clip = _make_color_clip(tmp_path / "short.mp4", "#334466", duration_sec=1.0)
    long_tts = _make_tone_wav(tmp_path / "long_tts.wav", duration_sec=2.3, freq=280.0)
    out_mp4 = tmp_path / "padded.mp4"
    out_srt = tmp_path / "padded.srt"
    out_ass = tmp_path / "padded.ass"

    assemble_final_video(
        clips=[short_clip],
        tts_files=[long_tts],
        scripts=["Clip ngắn vẫn được kéo dài mượt để không cắt giọng."],
        out_mp4=out_mp4,
        out_srt=out_srt,
        out_ass=out_ass,
    )
    info = probe_video(out_mp4)
    assert info["width"] == 1080
    assert info["height"] == 1920
    assert info["duration_sec"] >= 2.45


def test_crop_edge_watermark_preserves_1080x1920(tmp_path: Path) -> None:
    src = _make_color_clip(tmp_path / "wm.mp4", "#775533", duration_sec=1.5)
    dst = tmp_path / "wm_cropped.mp4"

    returned = crop_edge_watermark(src, dst)
    assert returned == dst
    assert dst.is_file()

    info = probe_video(dst)
    assert info["width"] == 1080
    assert info["height"] == 1920
    assert info["video_codec"] == "h264"
    assert info["has_audio"] is True
    assert abs(info["duration_sec"] - 1.5) < 0.2


async def test_qa_stage1_thresholds_and_patch_instruction(tmp_path: Path) -> None:
    ref_img = tmp_path / "ref.png"
    frame_img = tmp_path / "shot_00.png"
    ref_img.write_bytes(b"\x89PNG\r\n\x1a\n")
    frame_img.write_bytes(b"\x89PNG\r\n\x1a\n")

    product_lock = ProductLockSpec(
        product_name="Serum Sáng Da",
        reference_images=[str(ref_img)],
        exact_label_text=["SERUM C10", "30ml"],
    )
    shot_visible = ShotSpec(shot_index=0, label_visible=True)
    shot_hidden = ShotSpec(shot_index=1, label_visible=False)

    # Case 1: LLM says passed=True, but label_text_legibility=84 (< 85) with visible label -> MUST FAIL.
    seen_media: list[tuple[Path, str]] = []

    def _legibility_84_responder(prompt: str, media: list[tuple[Path, str]]) -> dict:
        seen_media.extend(media)
        return {
            "passed": True,
            "product_identity": 95,
            "label_visible": True,
            "label_text_legibility": 84,
            "scale_accuracy": 93,
            "anatomy_and_artifacts": True,
            "policy_visual_clean": True,
            "notes_vi": "",
            "patch_instruction": "",
        }

    agy_fail = AgyClient(responder=_legibility_84_responder)
    res_fail = await audit_frame_stage1(frame_img, product_lock, shot_visible, agy_fail)
    assert res_fail.passed is False
    assert res_fail.label_text_legibility == 84
    assert res_fail.patch_instruction.strip() != ""
    assert res_fail.failure_type == "label_text_legibility"
    assert len(seen_media) == 2

    # Case 2: label_visible=False ignores legibility score (even if 40).
    agy_hidden = AgyClient(
        responder=lambda _p, _m: {
            "product_identity": 92,
            "label_visible": False,
            "label_text_legibility": 40,
            "scale_accuracy": 91,
            "anatomy_and_artifacts": True,
            "policy_visual_clean": True,
        }
    )
    res_hidden = await audit_frame_stage1(frame_img, product_lock, shot_hidden, agy_hidden)
    assert res_hidden.passed is True
    assert res_hidden.label_visible is False
    assert res_hidden.patch_instruction == ""

    # Case 3: demo_mode simulated_fail_count > 0 fails; 0 passes.
    dummy_agy = AgyClient(responder=lambda _p, _m: (_ for _ in ()).throw(AssertionError("should not call agy")))
    demo_fail = await audit_frame_stage1(
        frame_img, product_lock, shot_visible, dummy_agy, demo_mode=True, simulated_fail_count=1
    )
    assert demo_fail.passed is False
    assert demo_fail.patch_instruction.strip() != ""

    demo_pass = await audit_frame_stage1(
        frame_img, product_lock, shot_visible, dummy_agy, demo_mode=True, simulated_fail_count=0
    )
    assert demo_pass.passed is True
    assert demo_pass.product_identity >= 90
    assert demo_pass.scale_accuracy >= 90
    assert (demo_pass.label_text_legibility or 0) >= 85


async def test_qa_stage2_routing_and_hard_block(tmp_path: Path) -> None:
    mp4 = tmp_path / "final.mp4"
    mp4.write_bytes(b"fake-mp4-bytes")
    product_lock = ProductLockSpec(product_name="Serum Sáng Da", exact_label_text=["SERUM C10"])

    clean_srt = (
        "1\n00:00:00,000 --> 00:00:02,000\n"
        "Da xỉn màu? Thử ngay chai serum nhẹ tênh!\n"
    )
    banned_srt = (
        "1\n00:00:00,000 --> 00:00:02,000\n"
        "Cam kết khỏi mụn 100% sau 3 ngày, inbox Zalo để chốt đơn!\n"
    )

    # 1. Banned text in SRT deterministically blocks WITHOUT calling agy.
    def _boom(_p: str, _m: list[tuple[Path, str]]) -> dict:
        raise AssertionError("agy must not be required to catch banned SRT text")

    res_banned = await audit_video_stage2(mp4, banned_srt, product_lock, AgyClient(responder=_boom))
    assert res_banned.audio_policy_clean is False
    assert res_banned.hard_blocked is True
    assert res_banned.passed is False
    assert res_banned.retry_route == "audio_policy"

    # Also deterministic even if an LLM payload claims everything is clean.
    res_override = _evaluate_stage2(
        {
            "passed": True,
            "audio_policy_clean": True,
            "watermark_free": True,
            "temporal_product_consistency": True,
            "visual_flow_and_pacing": True,
        },
        banned_srt,
    )
    assert res_override.audio_policy_clean is False
    assert res_override.hard_blocked is True
    assert res_override.retry_route == "audio_policy"

    # 2. Edge watermark -> retry_route="edge_watermark", hard_blocked=True.
    agy_edge = AgyClient(
        responder=lambda _p, _m: {
            "temporal_product_consistency": True,
            "audio_policy_clean": True,
            "watermark_free": False,
            "watermark_location": "edge",
            "visual_flow_and_pacing": True,
            "flagged_shot_indices": [1],
            "issues_vi": ["Có logo mờ ở mép phải dưới."],
        }
    )
    res_edge = await audit_video_stage2(mp4, clean_srt, product_lock, agy_edge)
    assert res_edge.watermark_free is False
    assert res_edge.hard_blocked is True
    assert res_edge.passed is False
    assert res_edge.retry_route == "edge_watermark"

    # 3. Frame watermark -> retry_route="frame_watermark", hard_blocked=True.
    agy_frame = AgyClient(
        responder=lambda _p, _m: {
            "temporal_product_consistency": True,
            "audio_policy_clean": True,
            "watermark_free": False,
            "watermark_location": "center_frame",
            "visual_flow_and_pacing": True,
            "flagged_shot_indices": [0],
            "issues_vi": ["Logo che giữa khung hình."],
        }
    )
    res_frame = await audit_video_stage2(mp4, clean_srt, product_lock, agy_frame)
    assert res_frame.watermark_free is False
    assert res_frame.hard_blocked is True
    assert res_frame.retry_route == "frame_watermark"

    # 4. Temporal morph -> retry_route="motion_morph", hard_blocked=False, has_soft_warnings=True.
    agy_morph = AgyClient(
        responder=lambda _p, _m: {
            "temporal_product_consistency": False,
            "temporal_consistency": 72,
            "audio_policy_clean": True,
            "watermark_free": True,
            "visual_flow_and_pacing": True,
            "flagged_shot_indices": [2],
            "issues_vi": ["Nhãn chai hơi biến dạng nhẹ ở cảnh 3."],
        }
    )
    res_morph = await audit_video_stage2(mp4, clean_srt, product_lock, agy_morph)
    assert res_morph.hard_blocked is False
    assert res_morph.has_soft_warnings is True
    assert res_morph.passed is False
    assert res_morph.retry_route == "motion_morph"
    assert res_morph.flagged_shot_indices == [2]

    # 5. Clean video + clean SRT -> passed=True, retry_route="none".
    agy_clean = AgyClient(
        responder=lambda _p, _m: {
            "temporal_product_consistency": True,
            "audio_policy_clean": True,
            "watermark_free": True,
            "visual_flow_and_pacing": True,
            "issues_vi": [],
        }
    )
    res_clean = await audit_video_stage2(mp4, clean_srt, product_lock, agy_clean)
    assert res_clean.passed is True
    assert res_clean.hard_blocked is False
    assert res_clean.has_soft_warnings is False
    assert res_clean.retry_route == "none"


async def test_qa_stage1_fails_closed_on_non_finite_scores_and_placeholders(tmp_path: Path) -> None:
    frame_img = tmp_path / "shot_00.png"
    frame_img.write_bytes(b"\x89PNG\r\n\x1a\n")
    product_lock = ProductLockSpec(product_name="Serum C10", exact_label_text=["SERUM C10"])
    shot = ShotSpec(shot_index=0, label_visible=True)

    agy_bad = AgyClient(
        responder=lambda _p, _m: {
            "passed": True,
            "product_identity": "NaN",
            "label_text_legibility": "inf",
            "scale_accuracy": "NaN",
            "anatomy_and_artifacts": "unsafe",
            "policy_visual_clean": None,
            "failure_type": "none",
            "patch_instruction": "N/A",
            "notes_vi": "-",
        }
    )
    res = await audit_frame_stage1(frame_img, product_lock, shot, agy_bad)
    assert res.passed is False
    assert res.product_identity == 0.0
    assert res.label_text_legibility == 0.0
    assert res.scale_accuracy == 0.0
    assert res.anatomy_and_artifacts is False
    assert res.policy_visual_clean is False
    assert res.failure_type == "product_identity"
    assert res.failure_type.lower() not in {"", "none", "n/a", "na", "null", "-"}
    assert res.patch_instruction.strip() != ""
    assert res.patch_instruction.lower() not in {"", "none", "n/a", "na", "null", "-"}
    assert res.notes_vi.strip() not in {"", "none", "n/a", "na", "null", "-"}

    agy_nan_bool = AgyClient(
        responder=lambda _p, _m: {
            "product_identity": 95,
            "label_text_legibility": 92,
            "scale_accuracy": 95,
            "anatomy_and_artifacts": float("nan"),
            "policy_visual_clean": "unrecognized_state",
        }
    )
    res_nan = await audit_frame_stage1(frame_img, product_lock, shot, agy_nan_bool)
    assert res_nan.passed is False
    assert res_nan.anatomy_and_artifacts is False
    assert res_nan.policy_visual_clean is False


def test_qa_stage2_fails_closed_on_missing_or_malformed_flags() -> None:
    clean_srt = "1\n00:00:00,000 --> 00:00:02,000\nSerum dịu nhẹ cho da.\n"

    res_empty = _evaluate_stage2({}, clean_srt)
    assert res_empty.passed is False
    assert res_empty.hard_blocked is True
    assert res_empty.audio_policy_clean is False
    assert res_empty.watermark_free is False
    assert res_empty.temporal_product_consistency is False
    assert res_empty.retry_route == "audio_policy"

    res_malformed = _evaluate_stage2(
        {
            "audio_policy_clean": "violation",
            "watermark_free": "NaN",
            "temporal_product_consistency": "maybe",
        },
        clean_srt,
    )
    assert res_malformed.passed is False
    assert res_malformed.hard_blocked is True
    assert res_malformed.audio_policy_clean is False
    assert res_malformed.watermark_free is False
    assert res_malformed.temporal_product_consistency is False
    assert res_malformed.retry_route == "audio_policy"

    res_nan_temporal = _evaluate_stage2(
        {
            "audio_policy_clean": "ok",
            "watermark_free": True,
            "temporal_product_consistency": True,
            "temporal_consistency": "NaN",
        },
        clean_srt,
    )
    assert res_nan_temporal.passed is False
    assert res_nan_temporal.hard_blocked is False
    assert res_nan_temporal.has_soft_warnings is True
    assert res_nan_temporal.temporal_product_consistency is False
    assert res_nan_temporal.retry_route == "motion_morph"

    res_placeholder_note = _evaluate_stage2(
        {
            "audio_policy_clean": True,
            "watermark_free": True,
            "temporal_product_consistency": True,
            "visual_policy_note": "N/A",
        },
        clean_srt,
    )
    assert res_placeholder_note.passed is True
    assert res_placeholder_note.has_soft_warnings is False
    assert res_placeholder_note.retry_route == "none"


async def test_synthesize_shot_tts_extensionless_path_preserves_live_audio(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    import backend.pipeline.voice_tts as voice_tts_mod

    sample_wav = _make_tone_wav(tmp_path / "source.wav", duration_sec=0.8, freq=440.0)
    sample_mp3 = tmp_path / "source.mp3"
    subprocess.run(
        [
            shutil.which("ffmpeg"),
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(sample_wav),
            "-c:a",
            "libmp3lame",
            str(sample_mp3),
        ],
        capture_output=True,
        text=True,
        timeout=30,
        check=True,
    )
    expected_dur = probe_audio_duration(sample_mp3)

    class _MockCommunicate:
        def __init__(self, text: str, voice: str) -> None:
            self.text = text
            self.voice = voice

        async def save(self, path: str) -> None:
            shutil.copy2(sample_mp3, path)

    def _forbid_fallback(*_args: object, **_kwargs: object) -> Path:
        raise AssertionError("fallback WAV synthesizer must not be triggered for extensionless live TTS")

    monkeypatch.setattr(voice_tts_mod.edge_tts, "Communicate", _MockCommunicate)
    monkeypatch.setattr(voice_tts_mod, "_synthesize_fallback_audio", _forbid_fallback)

    out_no_ext = tmp_path / "tts_no_extension"
    measured = await synthesize_shot_tts("Chào bạn, xem nhãn chai nhé.", out_no_ext, demo_mode=False)
    assert out_no_ext.is_file()
    assert abs(measured - expected_dur) < 0.08
    info = _ffprobe_json(out_no_ext)
    assert info["format"]["format_name"] == "wav"


def test_to_int_list_rejects_bool_and_non_integral_floats() -> None:
    from backend.pipeline.qa_auditor import _to_int_list

    assert _to_int_list([True, False, 1.9, "2"]) == [2]
    assert _to_int_list([1.0, "3", -1, float("nan"), float("inf")]) == [1, 3]


def test_assembler_nan_bgm_volume_falls_back_to_default(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    import backend.pipeline.assembler as assembler_mod

    clip = tmp_path / "clip.mp4"
    tts = tmp_path / "tts.wav"
    bgm = tmp_path / "bgm.mp3"
    clip.write_bytes(b"clip")
    tts.write_bytes(b"tts")
    bgm.write_bytes(b"bgm")

    captured_cmds: list[list[str]] = []

    def fake_run_ffmpeg(cmd: list[str], *, timeout: int, label: str) -> None:
        captured_cmds.append(cmd)

    monkeypatch.setattr(assembler_mod, "_run_ffmpeg", fake_run_ffmpeg)
    monkeypatch.setattr(assembler_mod, "probe_audio_duration", lambda _p: 2.0)
    monkeypatch.setattr(
        assembler_mod,
        "probe_video",
        lambda _p: {
            "duration_sec": 3.0,
            "has_audio": True,
            "width": 1080,
            "height": 1920,
            "fps": 30.0,
            "video_codec": "h264",
        },
    )
    monkeypatch.setattr(assembler_mod, "_probe_audio_stream_info", lambda _p: ("aac", 44100, 2))

    assemble_final_video(
        clips=[clip],
        tts_files=[tts],
        scripts=["Xin chào"],
        out_mp4=tmp_path / "final.mp4",
        out_srt=tmp_path / "sub.srt",
        out_ass=tmp_path / "sub.ass",
        bgm_path=bgm,
        bgm_volume=float("nan"),
    )

    final_cmd = captured_cmds[-1]
    fc = final_cmd[final_cmd.index("-filter_complex") + 1]
    assert "volume=0.140" in fc
    assert "volume=1.000" not in fc


