from __future__ import annotations

import json
import re
from typing import Any

from backend.models import ProductLockSpec, ShotSpec, TrendFormula
from backend.pipeline.agy_client import AgyClient
from backend.pipeline.policy_filter import (
    check_text_policy,
    sanitize_text_deterministic,
)

MAX_SHOTS = 6
VEO_LITE_MAX_DURATION_SEC = 7.5
OMNI_MIN_DURATION_SEC = 3.0
OMNI_MAX_DURATION_SEC = 15.0
_WORDS_PER_SEC = 3.1
_BASE_PAUSE_SEC = 0.4
_CLAUSE_SPLIT_RE = re.compile(r"(?<=[.!?])\s+")


def estimate_vi_speech_duration_sec(
    text: str, words_per_sec: float = _WORDS_PER_SEC
) -> float:
    """Estimate Vietnamese neural TTS duration in seconds from whitespace tokens."""
    words = [w for w in (text or "").strip().split() if w]
    if not words:
        return 2.0
    rate = max(1.0, float(words_per_sec))
    return round(max(2.0, len(words) / rate + _BASE_PAUSE_SEC), 2)


def trim_vi_script_for_duration(
    text: str,
    max_sec: float = VEO_LITE_MAX_DURATION_SEC,
    words_per_sec: float = _WORDS_PER_SEC,
) -> str:
    """Trim Vietnamese narration cleanly so its estimated TTS duration stays <= max_sec."""
    cleaned = " ".join((text or "").strip().split())
    if not cleaned:
        return ""
    if estimate_vi_speech_duration_sec(cleaned, words_per_sec) <= max_sec:
        return cleaned

    max_words = max(4, int((max_sec - _BASE_PAUSE_SEC) * words_per_sec))

    # Prefer stopping at a complete sentence boundary.
    sentences = _CLAUSE_SPLIT_RE.split(cleaned)
    acc: list[str] = []
    word_count = 0
    for sentence in sentences:
        s_words = sentence.split()
        if word_count + len(s_words) <= max_words:
            acc.append(sentence)
            word_count += len(s_words)
        else:
            break
    if acc:
        candidate = " ".join(acc).strip()
        if estimate_vi_speech_duration_sec(candidate, words_per_sec) <= max_sec:
            return candidate

    # Fall back to trimming at word boundary and ending cleanly with a period.
    words = cleaned.split()[:max_words]
    candidate = " ".join(words).rstrip(" ,;:-")
    if candidate and candidate[-1] not in ".!?":
        candidate += "."
    return candidate


def _format_formula_summary(label: str, formula: TrendFormula) -> str:
    beats = "; ".join(f"{b.window_label} ({b.role}): {b.summary_vi}" for b in formula.beat_map[:5])
    return (
        f"- {label}: title='{formula.title}', hook='{formula.hook_pattern}', "
        f"pacing={formula.pacing_sec_per_cut}s/cut, beats=[{beats}]"
    )


def _build_planner_prompt(
    product_lock: ProductLockSpec,
    source_formula: TrendFormula | None,
    pinned_formula: TrendFormula | None,
    top_formulas: list[TrendFormula],
    video_model: str,
    user_note: str,
    custom_product_mode: bool,
) -> str:
    formula_lines: list[str] = []
    if pinned_formula is not None:
        formula_lines.append(_format_formula_summary("PINNED FORMULA (HIGHEST PRIORITY)", pinned_formula))
    if source_formula is not None:
        formula_lines.append(_format_formula_summary("SOURCE VIDEO RHYTHM", source_formula))
    for idx, top in enumerate(top_formulas[:3], start=1):
        if pinned_formula and top.id == pinned_formula.id:
            continue
        formula_lines.append(_format_formula_summary(f"TOP CATEGORY FORMULA #{idx}", top))
    formulas_block = "\n".join(formula_lines) if formula_lines else "- Use a clean 4-shot Hook / Demo / Label / CTA arc."

    labels_str = ", ".join(f'"{t}"' for t in product_lock.exact_label_text) or "(none detected)"
    duration_rule = (
        "CRITICAL: video_model is 'veo-lite'. Keep EVERY shot's script_vi concise (<= 20 Vietnamese words, <= 7.5 seconds spoken)."
        if video_model == "veo-lite"
        else "Target 4–5 shots (max 6), total 15–22 seconds spoken across all shots."
    )
    custom_rule = (
        "CUSTOM PRODUCT MODE: Strictly use ONLY the uploaded product info below. NEVER reuse product names, claims, or ingredients from any source video.\n"
        if custom_product_mode
        else ""
    )

    return (
        "Write a Vietnamese TikTok Affiliate storyboard script with 4–5 shots (strict max 6 shots).\n"
        f"{custom_rule}"
        "STRICT FACTUAL GROUNDING:\n"
        f"- Product name: {product_lock.product_name}\n"
        f"- Category: {product_lock.category}\n"
        f"- Exact visible label text: [{labels_str}]\n"
        f"- Visible geometry: {product_lock.geometry}\n"
        f"- Colors & materials: {product_lock.colors_materials}\n"
        f"- User note: {user_note.strip() or '(none)'}\n"
        "- Do NOT invent prices, discounts, medical claims, or unverified benefits.\n"
        "- Avoid TikTok Shop banned claims (no '100%', 'cam kết khỏi', 'trị dứt điểm', 'qua Zalo', fake scarcity, or competitor defamation).\n"
        "- Use soft, natural Vietnamese personal-experience phrasing suitable for off-camera voiceover.\n"
        f"- {duration_rule}\n\n"
        "REFERENCE FORMULAS:\n"
        f"{formulas_block}\n\n"
        "Return ONLY a single JSON object:\n"
        "{\n"
        '  "shots": [\n'
        "    {\n"
        '      "shot_index": 1,\n'
        '      "duration_sec": 4.0,\n'
        '      "beat_role": "Hook",\n'
        '      "camera_angle": "POV close-up handheld",\n'
        '      "label_visible": true,\n'
        '      "script_vi": "...",\n'
        '      "background_vi": "..."\n'
        "    }\n"
        "  ]\n"
        "}"
    )


def _demo_shots(product_lock: ProductLockSpec, user_note: str) -> list[ShotSpec]:
    name = (product_lock.product_name or "chai serum này").strip()
    label_hint = " ".join(product_lock.exact_label_text[:2]).strip()
    note_hint = user_note.strip()

    shot_3_script = (
        f"Nhãn in rõ {label_hint}, cầm gọn trong tay dễ mang theo."
        if label_hint
        else f"Nhãn {name} in rõ, kích thước gọn nhẹ tiện bỏ túi."
    )
    if note_hint and len(shot_3_script.split()) < 10:
        short_note = " ".join(note_hint.split()[:4]).rstrip(".,;")
        shot_3_script = f"{shot_3_script} {short_note}."

    raw = [
        (
            "Hook",
            "POV cận tay cầm chính diện",
            True,
            4.2,
            f"Tìm {name} nhỏ gọn dùng mỗi sáng? Xem nhanh em này nha.",
            "Bàn gỗ sáng cạnh cửa sổ nắng sớm, chừa thoáng vùng đáy",
        ),
        (
            "Texture",
            "Macro 45 độ trên mu bàn tay",
            False,
            4.8,
            "Dùng thử thấy kết cấu nhẹ, tán ra thấm nhanh, khá dễ chịu.",
            "Góc bàn đá travertine sáng tối giản, ánh sáng tự nhiên mềm",
        ),
        (
            "Label",
            "Chính diện ổn định rõ nhãn",
            True,
            4.6,
            shot_3_script,
            "Kệ gốm màu kem sạch nền, ánh sáng ban ngày đều",
        ),
        (
            "CTA",
            "Cận tay đặt cạnh cốc sứ tỷ lệ",
            True,
            4.4,
            "Bạn xem chi tiết thành phần và dung tích ở giỏ hàng nhé.",
            "Mặt bàn sáng cạnh cốc gốm trắng, nền mờ nhẹ tự nhiên",
        ),
    ]

    shots: list[ShotSpec] = []
    for idx, (role, angle, label_visible, dur, script_vi, bg) in enumerate(raw, start=1):
        safe_script = sanitize_text_deterministic(script_vi)
        est = estimate_vi_speech_duration_sec(safe_script)
        shots.append(
            ShotSpec(
                shot_index=idx,
                duration_sec=dur,
                estimated_duration_sec=est,
                beat_role=role,
                camera_angle=angle,
                label_visible=label_visible,
                script_vi=safe_script,
                background_vi=bg,
            )
        )
    return shots


async def _rewrite_violating_scripts_with_agy(
    shots: list[ShotSpec],
    agy: AgyClient,
    product_lock: ProductLockSpec,
    video_model: str,
) -> None:
    violating_payload: list[dict[str, Any]] = []
    for shot in shots:
        hits = check_text_policy(shot.script_vi)
        if hits:
            violating_payload.append(
                {
                    "shot_index": shot.shot_index,
                    "script_vi": shot.script_vi,
                    "violations": [
                        {
                            "category": h.category,
                            "matched_text": h.matched_text,
                            "replacement_vi": h.replacement_vi,
                        }
                        for h in hits
                    ],
                }
            )
    if not violating_payload:
        return

    max_len_hint = (
        "Keep every rewritten line <= 18 Vietnamese words."
        if video_model == "veo-lite"
        else "Keep every rewritten line concise and natural."
    )
    prompt = (
        "Rewrite ONLY the listed Vietnamese TikTok Affiliate script lines so they comply strictly "
        "with TikTok Shop Vietnam policies using soft personal-experience phrasing.\n"
        f"Product: {product_lock.product_name}. Visible labels: {product_lock.exact_label_text}.\n"
        f"{max_len_hint}\n"
        "Remove all absolute/medical claims, off-platform redirects, fake urgency, and defamation.\n"
        f"Lines to fix:\n{json.dumps(violating_payload, ensure_ascii=False)}\n\n"
        'Return ONLY JSON: {"shots": [{"shot_index": 1, "script_vi": "..."}]}'
    )
    try:
        resp = await agy.ask_json(prompt)
    except Exception:
        return

    rewritten_items = resp.get("shots") if isinstance(resp, dict) else None
    if not isinstance(rewritten_items, list):
        return
    by_index = {shot.shot_index: shot for shot in shots}
    for item in rewritten_items:
        if not isinstance(item, dict):
            continue
        try:
            idx = int(item.get("shot_index"))
        except (TypeError, ValueError):
            continue
        new_script = str(item.get("script_vi") or "").strip()
        if idx in by_index and new_script:
            by_index[idx].script_vi = new_script


def _enforce_policy_and_durations(shots: list[ShotSpec], video_model: str) -> list[ShotSpec]:
    final_shots: list[ShotSpec] = []
    for idx, shot in enumerate(shots[:MAX_SHOTS], start=1):
        # Deterministic safety net guarantees zero remaining policy violations.
        if check_text_policy(shot.script_vi):
            shot.script_vi = sanitize_text_deterministic(shot.script_vi)

        if video_model == "veo-lite":
            shot.script_vi = trim_vi_script_for_duration(
                shot.script_vi, max_sec=VEO_LITE_MAX_DURATION_SEC
            )
            est = estimate_vi_speech_duration_sec(shot.script_vi)
            shot.estimated_duration_sec = min(VEO_LITE_MAX_DURATION_SEC, est)
            raw_dur = float(shot.duration_sec or shot.estimated_duration_sec)
            shot.duration_sec = round(
                min(VEO_LITE_MAX_DURATION_SEC, max(OMNI_MIN_DURATION_SEC, min(raw_dur, max(est, 3.0)))),
                2,
            )
        else:
            est = estimate_vi_speech_duration_sec(shot.script_vi)
            shot.estimated_duration_sec = est
            raw_dur = float(shot.duration_sec or est)
            shot.duration_sec = round(
                max(OMNI_MIN_DURATION_SEC, min(OMNI_MAX_DURATION_SEC, max(raw_dur, min(est, OMNI_MAX_DURATION_SEC)))),
                2,
            )

        shot.shot_index = idx
        final_shots.append(shot)
    return final_shots


async def plan_script(
    product_lock: ProductLockSpec,
    source_formula: TrendFormula | None,
    pinned_formula: TrendFormula | None,
    top_formulas: list[TrendFormula],
    agy: AgyClient,
    video_model: str = "omni-1.2",
    user_note: str = "",
    custom_product_mode: bool = False,
    demo_mode: bool = False,
) -> list[ShotSpec]:
    """Plan 4–5 (max 6) grounded, TikTok-Shop-VN-compliant Vietnamese storyboard shots."""
    if demo_mode:
        shots = _demo_shots(product_lock, user_note)
        return _enforce_policy_and_durations(shots, video_model)

    prompt = _build_planner_prompt(
        product_lock=product_lock,
        source_formula=source_formula,
        pinned_formula=pinned_formula,
        top_formulas=top_formulas,
        video_model=video_model,
        user_note=user_note,
        custom_product_mode=custom_product_mode,
    )
    payload = await agy.ask_json(prompt)
    raw_shots = payload.get("shots") if isinstance(payload, dict) else None
    if not isinstance(raw_shots, list) or not raw_shots:
        raise ValueError("Script planner response did not contain any shots")

    shots: list[ShotSpec] = []
    for idx, item in enumerate(raw_shots[:MAX_SHOTS], start=1):
        if not isinstance(item, dict):
            continue
        raw_dur = item.get("duration_sec", item.get("duration", 4.0))
        try:
            dur = float(raw_dur)
        except (TypeError, ValueError):
            dur = 4.0
        shots.append(
            ShotSpec(
                shot_index=idx,
                duration_sec=dur,
                beat_role=str(item.get("beat_role") or f"Shot {idx}").strip(),
                camera_angle=str(item.get("camera_angle") or "POV close-up").strip(),
                label_visible=bool(item.get("label_visible", True)),
                script_vi=str(item.get("script_vi") or "").strip(),
                background_vi=str(item.get("background_vi") or "").strip(),
            )
        )

    if not shots:
        raise ValueError("Script planner produced zero valid shots")

    # Try one soft agy rewrite before deterministic policy sanitization.
    if any(check_text_policy(s.script_vi) for s in shots) and agy.is_available():
        await _rewrite_violating_scripts_with_agy(shots, agy, product_lock, video_model)

    return _enforce_policy_and_durations(shots, video_model)
