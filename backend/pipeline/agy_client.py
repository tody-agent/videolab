from __future__ import annotations

import asyncio
import hashlib
import inspect
import json
import os
import re
import shutil
import subprocess
import tempfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

_AUTH_ERROR_PATTERNS = (
    "not eligible",
    "accounts.google.com",
    "sign in",
    "log in",
    "login required",
    "auth required",
    "not authenticated",
    "authentication failed",
    "authentication required",
    "re-authenticate",
    "unauthorized",
    "unauthenticated",
)

_ENVELOPE_KEYS = frozenset(
    {
        "response",
        "result",
        "text",
        "output",
        "content",
        "status",
        "subtype",
        "session_id",
        "conversation_id",
        "duration_ms",
        "usage",
        "stats",
        "type",
        "model",
        "metadata",
        "is_error",
        "num_turns",
        "total_cost_usd",
    }
)

_ENVELOPE_TEXT_FIELDS = ("response", "result", "output", "content", "text")

_FENCED_JSON_RE = re.compile(r"```(?:json)?\s*(.*?)\s*```", re.DOTALL | re.IGNORECASE)
_SAFE_STEM_RE = re.compile(r"[^A-Za-z0-9._-]+")


class AgyError(RuntimeError):
    """Error raised when invoking the agy CLI or parsing its JSON output."""

    def __init__(self, message: str, *, signed_out: bool = False) -> None:
        super().__init__(message)
        self.signed_out = signed_out


def _is_auth_error(text: str) -> bool:
    lowered = text.lower()
    return any(pattern in lowered for pattern in _AUTH_ERROR_PATTERNS)


def _try_parse_dict(text: str) -> dict[str, Any] | None:
    try:
        parsed = json.loads(text)
    except json.JSONDecodeError:
        return None
    return parsed if isinstance(parsed, dict) else None


def _extract_from_text(text: str) -> dict[str, Any] | None:
    stripped = text.strip()
    if not stripped:
        return None

    direct = _try_parse_dict(stripped)
    if direct is not None:
        return direct

    for match in _FENCED_JSON_RE.finditer(stripped):
        candidate = _try_parse_dict(match.group(1).strip())
        if candidate is not None:
            return candidate

    decoder = json.JSONDecoder()
    pos = 0
    while True:
        brace = stripped.find("{", pos)
        if brace == -1:
            break
        try:
            obj, _ = decoder.raw_decode(stripped, brace)
        except json.JSONDecodeError:
            pos = brace + 1
            continue
        if isinstance(obj, dict):
            return obj
        pos = brace + 1

    return None


def extract_json_object(raw: str) -> dict[str, Any]:
    """Extract a JSON object from raw agy CLI stdout or wrapped LLM text."""
    if not isinstance(raw, str) or not raw.strip():
        raise AgyError("Empty response from agy CLI")

    direct = _try_parse_dict(raw.strip())
    if direct is not None:
        if direct.get("is_error") is True:
            msg = ""
            for field in ("result", "error", "message"):
                val = direct.get(field)
                if isinstance(val, str) and val.strip():
                    msg = val.strip()
                    break
            msg = msg or "agy CLI returned is_error=true"
            raise AgyError(msg[:400], signed_out=_is_auth_error(msg))
        if set(direct.keys()).issubset(_ENVELOPE_KEYS):
            for field in _ENVELOPE_TEXT_FIELDS:
                inner = direct.get(field)
                if isinstance(inner, str):
                    unwrapped = _extract_from_text(inner)
                    if unwrapped is not None:
                        return unwrapped
        return direct

    extracted = _extract_from_text(raw)
    if extracted is not None:
        return extracted

    snippet = raw.strip().replace("\n", " ")[:240]
    raise AgyError(f"Could not extract JSON object from agy response: {snippet}")


def _sanitize_staged_filename(index: int, src: Path) -> str:
    stem = _SAFE_STEM_RE.sub("_", src.stem).strip("._") or "media"
    suffix = _SAFE_STEM_RE.sub("", src.suffix.lower())
    if len(suffix) > 10:
        suffix = suffix[:10]
    return f"media_{index:02d}_{stem}{suffix}"


def _read_cache(cache_file: Path) -> dict[str, Any] | None:
    if not cache_file.is_file():
        return None
    try:
        data = json.loads(cache_file.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    return data if isinstance(data, dict) else None


def _write_cache(cache_file: Path, payload: dict[str, Any]) -> None:
    cache_file.parent.mkdir(parents=True, exist_ok=True)
    serialized = json.dumps(payload, ensure_ascii=False, indent=2)
    fd, tmp_name = tempfile.mkstemp(
        prefix=".agy_cache_", suffix=".tmp", dir=str(cache_file.parent)
    )
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(serialized)
        os.replace(tmp_name, cache_file)
    except Exception:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


class AgyClient:
    """Async subprocess wrapper around the agy CLI with SHA-1 caching and media staging."""

    def __init__(
        self,
        cache_dir: Path | None = None,
        model: str = "",
        timeout_sec: int = 300,
        max_concurrency: int = 2,
        runner: Callable[..., Any] | None = None,
        responder: Callable[..., Any] | None = None,
        bin_name: str = "agy",
    ) -> None:
        self.cache_dir = Path(cache_dir) if cache_dir is not None else None
        self.model = model
        self.timeout_sec = int(timeout_sec)
        self.max_concurrency = max(1, int(max_concurrency))
        self.runner = runner
        self.responder = responder
        self.bin_name = bin_name
        self._semaphore = asyncio.Semaphore(self.max_concurrency)

    def is_available(self) -> bool:
        """Return True if a responder, custom runner, or agy binary is available."""
        if self.responder is not None or self.runner is not None:
            return True
        return shutil.which(self.bin_name) is not None

    def _compute_cache_key(
        self, prompt: str, media: list[tuple[Path, str]]
    ) -> str:
        hasher = hashlib.sha1()
        hasher.update(prompt.encode("utf-8"))
        hasher.update(b"\0")
        hasher.update(self.model.strip().encode("utf-8"))
        hasher.update(b"\0")
        for media_path, label in media:
            hasher.update(label.encode("utf-8"))
            hasher.update(b"\0")
            with media_path.open("rb") as handle:
                while True:
                    chunk = handle.read(65536)
                    if not chunk:
                        break
                    hasher.update(chunk)
            hasher.update(b"\0")
        return hasher.hexdigest()

    def _build_cmd(self, ask: str) -> list[str]:
        executable = (
            self.bin_name
            if self.runner is not None
            else (shutil.which(self.bin_name) or self.bin_name)
        )
        cmd = [
            executable,
            "-p",
            ask,
            "--output-format",
            "json",
            "--sandbox",
            "--print-timeout",
            f"{self.timeout_sec}s",
        ]
        model = self.model.strip()
        if model:
            cmd.extend(["--model", model])
        return cmd

    async def _invoke_runner(
        self, cmd: list[str], cwd: Path
    ) -> subprocess.CompletedProcess[str]:
        timeout = max(1, self.timeout_sec) + 30
        if self.runner is None:
            if shutil.which(self.bin_name) is None:
                raise AgyError(
                    "agy CLI is not installed or not on PATH",
                    signed_out=False,
                )
            result = await asyncio.to_thread(
                subprocess.run,
                cmd,
                cwd=cwd,
                capture_output=True,
                text=True,
                timeout=timeout,
            )
            return result

        if inspect.iscoroutinefunction(self.runner):
            result = await self.runner(
                cmd,
                cwd=cwd,
                capture_output=True,
                text=True,
                timeout=timeout,
            )
        else:
            result = await asyncio.to_thread(
                self.runner,
                cmd,
                cwd=cwd,
                capture_output=True,
                text=True,
                timeout=timeout,
            )
            if inspect.isawaitable(result):
                result = await result

        if not all(hasattr(result, attr) for attr in ("returncode", "stdout", "stderr")):
            raise AgyError("Custom agy runner must return a CompletedProcess-like object")
        return result

    async def _call_responder(
        self, prompt: str, media: list[tuple[Path, str]]
    ) -> dict[str, Any]:
        assert self.responder is not None
        if inspect.iscoroutinefunction(self.responder):
            raw = await self.responder(prompt, media)
        else:
            raw = await asyncio.to_thread(self.responder, prompt, media)
            if inspect.isawaitable(raw):
                raw = await raw
        if isinstance(raw, dict):
            return raw
        if isinstance(raw, str):
            return extract_json_object(raw)
        raise AgyError(f"Unsupported responder return type: {type(raw).__name__}")

    async def ask_json(
        self,
        prompt: str,
        media: list[tuple[Path, str]] | None = None,
    ) -> dict[str, Any]:
        """Send a prompt (plus optional local media staged in a temp dir) and parse JSON."""
        media_items: list[tuple[Path, str]] = []
        for path, label in media or []:
            media_path = Path(path)
            if not media_path.is_file():
                raise AgyError(f"Media file does not exist: {media_path}")
            media_items.append((media_path, label))

        cache_file: Path | None = None
        if self.cache_dir is not None:
            digest = await asyncio.to_thread(
                self._compute_cache_key, prompt, media_items
            )
            cache_file = self.cache_dir / f"{digest}.json"
            cached = await asyncio.to_thread(_read_cache, cache_file)
            if cached is not None:
                return cached

        async with self._semaphore:
            if cache_file is not None:
                cached = await asyncio.to_thread(_read_cache, cache_file)
                if cached is not None:
                    return cached

            if self.responder is not None:
                parsed = await self._call_responder(prompt, media_items)
            else:
                parsed = await self._run_with_staging(prompt, media_items)

            if cache_file is not None:
                await asyncio.to_thread(_write_cache, cache_file, parsed)
            return parsed

    async def _run_with_staging(
        self,
        prompt: str,
        media_items: list[tuple[Path, str]],
    ) -> dict[str, Any]:
        with tempfile.TemporaryDirectory(prefix="videolab_agy_") as tmp:
            tmp_dir = Path(tmp)
            if media_items:
                staged_lines: list[str] = []
                for idx, (src_path, label) in enumerate(media_items, start=1):
                    safe_name = _sanitize_staged_filename(idx, src_path)
                    await asyncio.to_thread(shutil.copy2, src_path, tmp_dir / safe_name)
                    staged_lines.append(
                        f"- {label}: `{safe_name}` (open using read_file)"
                    )
                ask = (
                    "Inspect the following local media files in the current directory "
                    "using read_file before answering:\n"
                    + "\n".join(staged_lines)
                    + "\n\n"
                    + prompt
                )
            else:
                ask = prompt

            cmd = self._build_cmd(ask)

            # Spec §5.6: retry at most once on transient timeout; never retry auth errors.
            last_timeout: subprocess.TimeoutExpired | None = None
            result: subprocess.CompletedProcess[str] | None = None
            for attempt in range(2):
                try:
                    result = await self._invoke_runner(cmd, cwd=tmp_dir)
                    break
                except subprocess.TimeoutExpired as exc:
                    last_timeout = exc
                    if attempt == 1:
                        raise AgyError(
                            f"agy CLI timed out after {self.timeout_sec}s (retried once)"
                        ) from exc

            if result is None:
                raise AgyError("agy CLI did not return a result") from last_timeout

            stdout = result.stdout or ""
            stderr = result.stderr or ""
            if result.returncode != 0:
                combined = f"{stderr}\n{stdout}".strip()
                signed_out = _is_auth_error(combined)
                detail = combined[:400] or f"exit code {result.returncode}"
                raise AgyError(
                    f"agy CLI failed (exit {result.returncode}): {detail}",
                    signed_out=signed_out,
                )

            return extract_json_object(stdout)
