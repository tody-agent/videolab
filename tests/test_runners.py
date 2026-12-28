from __future__ import annotations

import asyncio
import json
import re
import subprocess
from pathlib import Path

import pytest
from PIL import Image

from backend.pipeline.agy_client import AgyClient, AgyError, extract_json_object
from backend.pipeline.gflow_runner import (
    GflowError,
    GflowRunner,
    build_image_i2i_cmd,
    build_video_i2v_cmd,
    render_demo_clip,
    render_demo_frame,
)
from backend.pipeline.ingestor import (
    IngestError,
    generate_demo_source_video,
    ingest_source,
    probe_video,
    validate_tiktok_url,
)


def _make_sample_png(path: Path, color: tuple[int, int, int] = (210, 120, 60)) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    img = Image.new("RGB", (320, 480), color=color)
    img.save(path, format="PNG")
    return path


async def test_gflow_runner_serializes_same_profile_and_parallelizes_distinct(
    tmp_path: Path,
) -> None:
    ref = _make_sample_png(tmp_path / "ref.png")
    active_by_profile: dict[str, int] = {}
    max_active_by_profile: dict[str, int] = {}
    total_active = 0
    max_total_active = 0
    default_started_first = asyncio.Event()
    acc2_entered_while_default_active = asyncio.Event()

    async def fake_exec(cmd: list[str]) -> subprocess.CompletedProcess[str]:
        nonlocal total_active, max_total_active
        profile = cmd[cmd.index("--profile") + 1]
        active_by_profile[profile] = active_by_profile.get(profile, 0) + 1
        max_active_by_profile[profile] = max(
            max_active_by_profile.get(profile, 0),
            active_by_profile[profile],
        )
        total_active += 1
        max_total_active = max(max_total_active, total_active)

        try:
            if profile == "default":
                default_started_first.set()
                try:
                    await asyncio.wait_for(
                        acc2_entered_while_default_active.wait(), timeout=0.5
                    )
                except asyncio.TimeoutError:
                    pass
                await asyncio.sleep(0.05)
            else:
                await asyncio.wait_for(default_started_first.wait(), timeout=0.5)
                acc2_entered_while_default_active.set()
                await asyncio.sleep(0.05)
            return subprocess.CompletedProcess(cmd, 0, stdout="{}", stderr="")
        finally:
            active_by_profile[profile] -= 1
            total_active -= 1

    runner = GflowRunner(demo_mode=False, exec_fn=fake_exec)
    await asyncio.gather(
        runner.generate_image_i2i(
            prompt="Shot 1",
            refs=[ref],
            out_file=tmp_path / "out1.png",
            project_id="proj_1",
            profile="default",
        ),
        runner.generate_image_i2i(
            prompt="Shot 2",
            refs=[ref],
            out_file=tmp_path / "out2.png",
            project_id="proj_1",
            profile="default",
        ),
        runner.generate_image_i2i(
            prompt="Shot 3",
            refs=[ref],
            out_file=tmp_path / "out3.png",
            project_id="proj_2",
            profile="acc2",
        ),
    )

    assert max_active_by_profile["default"] == 1
    assert max_active_by_profile["acc2"] == 1
    assert max_total_active >= 2


def test_build_image_i2i_validates_local_refs_and_limit(tmp_path: Path) -> None:
    missing = tmp_path / "does_not_exist.png"
    with pytest.raises(ValueError, match="exist"):
        build_image_i2i_cmd(
            prompt="Studio serum shot",
            refs=[missing],
            out_file=tmp_path / "out.png",
            project_id="proj_1",
            profile="default",
        )

    # Reject UUID and @Name refs
    with pytest.raises(ValueError):
        build_image_i2i_cmd(
            prompt="Studio serum shot",
            refs=[Path("123e4567-e89b-12d3-a456-426614174000")],
            out_file=tmp_path / "out.png",
            project_id="proj_1",
        )
    with pytest.raises(ValueError):
        build_image_i2i_cmd(
            prompt="Studio serum shot",
            refs=[Path("@Creator")],
            out_file=tmp_path / "out.png",
            project_id="proj_1",
        )

    refs_15 = [_make_sample_png(tmp_path / f"r{i}.png") for i in range(15)]
    with pytest.raises(ValueError, match="14"):
        build_image_i2i_cmd(
            prompt="Too many refs",
            refs=refs_15,
            out_file=tmp_path / "out.png",
            project_id="proj_1",
        )

    ref1, ref2 = refs_15[0], refs_15[1]
    out_file = tmp_path / "shot_01.png"
    cmd = build_image_i2i_cmd(
        prompt="Editorial sunlit vanity",
        refs=[ref1, ref2],
        out_file=out_file,
        project_id="proj_abc",
        profile="p1",
        model="nano3",
        aspect="9:16",
    )

    assert cmd[:4] == ["gflow", "image", "i2i", "Editorial sunlit vanity"]
    assert cmd[cmd.index("--model") + 1] == "nano3"
    assert cmd[cmd.index("--aspect") + 1] == "9:16"
    ref_values = [cmd[i + 1] for i, tok in enumerate(cmd) if tok == "--ref"]
    assert ref_values == [str(ref1.resolve()), str(ref2.resolve())]
    assert cmd[cmd.index("--out-file") + 1] == str(out_file.resolve())
    assert cmd[cmd.index("--project") + 1] == "proj_abc"
    assert cmd[cmd.index("--profile") + 1] == "p1"


def test_build_video_i2v_omits_duration_for_veo_lite(tmp_path: Path) -> None:
    frame = _make_sample_png(tmp_path / "frame.png")
    out_file = tmp_path / "clip.mp4"

    veo_cmd = build_video_i2v_cmd(
        initial_frame=frame,
        prompt="Subtle dolly in",
        out_file=out_file,
        project_id="proj_1",
        profile="default",
        model="veo-lite",
        duration_sec=6,
        aspect="9:16",
    )
    assert "--duration" not in veo_cmd
    assert "--resolution" not in veo_cmd
    assert "--end-frame" not in veo_cmd
    assert veo_cmd[veo_cmd.index("--model") + 1] == "veo-lite"
    assert veo_cmd[veo_cmd.index("--initial-frame") + 1] == str(frame.resolve())

    omni_cmd = build_video_i2v_cmd(
        initial_frame=frame,
        prompt="Subtle dolly in",
        out_file=out_file,
        project_id="proj_1",
        profile="default",
        model="omni-1.2",
        duration_sec=6,
        aspect="9:16",
    )
    idx = omni_cmd.index("--duration")
    assert omni_cmd[idx : idx + 2] == ["--duration", "6"]
    assert omni_cmd[omni_cmd.index("--model") + 1] == "omni-1.2"

    with pytest.raises(ValueError, match="3"):
        build_video_i2v_cmd(
            initial_frame=frame,
            prompt="Too short",
            out_file=out_file,
            project_id="proj_1",
            model="omni-1.2",
            duration_sec=2,
        )
    with pytest.raises(ValueError, match="15"):
        build_video_i2v_cmd(
            initial_frame=frame,
            prompt="Too long",
            out_file=out_file,
            project_id="proj_1",
            model="omni-1.2",
            duration_sec=16,
        )


async def test_agy_client_uses_sha1_cache_and_classifies_auth_error(
    tmp_path: Path,
) -> None:
    media_file = _make_sample_png(tmp_path / "product.png")
    calls: list[tuple[list[str], Path]] = []

    def fake_runner(
        cmd: list[str], cwd: Path | None = None, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        assert cwd is not None
        assert Path(cwd) != media_file.parent
        staged = [p for p in Path(cwd).iterdir() if p.is_file()]
        assert len(staged) == 1
        assert staged[0].read_bytes() == media_file.read_bytes()
        calls.append((cmd, Path(cwd)))
        return subprocess.CompletedProcess(
            cmd,
            0,
            stdout=json.dumps({"response": '```json\n{"product": "Serum C"}\n```'}),
            stderr="",
        )

    client = AgyClient(
        cache_dir=tmp_path / "cache",
        model="",
        timeout_sec=120,
        max_concurrency=2,
        runner=fake_runner,
    )
    first = await client.ask_json("Inspect product", media=[(media_file, "Front photo")])
    second = await client.ask_json("Inspect product", media=[(media_file, "Front photo")])

    assert first == {"product": "Serum C"}
    assert second == {"product": "Serum C"}
    assert len(calls) == 1

    cmd = calls[0][0]
    assert "--model" not in cmd
    assert "--output-format" in cmd and cmd[cmd.index("--output-format") + 1] == "json"
    assert "--sandbox" in cmd
    assert cmd[cmd.index("--print-timeout") + 1] == "120s"
    assert "read_file" in cmd[cmd.index("-p") + 1]

    # Model provided includes --model
    model_calls: list[list[str]] = []

    def model_runner(
        cmd: list[str], cwd: Path | None = None, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        model_calls.append(cmd)
        return subprocess.CompletedProcess(cmd, 0, stdout='{"ok": true}', stderr="")

    client_with_model = AgyClient(model="gemini-2.5-pro", runner=model_runner)
    res = await client_with_model.ask_json("Ping")
    assert res == {"ok": True}
    assert model_calls[0][model_calls[0].index("--model") + 1] == "gemini-2.5-pro"

    # Auth error classification
    def auth_fail_runner(
        cmd: list[str], cwd: Path | None = None, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        return subprocess.CompletedProcess(
            cmd,
            1,
            stdout="",
            stderr="Account is not eligible; please sign in at accounts.google.com",
        )

    auth_client = AgyClient(runner=auth_fail_runner)
    with pytest.raises(AgyError) as exc_info:
        await auth_client.ask_json("Hello")
    assert exc_info.value.signed_out is True


async def test_agy_client_caps_concurrency(tmp_path: Path) -> None:
    active = 0
    max_active = 0

    async def slow_runner(
        cmd: list[str], cwd: Path | None = None, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        nonlocal active, max_active
        active += 1
        max_active = max(max_active, active)
        await asyncio.sleep(0.05)
        active -= 1
        return subprocess.CompletedProcess(cmd, 0, stdout='{"ok": true}', stderr="")

    client = AgyClient(max_concurrency=2, runner=slow_runner)
    await asyncio.gather(*(client.ask_json(f"Prompt {i}") for i in range(5)))
    assert max_active <= 2


def test_extract_json_object_variants() -> None:
    assert extract_json_object('{"a": 1}') == {"a": 1}
    assert extract_json_object('Sure!\n```json\n{"b": "ok"}\n```\nDone.') == {"b": "ok"}
    assert extract_json_object('Preamble text {"c": [1, 2]} trailing') == {"c": [1, 2]}
    assert extract_json_object(
        json.dumps({"type": "result", "result": '{"d": true}'})
    ) == {"d": True}
    # Domain payload that happens to have a non-JSON "result" key stays intact
    domain = {"result": "pass", "score": 95}
    assert extract_json_object(json.dumps(domain)) == domain
    with pytest.raises(AgyError):
        extract_json_object("no json anywhere")


async def test_gflow_runner_auth_error_and_preflight(tmp_path: Path) -> None:
    def auth_exec(cmd: list[str]) -> subprocess.CompletedProcess[str]:
        return subprocess.CompletedProcess(
            cmd, 2, stdout="", stderr="Session expired, please sign in again"
        )

    runner = GflowRunner(demo_mode=False, exec_fn=auth_exec)
    with pytest.raises(GflowError) as exc_info:
        await runner.create_project("videolab-test", profile="default")
    assert exc_info.value.signed_out is True
    assert exc_info.value.exit_code == 2

    # Preflight should never crash even if gflow/agy are absent
    pf = await GflowRunner(demo_mode=True).preflight_check(profile="default")
    assert pf["ffmpeg"]["installed"] is True
    assert pf["ffprobe"]["installed"] is True
    assert "gflow" in pf and "agy" in pf and "yt_dlp" in pf
    assert pf["ready"] is True


def test_demo_frame_and_clip_rendering(tmp_path: Path) -> None:
    # Without ref: renders crisp amber dropper bottle mockup
    frame_mockup = render_demo_frame(
        tmp_path / "mockup.png",
        refs=[],
        shot_label="shot_01",
        product_name="Serum Vitamin C 15%",
    )
    with Image.open(frame_mockup) as im:
        assert im.size == (1080, 1920)
        assert im.format == "PNG"

    # With real product ref: composites uploaded image proportionally
    product_ref = _make_sample_png(tmp_path / "uploaded_product.png", color=(40, 150, 130))
    frame_ref = render_demo_frame(
        tmp_path / "composited.png",
        refs=[product_ref],
        shot_label="shot_02",
        product_name="Sữa rửa mặt dịu nhẹ",
    )
    with Image.open(frame_mockup) as mockup_im:
        mockup_bytes = mockup_im.tobytes()
    with Image.open(frame_ref) as im:
        assert im.size == (1080, 1920)
        assert im.tobytes() != mockup_bytes

    clip = render_demo_clip(frame_ref, tmp_path / "clip.mp4", duration_sec=2.0)
    info = probe_video(clip)
    assert info["width"] == 1080
    assert info["height"] == 1920
    assert info["video_codec"] == "h264"
    assert info["has_audio"] is True
    assert 1.8 <= info["duration_sec"] <= 2.3


async def test_ingestor_probes_real_ffmpeg_mp4_and_validates_url(
    tmp_path: Path,
) -> None:
    demo_mp4 = generate_demo_source_video(tmp_path / "source.mp4")
    info = probe_video(demo_mp4)
    assert info["width"] == 1080
    assert info["height"] == 1920
    assert info["duration_sec"] >= 2.8
    assert info["video_codec"] == "h264"
    assert info["has_audio"] is True

    # Verify ffmpeg scdet actually detects scene cuts (>= 2 cuts in 3-scene video)
    scdet = subprocess.run(
        [
            "ffmpeg",
            "-hide_banner",
            "-i",
            str(demo_mp4),
            "-vf",
            "scdet=threshold=10",
            "-f",
            "null",
            "-",
        ],
        capture_output=True,
        text=True,
        check=True,
    )
    cuts = re.findall(r"lavfi\.scd\.time:\s*([0-9.]+)", scdet.stderr)
    assert len(cuts) >= 2

    # Valid TikTok URLs
    assert validate_tiktok_url("https://www.tiktok.com/@shop/video/7123456789012345678") is True
    assert validate_tiktok_url("https://tiktok.com/@shop/video/123") is True
    assert validate_tiktok_url("https://m.tiktok.com/v/123.html") is True
    assert validate_tiktok_url("https://vt.tiktok.com/ZSYabc123/") is True
    assert validate_tiktok_url("http://vm.tiktok.com/ZM12345/") is True

    # Rejected URLs
    assert validate_tiktok_url("javascript:alert(1)") is False
    assert validate_tiktok_url("file:///etc/passwd") is False
    assert validate_tiktok_url("https://youtube.com/watch?v=123") is False
    assert validate_tiktok_url("https://tiktok.com.evil.com/video/123") is False
    assert validate_tiktok_url("https://sub.tiktok.com/video/123") is False
    assert validate_tiktok_url("https://www.tiktok.com/@a\n/video/1") is False
    assert validate_tiktok_url("https://www.tiktok.com/@a\x00/video/1") is False
    assert validate_tiktok_url("") is False

    # ingest_source in demo_mode and upload fallback
    demo_res = await ingest_source(tmp_path / "run_demo", demo_mode=True)
    assert demo_res["origin"] == "demo"
    assert demo_res["width"] == 1080
    assert Path(demo_res["source_video_path"]).is_file()

    upload_res = await ingest_source(tmp_path / "run_upload", uploaded_file=demo_mp4)
    assert upload_res["origin"] == "upload"
    assert Path(upload_res["source_video_path"]).is_file()

    with pytest.raises(IngestError):
        await ingest_source(tmp_path / "run_bad", source_url="javascript:alert(1)")


async def test_preflight_and_auth_error_distinguish_authenticated_vs_negative(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import shutil as _shutil

    real_which = _shutil.which

    def fake_which(name: str) -> str | None:
        if name == "gflow":
            return "/usr/bin/gflow"
        if name in {"agy", "yt-dlp"}:
            return None
        return real_which(name)

    monkeypatch.setattr("backend.pipeline.gflow_runner.shutil.which", fake_which)

    # Positive text output ("Authenticated as ...") marks authenticated=True and queries credits
    calls_pos: list[list[str]] = []

    def positive_exec(cmd: list[str]) -> subprocess.CompletedProcess[str]:
        calls_pos.append(cmd)
        if cmd[1:3] == ["auth", "status"]:
            return subprocess.CompletedProcess(
                cmd, 0, stdout="Authenticated as user@example.com\n", stderr=""
            )
        if cmd[1:3] == ["credits", "user"]:
            return subprocess.CompletedProcess(
                cmd, 0, stdout='{"remaining": 420}', stderr=""
            )
        return subprocess.CompletedProcess(cmd, 0, stdout="doctor ok", stderr="")

    pf_pos = await GflowRunner(demo_mode=False, exec_fn=positive_exec).preflight_check(
        profile="default"
    )
    assert pf_pos["gflow"]["authenticated"] is True
    assert pf_pos["gflow"]["credits"] == {"remaining": 420}
    assert any(cmd[1:3] == ["credits", "user"] for cmd in calls_pos)

    # Positive JSON output ({"authenticated": true}) also passes
    def positive_json_exec(cmd: list[str]) -> subprocess.CompletedProcess[str]:
        if cmd[1:3] == ["auth", "status"]:
            return subprocess.CompletedProcess(
                cmd, 0, stdout='{"authenticated": true}', stderr=""
            )
        if cmd[1:3] == ["credits", "user"]:
            return subprocess.CompletedProcess(
                cmd, 0, stdout='{"remaining": 100}', stderr=""
            )
        return subprocess.CompletedProcess(cmd, 0, stdout="doctor ok", stderr="")

    pf_json = await GflowRunner(
        demo_mode=False, exec_fn=positive_json_exec
    ).preflight_check(profile="default")
    assert pf_json["gflow"]["authenticated"] is True
    assert pf_json["gflow"]["credits"] == {"remaining": 100}

    # Negative output ("not authenticated") marks authenticated=False and skips credits lookup
    calls_neg: list[list[str]] = []

    def negative_exec(cmd: list[str]) -> subprocess.CompletedProcess[str]:
        calls_neg.append(cmd)
        if cmd[1:3] == ["auth", "status"]:
            return subprocess.CompletedProcess(
                cmd, 0, stdout="Status: not authenticated", stderr=""
            )
        return subprocess.CompletedProcess(cmd, 0, stdout="doctor ok", stderr="")

    pf_neg = await GflowRunner(demo_mode=False, exec_fn=negative_exec).preflight_check(
        profile="default"
    )
    assert pf_neg["gflow"]["authenticated"] is False
    assert pf_neg["gflow"]["credits"] is None
    assert not any(cmd[1:3] == ["credits", "user"] for cmd in calls_neg)

    # Non-auth non-zero error mentioning "authenticated" must not set signed_out=True
    def non_auth_gflow_exec(cmd: list[str]) -> subprocess.CompletedProcess[str]:
        return subprocess.CompletedProcess(
            cmd, 1, stdout="", stderr="Already authenticated, but project quota exceeded"
        )

    with pytest.raises(GflowError) as gflow_exc:
        await GflowRunner(demo_mode=False, exec_fn=non_auth_gflow_exec).create_project(
            "videolab-quota"
        )
    assert gflow_exc.value.signed_out is False

    # AgyClient classifies "not authenticated" as signed_out=True, but not "already authenticated"
    def agy_not_auth(
        cmd: list[str], cwd: Path | None = None, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        return subprocess.CompletedProcess(
            cmd, 1, stdout="", stderr="Error: user is not authenticated"
        )

    with pytest.raises(AgyError) as agy_neg_exc:
        await AgyClient(runner=agy_not_auth).ask_json("Ping")
    assert agy_neg_exc.value.signed_out is True

    def agy_non_auth(
        cmd: list[str], cwd: Path | None = None, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        return subprocess.CompletedProcess(
            cmd, 1, stdout="", stderr="Already authenticated, upstream rate limit"
        )

    with pytest.raises(AgyError) as agy_pos_exc:
        await AgyClient(runner=agy_non_auth).ask_json("Ping")
    assert agy_pos_exc.value.signed_out is False


async def test_ingest_source_rejects_invalid_url_even_with_uploaded_file(
    tmp_path: Path,
) -> None:
    demo_mp4 = generate_demo_source_video(tmp_path / "uploaded.mp4")
    bad_dir = tmp_path / "run_bad_combo"

    with pytest.raises(IngestError, match="Invalid"):
        await ingest_source(
            bad_dir,
            source_url="javascript:alert(1)",
            uploaded_file=demo_mp4,
        )
    assert not (bad_dir / "source.mp4").exists()

    good_dir = tmp_path / "run_good_combo"
    good_url = "https://www.tiktok.com/@shop/video/7123456789012345678"
    res = await ingest_source(
        good_dir,
        source_url=good_url,
        uploaded_file=demo_mp4,
    )
    assert res["origin"] == "upload"
    assert res["source_url"] == good_url
    assert Path(res["source_video_path"]).is_file()


async def test_extract_json_is_error_empty_userinfo_and_preflight_ytdlp_module(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    # Exit-0 envelope with is_error: true raises AgyError (with auth classification)
    with pytest.raises(AgyError) as err_exc:
        extract_json_object(json.dumps({"is_error": True, "result": "Model quota exceeded"}))
    assert "quota" in str(err_exc.value).lower()
    assert err_exc.value.signed_out is False

    with pytest.raises(AgyError) as auth_exc:
        extract_json_object(json.dumps({"is_error": True, "error": "Please sign in first"}))
    assert auth_exc.value.signed_out is True

    # Empty userinfo @tiktok.com must be rejected
    assert validate_tiktok_url("https://@tiktok.com/@creator/video/123456") is False
    assert validate_tiktok_url("https://www.tiktok.com/@creator/video/123456") is True

    # preflight_check detects yt_dlp Python module when yt-dlp binary is not on PATH
    import shutil as _shutil

    real_which = _shutil.which

    def no_ytdlp_which(name: str) -> str | None:
        if name == "yt-dlp":
            return None
        return real_which(name)

    monkeypatch.setattr("backend.pipeline.gflow_runner.shutil.which", no_ytdlp_which)
    monkeypatch.setattr(
        "backend.pipeline.gflow_runner.importlib.util.find_spec",
        lambda name: object() if name == "yt_dlp" else None,
    )
    pf = await GflowRunner(demo_mode=True).preflight_check(profile="default")
    assert pf["yt_dlp"]["installed"] is True
    assert pf["yt_dlp"]["path"] is not None


async def test_extract_json_unwraps_agy_164_envelope_and_rejects_poisoned_cache(
    tmp_path: Path,
) -> None:
    # Exact agy CLI 1.6.4 --output-format json shape (includes duration_seconds & future metadata)
    real_agy_164_stdout = json.dumps(
        {
            "conversation_id": "055a398f-db14-4c5f-abbb-1bf03f8120a7",
            "status": "SUCCESS",
            "response": '```json\n{"shots": [{"shot_index": 1, "script_vi": "Xin chào"}]}\n```\n',
            "duration_seconds": 7.16,
            "num_turns": 1,
            "usage": {
                "input_tokens": 10415,
                "output_tokens": 657,
                "thinking_tokens": 616,
                "cache_read_tokens": 8113,
                "total_tokens": 11072,
            },
            "future_cli_field": "should-never-break-unwrapping",
        }
    )
    unwrapped = extract_json_object(real_agy_164_stdout)
    assert "shots" in unwrapped
    assert unwrapped["shots"][0]["script_vi"] == "Xin chào"

    # Preceding diagnostic lines on stdout before final JSON envelope
    noisy_stdout = "Loaded workspace skills\n" + real_agy_164_stdout
    assert "shots" in extract_json_object(noisy_stdout)

    # structured_output envelope returns object directly
    structured_stdout = json.dumps(
        {
            "conversation_id": "4e502687-290c-4030-b908-5ed6c68fa5dc",
            "status": "SUCCESS",
            "response": '{"shots":[{"shot_index":1}]}',
            "structured_output": {"shots": [{"shot_index": 1}]},
            "duration_seconds": 4.45,
            "num_turns": 1,
        }
    )
    assert extract_json_object(structured_stdout) == {"shots": [{"shot_index": 1}]}

    # Non-SUCCESS agy envelope raises AgyError cleanly
    err_envelope = json.dumps(
        {
            "conversation_id": "",
            "status": "ERROR",
            "response": "",
            "error": "invalid model selection",
            "duration_seconds": 0,
            "num_turns": 0,
        }
    )
    with pytest.raises(AgyError, match="invalid model"):
        extract_json_object(err_envelope)

    # Envelope whose response is plain non-JSON text must raise AgyError (never return raw envelope!)
    plain_text_envelope = json.dumps(
        {
            "conversation_id": "abc-123",
            "status": "SUCCESS",
            "response": "Sorry, I could not open the video file.",
            "duration_seconds": 2.1,
            "num_turns": 1,
        }
    )
    with pytest.raises(AgyError):
        extract_json_object(plain_text_envelope)

    # Poisoned cache file storing a raw agy envelope must be ignored and recomputed
    cache_dir = tmp_path / "agy_cache"
    calls = 0

    def runner(cmd: list[str], cwd: Path | None = None, **kwargs: object) -> subprocess.CompletedProcess[str]:
        nonlocal calls
        calls += 1
        return subprocess.CompletedProcess(cmd, 0, stdout=real_agy_164_stdout, stderr="")

    client = AgyClient(cache_dir=cache_dir, runner=runner)
    key = client._compute_cache_key("Plan shots", [])
    poisoned_file = cache_dir / f"{key}.json"
    cache_dir.mkdir(parents=True, exist_ok=True)
    poisoned_file.write_text(real_agy_164_stdout, encoding="utf-8")

    result = await client.ask_json("Plan shots")
    assert calls == 1
    assert "shots" in result


