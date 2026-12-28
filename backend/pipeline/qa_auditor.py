from __future__ import annotations

import json
import math
import re
from pathlib import Path
from typing import Any

from backend.models import ProductLockSpec, QaStage1Result, QaStage2Result, RetryRoute, ShotSpec
from backend.pipeline.agy_client import AgyClient
from backend.pipeline.policy_filter import check_text_policy

PRODUCT_IDENTITY_THRESHOLD = 90.0
LABEL_LEGIBILITY_THRESHOLD = 85.0
SCALE_ACCURACY_THRESHOLD = 90.0
TEMPORAL_CONSISTENCY_THRESHOLD = 85.0

_SRT_INDEX_RE = re.compile(r"^\d+$")
_SRT_TIME_RE = re.compile(r"\d{2}:\d{2}:\d{2},\d{3}\s*-->\s*\d{2}:\d{2}:\d{2},\d{3}")
_PLACEHOLDERS = frozenset({"", "none", "n/a", "na", "null", "-"})


def _clean_non_placeholder(value: Any) -> str:
    text = str(value or "").strip()
    return "" if text.lower() in _PLACEHOLDERS else text


def _to_score(value: Any, default: float = 0.0) -> float:
    if value is None or isinstance(value, bool):
        return default
    try:
        num = float(value)
    except (TypeError, ValueError):
        return default
    if not math.isfinite(num):
        return default
    return max(0.0, min(100.0, round(num, 2)))


def _to_bool(value: Any, default: bool) -> bool:
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)):
        if not math.isfinite(value):
            return default
        return bool(value)
    if isinstance(value, str):
        lowered = value.strip().lower()
        if lowered in {"true", "yes", "1", "pass", "clean", "ok"}:
            return True
        if lowered in {"false", "no", "0", "fail", "dirty", "unsafe", "violation"}:
            return False
    return default


def _to_int_list(value: Any) -> list[int]:
    if not isinstance(value, list):
        return []
    result: list[int] = []
    for item in value:
        if isinstance(item, bool):
            continue
        if isinstance(item, int):
            idx = item
        elif isinstance(item, float):
            if not item.is_integer():
                continue
            idx = int(item)
        elif isinstance(item, str):
            stripped = item.strip()
            if not stripped:
                continue
            try:
                idx = int(stripped)
            except ValueError:
                continue
        else:
            continue
        if idx >= 0 and idx not in result:
            result.append(idx)
    return result


def _to_str_list(value: Any) -> list[str]:
    if not isinstance(value, list):
        return []
    return [str(item).strip() for item in value if str(item).strip()]


def _extract_srt_plain_text(srt_text: str) -> str:
    """Strip SRT cue numbers and timestamps so policy regex scans spoken text cleanly."""
    lines: list[str] = []
    for raw_line in (srt_text or "").splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if _SRT_INDEX_RE.match(line) or _SRT_TIME_RE.search(line):
            continue
        lines.append(line)
    return " ".join(lines)


def _default_stage1_patch(failed_checks: list[str]) -> str:
    instructions: list[str] = []
    if "product_identity" in failed_checks:
        instructions.append(
            "Match exact bottle silhouette, cap shape, material finish, and brand colors from reference photos."
        )
    if "label_text_legibility" in failed_checks:
        instructions.append(
            "Orient the front label squarely toward the camera with crisp, sharply focused, exact printed typography and no garbled letters."
        )
    if "scale_accuracy" in failed_checks:
        instructions.append(
            "Adjust product size to realistic physical proportions relative to the human hand and nearby props."
        )
    if "anatomy_and_artifacts" in failed_checks:
        instructions.append(
            "Ensure natural five-finger hand anatomy, firm realistic grip, and no floating or warped objects."
        )
    if "policy_visual_clean" in failed_checks:
        instructions.append(
            "Remove all watermarks, platform logos, overlaid medical claims, and exaggerated promotional badges."
        )
    return " ".join(instructions)


def _default_stage1_notes_vi(failed_checks: list[str]) -> str:
    labels = {
        "product_identity": "hình dáng/màu sắc sản phẩm chưa khớp ảnh mẫu",
        "label_text_legibility": "chữ trên nhãn chưa rõ nét",
        "scale_accuracy": "tỷ lệ kích thước sản phẩm chưa tự nhiên",
        "anatomy_and_artifacts": "bàn tay hoặc chi tiết phụ bị lỗi",
        "policy_visual_clean": "có watermark hoặc nội dung hình ảnh vi phạm chính sách",
    }
    reasons = [labels[c] for c in failed_checks if c in labels]
    if not reasons:
        return "Khung hình đạt chuẩn kiểm duyệt QA Chặng 1."
    return "Chưa đạt QA Chặng 1: " + "; ".join(reasons) + "."


def _evaluate_stage1(raw: dict[str, Any], shot: ShotSpec) -> QaStage1Result:
    """Enforce hard Stage-1 thresholds in Python regardless of LLM self-reported pass."""
    # Respect shot.label_visible: do not let an LLM dodge legibility on a front-label shot.
    label_visible = bool(shot.label_visible)
    if not label_visible:
        legibility: float | None = None
    else:
        raw_leg = raw.get("label_text_legibility")
        legibility = None if raw_leg is None else _to_score(raw_leg, default=0.0)

    product_identity = _to_score(raw.get("product_identity"), default=0.0)
    scale_accuracy = _to_score(raw.get("scale_accuracy"), default=0.0)
    anatomy_ok = _to_bool(raw.get("anatomy_and_artifacts"), default=False)
    policy_clean = _to_bool(raw.get("policy_visual_clean"), default=False)

    failed_checks: list[str] = []
    if product_identity < PRODUCT_IDENTITY_THRESHOLD:
        failed_checks.append("product_identity")
    if label_visible and (legibility is None or legibility < LABEL_LEGIBILITY_THRESHOLD):
        failed_checks.append("label_text_legibility")
    if scale_accuracy < SCALE_ACCURACY_THRESHOLD:
        failed_checks.append("scale_accuracy")
    if not anatomy_ok:
        failed_checks.append("anatomy_and_artifacts")
    if not policy_clean:
        failed_checks.append("policy_visual_clean")

    passed = len(failed_checks) == 0
    if passed:
        return QaStage1Result(
            passed=True,
            product_identity=product_identity,
            label_visible=label_visible,
            label_text_legibility=legibility,
            scale_accuracy=scale_accuracy,
            anatomy_and_artifacts=True,
            policy_visual_clean=True,
            failure_type="",
            notes_vi=_clean_non_placeholder(raw.get("notes_vi")) or _default_stage1_notes_vi([]),
            patch_instruction="",
        )

    failure_type = _clean_non_placeholder(raw.get("failure_type")) or failed_checks[0]
    patch_instruction = _clean_non_placeholder(raw.get("patch_instruction")) or _default_stage1_patch(
        failed_checks
    )
    notes_vi = _clean_non_placeholder(raw.get("notes_vi")) or _default_stage1_notes_vi(failed_checks)

    return QaStage1Result(
        passed=False,
        product_identity=product_identity,
        label_visible=label_visible,
        label_text_legibility=legibility,
        scale_accuracy=scale_accuracy,
        anatomy_and_artifacts=anatomy_ok,
        policy_visual_clean=policy_clean,
        failure_type=failure_type,
        notes_vi=notes_vi,
        patch_instruction=patch_instruction,
    )


def _build_stage1_prompt(product_lock: ProductLockSpec, shot: ShotSpec) -> str:
    spec_summary = {
        "product_name": product_lock.product_name,
        "category": product_lock.category,
        "exact_label_text": product_lock.exact_label_text,
        "geometry": product_lock.geometry,
        "colors_materials": product_lock.colors_materials,
        "estimated_dimensions_cm": product_lock.estimated_dimensions_cm,
        "scale_anchors": product_lock.scale_anchors,
        "immutable_invariants": product_lock.immutable_invariants,
    }
    return (
        "You are VideoLab's strict Pre-Video Stage-1 QA Auditor.\n"
        "Compare the generated 9:16 shot frame against the product reference photos.\n"
        f"Shot index: {shot.shot_index}, label_visible: {shot.label_visible}, camera: {shot.camera_angle}.\n"
        f"Product lock specification:\n{json.dumps(spec_summary, ensure_ascii=False, indent=2)}\n\n"
        "Return ONLY a JSON object with these exact keys:\n"
        "- product_identity (0-100 number; >=90 passes)\n"
        "- label_visible (boolean)\n"
        "- label_text_legibility (0-100 number or null if label not visible; >=85 passes)\n"
        "- scale_accuracy (0-100 number; >=90 passes)\n"
        "- anatomy_and_artifacts (boolean; false if deformed fingers/hands or floating product)\n"
        "- policy_visual_clean (boolean; false if watermarks, old logos, or medical/banned claims)\n"
        "- failure_type (string; empty if passing)\n"
        "- notes_vi (concise Vietnamese explanation)\n"
        "- patch_instruction (specific English prompt patch if any check fails; empty if passing)"
    )


async def audit_frame_stage1(
    frame_path: Path,
    product_lock: ProductLockSpec,
    shot: ShotSpec,
    agy: AgyClient,
    demo_mode: bool = False,
    simulated_fail_count: int = 0,
) -> QaStage1Result:
    """Audit a generated 9:16 shot frame before spending video generation credits."""
    if demo_mode:
        if simulated_fail_count > 0:
            label_visible = bool(shot.label_visible)
            return QaStage1Result(
                passed=False,
                product_identity=91.0,
                label_visible=label_visible,
                label_text_legibility=76.0 if label_visible else None,
                scale_accuracy=82.0,
                anatomy_and_artifacts=True,
                policy_visual_clean=True,
                failure_type="label_text_legibility" if label_visible else "scale_accuracy",
                notes_vi=(
                    "Demo QA Chặng 1: chữ nhãn hơi nhỏ và tỷ lệ sản phẩm lệch nhẹ, đang tự động vá prompt."
                    if label_visible
                    else "Demo QA Chặng 1: tỷ lệ sản phẩm so với bàn tay chưa tự nhiên, đang tự động vá prompt."
                ),
                patch_instruction=(
                    "Enlarge product slightly relative to fingertips and orient the front label "
                    "squarely toward the camera with crisp, legible printed typography."
                ),
            )
        return QaStage1Result(
            passed=True,
            product_identity=95.0,
            label_visible=bool(shot.label_visible),
            label_text_legibility=92.0 if shot.label_visible else None,
            scale_accuracy=94.0,
            anatomy_and_artifacts=True,
            policy_visual_clean=True,
            failure_type="",
            notes_vi="Khung hình đạt chuẩn kiểm duyệt QA Chặng 1.",
            patch_instruction="",
        )

    frame_file = Path(frame_path)
    if not frame_file.is_file():
        raise FileNotFoundError(f"Generated frame not found: {frame_file}")

    media_items: list[tuple[Path, str]] = []
    for idx, ref in enumerate(product_lock.reference_images, start=1):
        ref_path = Path(ref)
        if ref_path.is_file():
            media_items.append((ref_path, f"Product reference image {idx}"))
    media_items.append((frame_file, f"Generated frame for shot {shot.shot_index + 1}"))

    prompt = _build_stage1_prompt(product_lock, shot)
    raw = await agy.ask_json(prompt, media=media_items)
    return _evaluate_stage1(raw, shot)


def _evaluate_stage2(raw: dict[str, Any], srt_text: str) -> QaStage2Result:
    """Apply deterministic TikTok Shop SRT policy scan and Stage-2 routing rules."""
    plain_srt = _extract_srt_plain_text(srt_text)
    violations = check_text_policy(plain_srt)
    hard_violations = [v for v in violations if v.severity == "hard"]
    warning_violations = [v for v in violations if v.severity == "warning"]

    raw_audio_clean = _to_bool(raw.get("audio_policy_clean"), default=False)
    audio_policy_clean = (len(hard_violations) == 0) and raw_audio_clean

    watermark_free = _to_bool(raw.get("watermark_free"), default=False)
    watermark_location = _clean_non_placeholder(
        raw.get("watermark_location") or raw.get("watermark_type")
    ).lower()
    raw_route = _clean_non_placeholder(raw.get("retry_route")).lower()

    temporal_ok = _to_bool(raw.get("temporal_product_consistency"), default=False)
    if "temporal_consistency" in raw and raw.get("temporal_consistency") is not None:
        if _to_score(raw.get("temporal_consistency"), default=0.0) < TEMPORAL_CONSISTENCY_THRESHOLD:
            temporal_ok = False
    motion_artifacts = _to_bool(raw.get("motion_artifacts"), default=False)
    visual_flow_ok = _to_bool(raw.get("visual_flow_and_pacing"), default=True)
    visual_policy_note = _clean_non_placeholder(raw.get("visual_policy_note"))

    issues_vi: list[str] = []
    for v in hard_violations:
        issues_vi.append(
            f"Vi phạm chính sách lời thoại/phụ đề (\"{v.matched_text}\"): {v.reason_vi}"
        )
    for v in warning_violations:
        issues_vi.append(
            f"Cảnh báo lời thoại/phụ đề (\"{v.matched_text}\"): {v.reason_vi}"
        )
    for note in _to_str_list(raw.get("issues_vi")):
        if note not in issues_vi:
            issues_vi.append(note)
    if visual_policy_note and visual_policy_note not in issues_vi:
        issues_vi.append(visual_policy_note)

    # Priority: audio_policy > edge_watermark > frame_watermark > motion_morph > none.
    retry_route: RetryRoute
    if not audio_policy_clean:
        retry_route = "audio_policy"
    elif not watermark_free:
        if (
            any(tok in watermark_location for tok in ("edge", "border", "corner", "margin"))
            or raw_route == "edge_watermark"
        ):
            retry_route = "edge_watermark"
        else:
            retry_route = "frame_watermark"
    elif (
        not temporal_ok
        or motion_artifacts
        or not visual_flow_ok
        or raw_route == "motion_morph"
    ):
        retry_route = "motion_morph"
    else:
        retry_route = "none"

    hard_blocked = (not audio_policy_clean) or (not watermark_free)
    has_soft_warnings = (not hard_blocked) and (
        retry_route == "motion_morph"
        or len(warning_violations) > 0
        or bool(visual_policy_note)
    )
    passed = (not hard_blocked) and (not has_soft_warnings)

    flagged = _to_int_list(raw.get("flagged_shot_indices"))
    if passed:
        summary_vi = (
            str(raw.get("summary_vi") or "").strip()
            or "Video đạt chuẩn QA Chặng 2: sạch chính sách, sạch watermark và chuyển cảnh ổn định."
        )
    elif hard_blocked:
        summary_vi = (
            "Chặn xuất cứng do vi phạm chính sách lời thoại hoặc watermark."
            if not issues_vi
            else f"Chặn xuất cứng ({retry_route}): {issues_vi[0]}"
        )
    else:
        summary_vi = (
            "Video có cảnh báo mềm về chuyển động/nội dung sau kiểm duyệt."
            if not issues_vi
            else f"Cảnh báo mềm ({retry_route}): {issues_vi[0]}"
        )

    return QaStage2Result(
        passed=passed,
        temporal_product_consistency=temporal_ok,
        audio_policy_clean=audio_policy_clean,
        watermark_free=watermark_free,
        visual_flow_and_pacing=visual_flow_ok,
        retry_route=retry_route,
        hard_blocked=hard_blocked,
        has_soft_warnings=has_soft_warnings,
        flagged_shot_indices=flagged,
        issues_vi=issues_vi,
        summary_vi=summary_vi,
    )


def _build_stage2_prompt(product_lock: ProductLockSpec, srt_text: str) -> str:
    spec_summary = {
        "product_name": product_lock.product_name,
        "category": product_lock.category,
        "exact_label_text": product_lock.exact_label_text,
        "immutable_invariants": product_lock.immutable_invariants,
    }
    return (
        "You are VideoLab's Final Stage-2 Video & TikTok Shop Policy QA Auditor.\n"
        "Watch and listen to the entire final 9:16 video from start to finish.\n"
        f"Product lock:\n{json.dumps(spec_summary, ensure_ascii=False, indent=2)}\n\n"
        f"Subtitle SRT transcript:\n{srt_text}\n\n"
        "Return ONLY a JSON object with these exact keys:\n"
        "- temporal_product_consistency (boolean; false if product/label morphs during motion)\n"
        "- temporal_consistency (0-100 number; >=85 passes)\n"
        "- audio_policy_clean (boolean; false if spoken/subtitle claims violate TikTok Shop VN policy)\n"
        "- watermark_free (boolean; false if any AI/platform watermark or logo appears)\n"
        "- watermark_location (\"none\", \"edge\", or \"frame\")\n"
        "- motion_artifacts (boolean; true if unnatural warping/flicker occurs)\n"
        "- visual_flow_and_pacing (boolean; false if awkward cuts or safe-zone caption overlap)\n"
        "- flagged_shot_indices (list of 0-based shot indices with issues)\n"
        "- issues_vi (list of concise Vietnamese issue descriptions)\n"
        "- summary_vi (concise Vietnamese summary)"
    )


async def audit_video_stage2(
    final_mp4: Path,
    srt_text: str,
    product_lock: ProductLockSpec,
    agy: AgyClient,
    demo_mode: bool = False,
) -> QaStage2Result:
    """Audit the assembled final.mp4 + SRT transcript with deterministic policy enforcement."""
    # Always run deterministic Vietnamese TikTok Shop policy scan before invoking agy.
    plain_srt = _extract_srt_plain_text(srt_text)
    hard_violations = [v for v in check_text_policy(plain_srt) if v.severity == "hard"]
    if hard_violations:
        return _evaluate_stage2(
            {
                "temporal_product_consistency": True,
                "audio_policy_clean": False,
                "watermark_free": True,
                "visual_flow_and_pacing": True,
                "issues_vi": [],
            },
            srt_text,
        )

    if demo_mode:
        return _evaluate_stage2(
            {
                "temporal_product_consistency": True,
                "temporal_consistency": 94,
                "audio_policy_clean": True,
                "watermark_free": True,
                "watermark_location": "none",
                "motion_artifacts": False,
                "visual_flow_and_pacing": True,
                "flagged_shot_indices": [],
                "issues_vi": [],
                "summary_vi": "Demo QA Chặng 2 đạt chuẩn: sạch chính sách, sạch watermark và nhịp cắt mượt.",
            },
            srt_text,
        )

    mp4_file = Path(final_mp4)
    if not mp4_file.is_file():
        raise FileNotFoundError(f"Final video not found: {mp4_file}")

    media_items: list[tuple[Path, str]] = []
    for idx, ref in enumerate(product_lock.reference_images, start=1):
        ref_path = Path(ref)
        if ref_path.is_file():
            media_items.append((ref_path, f"Product reference image {idx}"))
    media_items.append((mp4_file, "Final assembled 9:16 video"))

    prompt = _build_stage2_prompt(product_lock, srt_text)
    raw = await agy.ask_json(prompt, media=media_items)
    return _evaluate_stage2(raw, srt_text)
