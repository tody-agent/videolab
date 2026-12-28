from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest
from PIL import Image

from backend.db import Database
from backend.models import (
    CharacterProfile,
    ProductLockSpec,
    QaFixRule,
    ShotSpec,
    TrendFormula,
)
from backend.pipeline.agy_client import AgyClient
from backend.pipeline.gflow_runner import GflowRunner
from backend.pipeline.learner import analyze_reference_video, extract_scenes_ffmpeg
from backend.pipeline.policy_filter import (
    PolicyViolation,
    check_text_policy,
    load_policy_rules,
    sanitize_text_deterministic,
)
from backend.pipeline.product_lock import build_product_lock, resolve_character_refs
from backend.pipeline.prompt_compiler import (
    compile_motion_prompt,
    compile_nano3_prompt,
)
from backend.pipeline.script_planner import plan_script


def _make_abrupt_cut_video(out_path: Path, duration_sec: float = 4.0) -> Path:
    """Create a 2-color abrupt-cut 4s H.264 MP4 video with ffmpeg."""
    ffmpeg = shutil.which("ffmpeg")
    assert ffmpeg is not None, "ffmpeg must be installed"
    half = duration_sec / 2.0
    cmd = [
        ffmpeg,
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        f"color=c=0xF5D0A9:s=360x640:r=30:d={half:.2f}",
        "-f",
        "lavfi",
        "-i",
        f"color=c=0x164E4A:s=360x640:r=30:d={half:.2f}",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0,format=yuv420p[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-t",
        f"{duration_sec:.2f}",
        str(out_path),
    ]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    assert proc.returncode == 0, f"ffmpeg failed: {proc.stderr}"
    return out_path


def _make_png(path: Path, color: tuple[int, int, int], size: tuple[int, int] = (400, 600)) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.new("RGB", size, color=color).save(path, format="PNG")
    return path


def test_policy_filter_catches_vietnamese_banned_claims() -> None:
    bad_text = "cam kết khỏi 100% sau 3 ngày, inbox qua Zalo"
    violations = check_text_policy(bad_text)
    assert all(isinstance(v, PolicyViolation) for v in violations)
    categories = {v.category for v in violations}
    assert "absolute_claim" in categories
    assert "off_platform_redirect" in categories

    sanitized = sanitize_text_deterministic(bad_text)
    assert sanitized.strip() != ""
    assert check_text_policy(sanitized) == []

    # Check additional categories from YAML
    medical_hits = {v.category for v in check_text_policy("trị dứt điểm và chữa khỏi bệnh")}
    assert "medical_claim" in medical_hits
    scarcity_hits = {v.category for v in check_text_policy("chỉ còn 2 suất duy nhất hôm nay")}
    assert "fake_scarcity" in scarcity_hits
    defamation_hits = {v.category for v in check_text_policy("mua chỗ khác toàn hàng giả")}
    assert "competitor_defamation" in defamation_hits

    # Every rule replacement must itself pass policy check cleanly
    for rule in load_policy_rules():
        replacement = str(rule.get("replacement_vi") or "").strip()
        if replacement:
            assert check_text_policy(replacement) == [], (
                f"Replacement for rule {rule['id']} triggered policy violation: {replacement}"
            )

    # Clean affiliate copy must pass without violations
    clean_text = "mình dùng thử thấy thấm khá nhanh và dễ chịu"
    assert check_text_policy(clean_text) == []


async def test_learner_ffmpeg_scdet_fallback_creates_contact_sheet(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Ensure rea-video is absent so ffmpeg scdet fallback is exercised
    real_which = shutil.which
    monkeypatch.setattr(
        shutil,
        "which",
        lambda name: None if name == "rea-video" else real_which(name),
    )

    video = _make_abrupt_cut_video(tmp_path / "src.mp4", duration_sec=4.0)
    out_dir = tmp_path / "learn"

    scene_times, sheet_path = extract_scenes_ffmpeg(video, out_dir)
    assert sheet_path.is_file()
    assert sheet_path.suffix.lower() in {".jpg", ".jpeg"}
    assert len(scene_times) >= 2
    assert any(1.5 <= t <= 2.5 for t in scene_times), f"Expected cut near 2.0s, got {scene_times}"

    with Image.open(sheet_path) as img:
        assert img.width >= 400 and img.height >= 400

    captured_prompts: list[str] = []
    captured_media_counts: list[int] = []

    def stub_responder(prompt: str, media: list[tuple[Path, str]]) -> dict:
        captured_prompts.append(prompt)
        captured_media_counts.append(len(media))
        return {
            "category": "Mỹ phẩm",
            "title": "Hook cận chai 2 nhịp đối lập",
            "hook_pattern": "Chuyển màu nền đột ngột ở giây thứ 2",
            "pacing_sec_per_cut": 2.0,
            "source_language": "zh",
            "why_it_works": "Nhịp cắt rõ ràng tạo tò mò ngay cả khi xem tắt tiếng.",
            "beat_map": [
                {
                    "window_label": "0–2s",
                    "start_sec": 0.0,
                    "end_sec": 2.0,
                    "role": "Hook",
                    "summary_vi": "Mở cảnh ấm sáng giới thiệu nhanh sản phẩm.",
                    "camera_note": "Cận chính diện",
                },
                {
                    "window_label": "2–4s",
                    "start_sec": 2.0,
                    "end_sec": 4.0,
                    "role": "CTA",
                    "summary_vi": "Chuyển sang nền xanh tối nổi bật sản phẩm và mời xem giỏ hàng.",
                    "camera_note": "Tĩnh, chừa vùng đáy",
                },
            ],
            "lessons": [
                {
                    "title": "Tương phản màu giữ mắt",
                    "category": "Hook",
                    "insight_vi": "Đổi nền nóng sang lạnh ngay 2 giây tạo điểm dừng cuộn.",
                    "takeaway_vi": "Đổi góc hoặc nền ánh sáng giữa cảnh 1 và cảnh 2.",
                },
                {
                    "title": "Nhịp cắt gọn 2 giây",
                    "category": "Nhịp cắt",
                    "insight_vi": "Thời lượng ngắn phù hợp video Douyin chuyển ngữ tiếng Việt.",
                    "takeaway_vi": "Giữ mỗi ý thoại ngắn gọn 1 câu rõ ràng.",
                },
                {
                    "title": "Khung hình sạch chữ rác",
                    "category": "Khung hình",
                    "insight_vi": "Chừa vùng đáy giúp phụ đề Việt đọc rõ.",
                    "takeaway_vi": "Giữ sản phẩm nằm ở trung tâm phía trên.",
                },
                {
                    "title": "CTA nhẹ nhàng",
                    "category": "CTA an toàn",
                    "insight_vi": "Không dùng câu thúc ép cực đoan.",
                    "takeaway_vi": "Mời người xem tham khảo thông tin ở giỏ hàng.",
                },
            ],
        }

    agy = AgyClient(responder=stub_responder)
    db = Database(tmp_path / "videolab.db", seed_defaults=False)
    try:
        formula = await analyze_reference_video(
            video_path=video,
            source_url="https://www.tiktok.com/@creator/video/1234567890",
            duration_sec=4.0,
            agy=agy,
            db=db,
            out_dir=out_dir,
            demo_mode=False,
        )
        assert isinstance(formula, TrendFormula)
        assert len(formula.lessons) == 4
        assert len(formula.beat_map) == 2
        assert formula.source_language == "zh"
        assert (out_dir / "contact_sheet.jpg").is_file()
        assert captured_media_counts == [2]
        assert "silent" in captured_prompts[0].lower() or "music" in captured_prompts[0].lower()
        assert "vietnamese" in captured_prompts[0].lower() or "tiếng việt" in captured_prompts[0].lower()

        saved = db.get_trend_formula(formula.id)
        assert saved is not None
        assert saved.title == formula.title
        assert len(saved.lessons) == 4
        assert len(saved.beat_map) == 2

        # Demo mode must not call responder and still produce 4 Vietnamese lessons
        def fail_responder(prompt: str, media: list[tuple[Path, str]]) -> dict:
            raise AssertionError("demo_mode must not call live agy responder")

        demo_formula = await analyze_reference_video(
            video_path=video,
            source_url="https://www.tiktok.com/@demo/video/serum-001",
            duration_sec=4.0,
            agy=AgyClient(responder=fail_responder),
            db=db,
            out_dir=tmp_path / "learn_demo",
            demo_mode=True,
        )
        assert len(demo_formula.lessons) == 4
        assert len(demo_formula.beat_map) >= 2
        assert (tmp_path / "learn_demo" / "contact_sheet.jpg").is_file()
    finally:
        db.close()


async def test_product_lock_custom_photos_ignore_source_product(tmp_path: Path) -> None:
    video = _make_abrupt_cut_video(tmp_path / "source_other_product.mp4", duration_sec=4.0)
    photo1 = _make_png(tmp_path / "upload_sun_1.png", (255, 240, 210))
    photo2 = _make_png(tmp_path / "upload_sun_2.png", (245, 225, 190))

    seen_media: list[tuple[Path, str]] = []
    seen_prompts: list[str] = []

    def stub_responder(prompt: str, media: list[tuple[Path, str]]) -> dict:
        seen_prompts.append(prompt)
        seen_media.extend(media)
        return {
            "category": "Mỹ phẩm",
            "product_name": "Kem chống nắng SPF50",
            "exact_label_text": ["SPF50", "PA++++", "50ML"],
            "geometry": "Tuýp nhựa mềm đầu nhỏ giọt",
            "colors_materials": "Vỏ trắng mờ nắp cam nhạt",
            "estimated_dimensions_cm": {"height": 13.0, "width": 4.5, "depth": 3.0},
            "scale_anchors": {
                "hand_height_ratio": 0.72,
                "prop_comparison": "Cao gần bằng lòng bàn tay người lớn",
            },
            "immutable_invariants": ["Giữ nguyên chữ SPF50 trên thân tuýp"],
        }

    run_dir = tmp_path / "run_custom"
    spec = await build_product_lock(
        run_dir=run_dir,
        agy=AgyClient(responder=stub_responder),
        source_video=video,
        custom_product_photos=[photo1, photo2],
        custom_product_note="Kem chống nắng SPF50",
        demo_mode=False,
    )

    assert spec.source_origin == "custom_upload"
    assert spec.product_name == "Kem chống nắng SPF50"
    assert len(spec.reference_images) == 2
    assert len(seen_media) == 2
    # Must never extract candidate frames from source_video when custom photos are given
    for ref in spec.reference_images:
        ref_path = Path(ref)
        assert ref_path.is_file()
        assert ref_path.parent == run_dir / "product_refs"
        assert "candidate" not in ref_path.name
    assert not list((run_dir / "product_refs").glob("candidate*.png"))
    assert "Kem chống nắng SPF50" in seen_prompts[0]
    assert "source_other_product" not in seen_prompts[0]

    # Also verify demo_mode respects custom_product_note strictly
    demo_run_dir = tmp_path / "run_custom_demo"
    demo_spec = await build_product_lock(
        run_dir=demo_run_dir,
        agy=AgyClient(responder=lambda p, m: (_ for _ in ()).throw(AssertionError("no agy in demo"))),
        source_video=video,
        custom_product_photos=[photo1],
        custom_product_note="Kem chống nắng SPF50",
        demo_mode=True,
    )
    assert demo_spec.source_origin == "custom_upload"
    assert "Kem chống nắng SPF50" in demo_spec.product_name
    assert "Serum" not in demo_spec.product_name
    assert len(demo_spec.reference_images) == 1
    assert not list((demo_run_dir / "product_refs").glob("candidate*.png"))

    # And verify source_video-only path extracts 2 candidates and crops cleanly
    vid_run_dir = tmp_path / "run_video_only"
    vid_spec = await build_product_lock(
        run_dir=vid_run_dir,
        agy=AgyClient(
            responder=lambda p, m: {
                "best_frame_index": 0,
                "bbox": [0.2, 0.2, 0.8, 0.85],
                "category": "Mỹ phẩm",
                "product_name": "Serum mẫu video",
                "exact_label_text": ["VITAMIN C"],
                "geometry": "Chai thủy tinh trụ tròn",
                "colors_materials": "Thân nâu hổ phách",
                "estimated_dimensions_cm": {"height": 9.5, "width": 3.2, "depth": 3.2},
                "scale_anchors": {"hand_height_ratio": 0.55, "prop_comparison": "Gọn trong lòng bàn tay"},
                "immutable_invariants": ["Giữ màu hổ phách"],
            }
        ),
        source_video=video,
        demo_mode=False,
    )
    assert vid_spec.source_origin == "source_video"
    assert len(vid_spec.reference_images) == 2
    assert all(Path(p).is_file() for p in vid_spec.reference_images)


async def test_resolve_character_refs_modes(tmp_path: Path) -> None:
    db = Database(tmp_path / "videolab.db", characters_dir=tmp_path / "chars", seed_defaults=False)
    try:
        calls: list[dict] = []

        class SpyGflow:
            demo_mode = True

            async def generate_image_i2i(self, **kwargs):
                calls.append(kwargs)
                out_file = Path(kwargs["out_file"])
                _make_png(out_file, (230, 220, 210), size=(256, 448))
                return out_file

        spy = SpyGflow()
        run_dir = tmp_path / "run_char"

        # 1. auto_pov -> [] with 0 gflow calls
        pov_refs, pov_desc = await resolve_character_refs(
            mode="auto_pov",
            run_dir=run_dir,
            db=db,
            gflow=spy,
            project_id="proj-1",
            profile="default",
        )
        assert pov_refs == []
        assert "hands-only" in pov_desc.lower() or "pov" in pov_desc.lower()
        assert len(calls) == 0

        # 2. auto_synth -> 1 generate_image_i2i call, returns [synth_char.png]
        synth_refs, synth_desc = await resolve_character_refs(
            mode="auto_synth",
            run_dir=run_dir,
            db=db,
            gflow=spy,
            project_id="proj-1",
            profile="default",
            persona_hint="Vietnamese female skincare reviewer",
        )
        assert len(calls) == 1
        seed_path = run_dir / "char_seed.png"
        assert seed_path.is_file()
        assert calls[0]["refs"] == [seed_path]
        assert synth_refs == [run_dir / "synth_char.png"]
        assert synth_refs[0].is_file()
        assert synth_desc != ""

        # Also works seamlessly with real GflowRunner(demo_mode=True) using portrait silhouette seed
        real_demo_gflow = GflowRunner(demo_mode=True)
        demo_char_dir = tmp_path / "run_char_real_demo"
        demo_refs, _ = await resolve_character_refs(
            mode="auto_synth",
            run_dir=demo_char_dir,
            db=db,
            gflow=real_demo_gflow,
            project_id="demo-proj-1",
        )
        assert len(demo_refs) == 1
        assert demo_refs[0].name == "synth_char.png"
        assert demo_refs[0].is_file()
        assert (demo_char_dir / "char_seed.png").is_file()

        # 3. saved character id -> [face_path, body_path]
        face_path = _make_png(tmp_path / "chars" / "mai_face.png", (240, 210, 200))
        body_path = _make_png(tmp_path / "chars" / "mai_body.png", (200, 210, 240))
        db.create_character(
            CharacterProfile(
                id="char_mai",
                name="Mai",
                face_path=str(face_path),
                body_path=str(body_path),
                notes="Creator reviews skincare softly",
            )
        )
        saved_refs, saved_desc = await resolve_character_refs(
            mode="char_mai",
            run_dir=run_dir,
            db=db,
            gflow=spy,
            project_id="proj-1",
        )
        assert saved_refs == [face_path, body_path]
        assert saved_desc == "Creator reviews skincare softly"
        assert len(calls) == 1  # No extra gflow call for saved character
    finally:
        db.close()


def test_prompt_compiler_6_blocks_and_qa_rules() -> None:
    product_lock = ProductLockSpec(
        category="Mỹ phẩm",
        product_name="Serum Vitamin C 15%",
        exact_label_text=["VITAMIN C", "15% SERUM", "30ML"],
        geometry="Cylindrical amber glass dropper bottle with rounded shoulders",
        colors_materials="Translucent amber glass body, matte black rubber dropper, white matte paper label",
        estimated_dimensions_cm={"height": 9.5, "width": 3.2, "depth": 3.2},
        scale_anchors={
            "hand_height_ratio": 0.55,
            "prop_comparison": "About 2/3 height of a standard 330ml soda can",
        },
        immutable_invariants=["Never alter label spelling or amber glass color"],
    )
    shot = ShotSpec(
        shot_index=1,
        duration_sec=4.0,
        beat_role="Hook",
        camera_angle="Eye-level close-up handheld POV",
        label_visible=True,
        script_vi="Mình dùng thử thấy thấm khá nhanh và dễ chịu.",
        background_vi="Bàn gỗ sáng cạnh cửa sổ có nắng sớm",
    )
    qa_rules = [
        QaFixRule(
            category="Mỹ phẩm",
            failure_type="scale_error",
            rule_en="Keep bottle strictly smaller than adult palm width",
            enabled=True,
        ),
        QaFixRule(
            category="Mỹ phẩm",
            failure_type="ignored",
            rule_en="DISABLED_RULE_SHOULD_NOT_APPEAR",
            enabled=False,
        ),
    ]

    compiled = compile_nano3_prompt(
        shot=shot,
        product_lock=product_lock,
        product_ref_count=2,
        char_ref_count=1,
        qa_rules=qa_rules,
        patch_instruction="Rotate front label slightly left to avoid window glare",
        has_speaking_lips=False,
    )

    # All 6 ordered blocks present
    block_markers = [
        "1. Reference Binding",
        "2. Product Verbatim Lock",
        "3. Relative Scale Lock",
        "4. New Environment & UGC Lighting",
        "5. TikTok 9:16 Safe-Zone Framing",
        "6. Negative & Policy Constraints",
    ]
    positions = [compiled.index(marker) for marker in block_markers]
    assert positions == sorted(positions)

    # Exact Image 1..N bindings
    assert "Image 1 and Image 2" in compiled
    assert "Image 3" in compiled
    assert "Image 4" not in compiled

    # Verbatim label text & scale
    for text in ("VITAMIN C", "15% SERUM", "30ML"):
        assert text in compiled
    assert "9.5" in compiled
    assert "0.55" in compiled

    # Off-camera closed-lip UGC framing
    assert "closed-lip" in compiled.lower() or "no lip-sync" in compiled.lower()

    # TikTok 9:16 safe zones
    assert "22%" in compiled
    assert "15%" in compiled

    # Negative constraints + enabled QA rules + patch instruction
    assert "watermark" in compiled.lower()
    assert "5 fingers" in compiled.lower()
    assert "Keep bottle strictly smaller than adult palm width" in compiled
    assert "DISABLED_RULE_SHOULD_NOT_APPEAR" not in compiled
    assert "Rotate front label slightly left to avoid window glare" in compiled

    # Motion prompt normal vs lowered_motion
    motion_normal = compile_motion_prompt(shot, lowered_motion=False)
    motion_low = compile_motion_prompt(shot, lowered_motion=True)
    assert "morph" in motion_low.lower() or "stable" in motion_low.lower() or "static" in motion_low.lower()
    assert "tripod" in motion_low.lower() or "locked-off" in motion_low.lower()
    assert motion_normal != motion_low


async def test_script_planner_veo_lite_caps_narration_and_sanitizes_policy() -> None:
    product_lock = ProductLockSpec(
        category="Mỹ phẩm",
        product_name="Serum Vitamin C 15%",
        exact_label_text=["VITAMIN C", "15% SERUM", "30ML"],
        geometry="Chai thủy tinh nâu hổ phách nhỏ giọt",
        colors_materials="Thân nâu hổ phách, nắp đen mờ",
    )

    pinned = TrendFormula(
        id="frm_pinned",
        category="Mỹ phẩm",
        title="Pinned Hook 3s",
        hook_pattern="Mở bằng câu hỏi ngắn",
        pacing_sec_per_cut=4.0,
    )

    overlong_bad_script = (
        "Sản phẩm này cam kết khỏi 100% sau 3 ngày, trị dứt điểm mọi vấn đề trên da, "
        "hiệu quả tức thì và bạn nhớ inbox qua Zalo ngay hôm nay kẻo hết cơ hội cuối cùng "
        "duy nhất hôm nay nhé mọi người ơi."
    )

    call_prompts: list[str] = []

    def stub_responder(prompt: str, media: list[tuple[Path, str]]) -> dict:
        call_prompts.append(prompt)
        # First call returns script with policy violations & overlong narration
        if len(call_prompts) == 1:
            return {
                "shots": [
                    {
                        "shot_index": 1,
                        "duration_sec": 9.0,
                        "beat_role": "Hook",
                        "camera_angle": "POV cận tay cầm chai",
                        "label_visible": True,
                        "script_vi": overlong_bad_script,
                        "background_vi": "Bàn gỗ nắng sáng",
                    },
                    {
                        "shot_index": 2,
                        "duration_sec": 3.5,
                        "beat_role": "Texture",
                        "camera_angle": "Macro giọt trên mu bàn tay",
                        "label_visible": False,
                        "script_vi": "Chấm nhẹ vài giọt thấy khá dịu và dễ tán đều trên da mỗi sáng.",
                        "background_vi": "Góc bồn rửa mặt sáng",
                    },
                    {
                        "shot_index": 3,
                        "duration_sec": 8.5,
                        "beat_role": "Label",
                        "camera_angle": "Chính diện rõ nhãn",
                        "label_visible": True,
                        "script_vi": "Bao bì ghi rõ VITAMIN C 15% SERUM dung tích 30ML để mọi người dễ kiểm tra.",
                        "background_vi": "Kệ đá travertine tối giản",
                    },
                    {
                        "shot_index": 4,
                        "duration_sec": 8.0,
                        "beat_role": "CTA",
                        "camera_angle": "Cận tay đặt cạnh cốc sứ",
                        "label_visible": True,
                        "script_vi": "Mọi người tham khảo thông tin chi tiết ở giỏ hàng nhé, mua chỗ khác hàng giả.",
                        "background_vi": "Bàn trà buổi sáng",
                    },
                ]
            }
        # Rewrite call intentionally still leaves a hit to verify deterministic safety net
        return {
            "shots": [
                {
                    "shot_index": 1,
                    "script_vi": "Mình dùng thử thấy khá dễ chịu, nhưng cam kết khỏi 100% vẫn còn ở đây.",
                }
            ]
        }

    shots = await plan_script(
        product_lock=product_lock,
        source_formula=None,
        pinned_formula=pinned,
        top_formulas=[],
        agy=AgyClient(responder=stub_responder),
        video_model="veo-lite",
        user_note="Giọng tự nhiên, gần gũi",
        custom_product_mode=True,
        demo_mode=False,
    )

    assert 4 <= len(shots) <= 6
    assert "Pinned Hook 3s" in call_prompts[0]
    for shot in shots:
        assert shot.estimated_duration_sec <= 7.5, (
            f"Shot {shot.shot_index} exceeded veo-lite 7.5s cap: {shot.estimated_duration_sec}"
        )
        assert shot.duration_sec >= shot.estimated_duration_sec, (
            f"Shot {shot.shot_index} duration {shot.duration_sec} shorter than estimate {shot.estimated_duration_sec}"
        )
        assert shot.duration_sec <= 7.5
        assert check_text_policy(shot.script_vi) == [], (
            f"Shot {shot.shot_index} still has policy violation: {shot.script_vi}"
        )
    # Shot 2 requested 3.5s for a ~5.56s line; verify it was raised to cover speech.
    assert shots[1].duration_sec > 5.0

    # Demo mode emits 4 crisp serum affiliate shots cleanly grounded & policy-safe
    demo_shots = await plan_script(
        product_lock=product_lock,
        source_formula=None,
        pinned_formula=None,
        top_formulas=[],
        agy=AgyClient(responder=lambda p, m: (_ for _ in ()).throw(AssertionError("no agy in demo"))),
        video_model="omni-1.2",
        demo_mode=True,
    )
    assert len(demo_shots) == 4
    total_dur = sum(s.duration_sec for s in demo_shots)
    assert 15.0 <= total_dur <= 22.0
    for s in demo_shots:
        assert check_text_policy(s.script_vi) == []


def test_policy_filter_blocks_bare_sdt_and_phone_digits() -> None:
    assert check_text_policy("Nhắn sđt để nhận mã nhé") != []
    expected_substrings = (
        ("Nhắn sđt 0912345678 để chốt đơn", "bên dưới để chốt đơn"),
        ("Liên hệ zalo 0912345678 ngay", "bên dưới ngay"),
        ("sđt 0912 345 678. Nhanh nhé", "bên dưới. Nhanh nhé"),
        ("Nhắn sđt: 0912 345 678", "bên dưới"),
        ("zalo: 0912.345.678", "bên dưới"),
    )
    for raw, expected in expected_substrings:
        sanitized = sanitize_text_deterministic(raw)
        assert expected in sanitized, f"Expected {expected!r} in {sanitized!r}"
        assert "0912" not in sanitized
        assert "912345678" not in sanitized
        assert "dưới9123" not in sanitized
        assert check_text_policy(sanitized) == []


def test_normalize_image_to_png_composites_alpha_onto_studio_bg(tmp_path: Path) -> None:
    from backend.pipeline.product_lock import _normalize_image_to_png

    src = tmp_path / "transparent.png"
    dst = tmp_path / "normalized.png"
    Image.new("RGBA", (64, 64), (0, 0, 0, 0)).save(src, format="PNG")
    _normalize_image_to_png(src, dst)
    with Image.open(dst) as out:
        assert out.mode == "RGB"
        assert out.getpixel((10, 10)) == (246, 244, 240)

