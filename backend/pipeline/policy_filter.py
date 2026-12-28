from __future__ import annotations

import re
from pathlib import Path
from typing import Any, Literal

import yaml
from pydantic import BaseModel

from backend.config import get_resource_root

DEFAULT_POLICY_PATH = (
    Path(__file__).resolve().parent.parent / "policies" / "tiktok_shop_vn.yaml"
)

_CACHE: dict[Path, tuple[int, list[dict[str, Any]]]] = {}
_MULTISPACE_RE = re.compile(r"\s{2,}")
_PUNCT_SPACE_RE = re.compile(r"\s+([,.;:!?])")
_DUP_PUNCT_RE = re.compile(r"([,;]){2,}")


class PolicyViolation(BaseModel):
    """A detected Vietnamese TikTok Shop policy violation in script or subtitle text."""

    rule_id: str
    category: str
    severity: Literal["hard", "warning"] = "hard"
    matched_text: str
    reason_vi: str = ""
    replacement_vi: str = ""


def _resolve_policy_path(policy_path: Path | None) -> Path:
    if policy_path is not None:
        return Path(policy_path).resolve()
    bundled = get_resource_root() / "backend" / "policies" / "tiktok_shop_vn.yaml"
    if bundled.is_file():
        return bundled
    return DEFAULT_POLICY_PATH


def load_policy_rules(policy_path: Path | None = None) -> list[dict[str, Any]]:
    """Load and cache TikTok Shop VN policy rules from YAML (invalidated on file mtime)."""
    resolved = _resolve_policy_path(policy_path)
    if not resolved.is_file():
        raise FileNotFoundError(f"Policy YAML file not found: {resolved}")
    mtime_ns = resolved.stat().st_mtime_ns
    cached = _CACHE.get(resolved)
    if cached is not None and cached[0] == mtime_ns:
        return cached[1]

    raw = yaml.safe_load(resolved.read_text(encoding="utf-8")) or {}
    rules_raw = raw.get("rules") or []
    rules: list[dict[str, Any]] = []
    for item in rules_raw:
        if not isinstance(item, dict):
            continue
        patterns = [str(p) for p in (item.get("patterns") or []) if str(p).strip()]
        compiled = [re.compile(p, re.IGNORECASE | re.UNICODE) for p in patterns]
        rules.append(
            {
                "id": str(item.get("id") or ""),
                "category": str(item.get("category") or "policy"),
                "severity": "warning" if item.get("severity") == "warning" else "hard",
                "patterns": patterns,
                "compiled": compiled,
                "phrases": [str(p) for p in (item.get("phrases") or []) if str(p).strip()],
                "reason_vi": str(item.get("reason_vi") or ""),
                "replacement_vi": str(item.get("replacement_vi") or ""),
            }
        )
    _CACHE[resolved] = (mtime_ns, rules)
    return rules


def check_text_policy(
    text: str, policy_path: Path | None = None
) -> list[PolicyViolation]:
    """Check Vietnamese text against TikTok Shop VN policy rules."""
    if not text or not text.strip():
        return []

    rules = load_policy_rules(policy_path)
    violations: list[PolicyViolation] = []
    seen: set[tuple[str, str]] = set()

    for rule in rules:
        for pattern in rule["compiled"]:
            for match in pattern.finditer(text):
                matched = match.group(0).strip()
                if not matched:
                    continue
                dedupe_key = (rule["category"], matched.casefold())
                if dedupe_key in seen:
                    continue
                seen.add(dedupe_key)
                violations.append(
                    PolicyViolation(
                        rule_id=rule["id"],
                        category=rule["category"],
                        severity=rule["severity"],
                        matched_text=matched,
                        reason_vi=rule["reason_vi"],
                        replacement_vi=rule["replacement_vi"],
                    )
                )
    return violations


def _cleanup_vi_text(text: str) -> str:
    cleaned = _DUP_PUNCT_RE.sub(r"\1", text)
    cleaned = _PUNCT_SPACE_RE.sub(r"\1", cleaned)
    cleaned = _MULTISPACE_RE.sub(" ", cleaned).strip()
    cleaned = re.sub(r"^[,;:\s]+", "", cleaned)
    return cleaned


def sanitize_text_deterministic(
    text: str, policy_path: Path | None = None
) -> str:
    """Deterministically rewrite banned Vietnamese policy phrases into soft safe copy."""
    if not text or not text.strip():
        return ""

    rules = load_policy_rules(policy_path)
    result = text

    # Collect longest matches first so compound phrases are replaced cleanly as a unit.
    for _ in range(3):
        spans: list[tuple[int, int, str]] = []
        for rule in rules:
            replacement = rule["replacement_vi"].strip() or "phù hợp trải nghiệm cá nhân"
            for pattern in rule["compiled"]:
                for match in pattern.finditer(result):
                    start, end = match.span()
                    if end > start:
                        spans.append((start, end, replacement))
        if not spans:
            break

        # Sort by descending match length, then earliest start; pick non-overlapping spans.
        spans.sort(key=lambda item: (-(item[1] - item[0]), item[0]))
        chosen: list[tuple[int, int, str]] = []
        for start, end, replacement in spans:
            if any(not (end <= cs or start >= ce) for cs, ce, _ in chosen):
                continue
            chosen.append((start, end, replacement))

        # Apply replacements from right to left to keep indices valid.
        chosen.sort(key=lambda item: item[0], reverse=True)
        for start, end, replacement in chosen:
            result = result[:start] + replacement + result[end:]
        result = _cleanup_vi_text(result)

    # Collapse duplicated identical replacement clauses produced by adjacent violations.
    for rule in rules:
        rep = rule["replacement_vi"].strip()
        if rep:
            dup_re = re.compile(
                rf"({re.escape(rep)})(?:\s*[,;]*\s*{re.escape(rep)})+",
                re.IGNORECASE | re.UNICODE,
            )
            result = dup_re.sub(rep, result)

    result = _cleanup_vi_text(result)
    # Remove awkward dangling timeframe fragments right after softened wording if present.
    if result and check_text_policy(result, policy_path):
        # Last-resort safeguard if a custom pattern still slipped through.
        for rule in rules:
            for pattern in rule["compiled"]:
                result = pattern.sub("", result)
        result = _cleanup_vi_text(result)
    return result
