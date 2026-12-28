from __future__ import annotations

from backend.models import ProductLockSpec, QaFixRule, ShotSpec


def _format_index_range(start: int, count: int) -> str:
    if count <= 0:
        return ""
    if count == 1:
        return f"Image {start}"
    if count == 2:
        return f"Image {start} and Image {start + 1}"
    return f"Images {start} through {start + count - 1}"


def _build_reference_binding_block(product_ref_count: int, char_ref_count: int) -> str:
    p_count = max(0, int(product_ref_count))
    c_count = max(0, int(char_ref_count))
    parts: list[str] = []

    if p_count > 0:
        noun = "photo" if p_count == 1 else "photos"
        verb = "is" if p_count == 1 else "are"
        parts.append(
            f"{_format_index_range(1, p_count)} {verb} the exact ground-truth product {noun}; "
            "match packaging silhouette, colors, and label faithfully."
        )
    else:
        parts.append("No external product reference index provided; follow the verbatim specification strictly.")

    if c_count > 0:
        start_idx = p_count + 1
        noun = "reference" if c_count == 1 else "references (face and body)"
        verb = "is" if c_count == 1 else "are"
        parts.append(
            f"{_format_index_range(start_idx, c_count)} {verb} the exact creator identity {noun}."
        )
    else:
        parts.append("Hands-only POV framing; do not show any human face.")

    return " ".join(parts)


def _build_product_lock_block(shot: ShotSpec, product_lock: ProductLockSpec) -> str:
    lines: list[str] = [
        f"Product: {product_lock.product_name or 'Exact referenced product'} ({product_lock.category}).",
    ]
    if product_lock.geometry:
        lines.append(f"Geometry: {product_lock.geometry}.")
    if product_lock.colors_materials:
        lines.append(f"Colors & materials: {product_lock.colors_materials}.")
    if product_lock.exact_label_text:
        quoted = ", ".join(f'"{text}"' for text in product_lock.exact_label_text)
        lines.append(f"Verbatim front label text (exact spelling and layout): {quoted}.")
    if shot.label_visible:
        lines.append("Orient the front label cleanly toward the camera so all printed text stays crisp and legible.")
    else:
        lines.append("Angle/texture shot where front label may be oblique or partially obscured; do not invent garbled text.")
    if product_lock.immutable_invariants:
        inv = "; ".join(product_lock.immutable_invariants)
        lines.append(f"Immutable invariants: {inv}.")
    return " ".join(lines)


def _build_scale_lock_block(product_lock: ProductLockSpec) -> str:
    dims = product_lock.estimated_dimensions_cm or {}
    height = dims.get("height", 0.0)
    width = dims.get("width", 0.0)
    depth = dims.get("depth", 0.0)
    anchors = product_lock.scale_anchors or {}
    hand_ratio = anchors.get("hand_height_ratio", 0.55)
    prop_cmp = str(anchors.get("prop_comparison") or "").strip()

    parts = [
        f"Physical dimensions: approximately {height}cm (H) x {width}cm (W) x {depth}cm (D).",
        f"Relative hand scale: product height equals {hand_ratio} ratio relative to an average adult palm and fingers.",
    ]
    if prop_cmp:
        parts.append(f"Prop comparison: {prop_cmp}.")
    parts.append("Do not oversize or shrink the product between shots.")
    return " ".join(parts)


def _build_environment_block(shot: ShotSpec, has_speaking_lips: bool) -> str:
    env_desc = (shot.background_vi or "Clean bright modern wooden tabletop by a sunlit window").strip()
    angle = (shot.camera_angle or "Natural eye-level close-up UGC POV").strip()
    beat = (shot.beat_role or "Product showcase").strip()

    framing_rule = (
        "Natural talking-head UGC framing facing the lens with relaxed speaking expression."
        if has_speaking_lips
        else (
            "Off-camera voiceover B-roll framing: hands-on product demonstration or gentle closed-lip "
            "reaction only; zero speaking mouth movement, no lip-sync talking pose."
        )
    )
    return (
        f"Completely fresh setting distinct from any reference video: {env_desc}. "
        f"Shot role: {beat}. Camera angle: {angle}, 28mm-35mm smartphone lens look, "
        f"authentic natural UGC daylight, crisp micro-contrast, soft realistic shadows. {framing_rule}"
    )


def _build_safe_zone_block() -> str:
    return (
        "Vertical 9:16 composition (1080x1920) designed for TikTok Shop safe zones. "
        "Keep the hero product and focal action inside the upper-middle left-of-center safe region. "
        "Leave the bottom 22% completely clean and uncluttered for Vietnamese subtitles and the shopping cart button, "
        "and keep the right 15% free of critical product details for Like/Comment/Share icons."
    )


def _build_negative_and_policy_block(
    qa_rules: list[QaFixRule], patch_instruction: str
) -> str:
    parts = [
        "No watermarks, no TikTok/Douyin logos, no third-party platform branding, no AI-generated gibberish text.",
        "Anatomically accurate hands with exactly 5 fingers per hand, natural nails and joints, no floating or clipping objects.",
        "No exaggerated medical claims, no promotional discount badges, no price stickers, no before/after split gimmicks burned onto the frame.",
    ]
    active_rules = [r.rule_en.strip() for r in qa_rules if r.enabled and r.rule_en.strip()]
    if active_rules:
        parts.append("Active QA prevention rules: " + "; ".join(active_rules) + ".")
    patch = (patch_instruction or "").strip()
    if patch:
        parts.append(f"Mandatory QA Patch: {patch}.")
    return " ".join(parts)


def compile_nano3_prompt(
    shot: ShotSpec,
    product_lock: ProductLockSpec,
    product_ref_count: int,
    char_ref_count: int,
    qa_rules: list[QaFixRule],
    patch_instruction: str = "",
    has_speaking_lips: bool = False,
) -> str:
    """Compile a precision 6-block English prompt for Nano Banana 3 (`gflow image i2i --model nano3`)."""
    blocks = [
        f"1. Reference Binding: {_build_reference_binding_block(product_ref_count, char_ref_count)}",
        f"2. Product Verbatim Lock: {_build_product_lock_block(shot, product_lock)}",
        f"3. Relative Scale Lock: {_build_scale_lock_block(product_lock)}",
        f"4. New Environment & UGC Lighting: {_build_environment_block(shot, has_speaking_lips)}",
        f"5. TikTok 9:16 Safe-Zone Framing: {_build_safe_zone_block()}",
        f"6. Negative & Policy Constraints: {_build_negative_and_policy_block(qa_rules, patch_instruction)}",
    ]
    return "\n".join(blocks)


def compile_motion_prompt(shot: ShotSpec, lowered_motion: bool = False) -> str:
    """Compile a smooth English i2v motion prompt; tighten stability when lowered_motion=True."""
    angle = (shot.camera_angle or "close-up UGC framing").strip()
    role = (shot.beat_role or "product showcase").strip()

    if lowered_motion:
        return (
            f"Locked-off static tripod camera, zero panning, zero zooming, zero spinning ({angle}, {role}). "
            "Minimal subtle motion limited to gentle ambient daylight shimmer and barely perceptible natural finger steadiness. "
            "Keep product geometry, dimensions, cap, and exact front label text completely static and rigid with zero morphing or flicker. "
            "Keep hands anatomically accurate with 5 fingers and preserve uncluttered bottom 22% and right 15% safe zones."
        )

    return (
        f"Smooth subtle authentic UGC motion ({angle}, {role}): gentle natural micro push-in under 5% scale change, "
        "soft natural wrist tilt presenting the product cleanly while keeping front label steady and fully readable. "
        "Natural 5-finger hand movement, consistent lighting, rigid immutable product shape and colors with zero label warping or flicker. "
        "No rapid camera whips, no mouth talking animation, keep bottom 22% and right 15% safe zones calm."
    )
