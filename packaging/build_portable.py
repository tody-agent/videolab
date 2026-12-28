from __future__ import annotations

import argparse
import stat
import tomllib
import zipfile
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parent.parent

INSTALL_AND_START_COMMAND = """#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT_DIR"

export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

echo "============================================================"
echo "  VideoLab Studio — Cài đặt & Khởi chạy nhanh cho macOS"
echo "============================================================"
echo ""

# 1. Cài uv standalone nếu máy chưa có (uv sẽ tự tải Python 3.12 riêng)
if ! command -v uv >/dev/null 2>&1; then
  echo "==> Đang cài đặt uv (quản lý Python siêu nhanh, không cần Node.js)..."
  curl -LsSf https://astral.sh/uv/install.sh | sh
  export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
fi

# 2. Kiểm tra FFmpeg (tự cài qua Homebrew nếu có brew)
if ! command -v ffmpeg >/dev/null 2>&1 || ! command -v ffprobe >/dev/null 2>&1; then
  if command -v brew >/dev/null 2>&1; then
    echo "==> Đang cài đặt FFmpeg qua Homebrew..."
    brew install ffmpeg
  else
    echo ""
    echo "[LƯU Ý] Máy chưa cài FFmpeg (cần để ghép video 1080x1920)."
    echo "Hãy cài Homebrew rồi chạy: brew install ffmpeg"
    echo "(Bạn vẫn có thể mở app trước để xem giao diện.)"
    echo ""
  fi
fi

# 3. Tạo .venv Python 3.12 và cài thư viện backend
if [ ! -x "$ROOT_DIR/.venv/bin/python" ]; then
  echo "==> Đang chuẩn bị Python 3.12 trong .venv..."
  uv venv "$ROOT_DIR/.venv" --python 3.12
fi

echo "==> Đang cài đặt thư viện VideoLab backend..."
uv pip install --python "$ROOT_DIR/.venv/bin/python" --no-build-isolation -e "$ROOT_DIR" 2>/dev/null \
  || uv pip install --python "$ROOT_DIR/.venv/bin/python" -e "$ROOT_DIR"

echo ""
echo "==> Cài đặt hoàn tất! Đang mở VideoLab Studio..."
exec "$ROOT_DIR/Start VideoLab.command"
"""

START_COMMAND = """#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT_DIR"

export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

if [ ! -x "$ROOT_DIR/.venv/bin/python" ]; then
  echo "==> Chưa thấy môi trường .venv, tự động chạy bước cài đặt lần đầu..."
  exec "$ROOT_DIR/Install & Start VideoLab.command"
fi

PORT="${PORT:-8420}"
echo "============================================================"
echo "  VideoLab Studio đang chạy tại http://127.0.0.1:${PORT}"
echo "  (Giữ cửa sổ Terminal này mở trong khi sử dụng;"
echo "   bấm Ctrl+C để dừng ứng dụng.)"
echo "============================================================"
exec "$ROOT_DIR/.venv/bin/python" -m backend.launcher --host 127.0.0.1 --port "$PORT"
"""

START_BAT = """@echo off
setlocal
set "ROOT_DIR=%~dp0"
cd /d "%ROOT_DIR%"

if not exist "%ROOT_DIR%.venv\\Scripts\\python.exe" (
  echo ==> Chuan bi moi truong Python cho VideoLab Studio...
  where uv >nul 2>nul
  if %ERRORLEVEL% EQU 0 (
    uv venv .venv --python 3.12
    uv pip install --python .venv\\Scripts\\python.exe -e .
  ) else (
    python -m venv .venv
    .venv\\Scripts\\pip.exe install -e .
  )
)

set "PORT=8420"
echo ==> VideoLab Studio dang khoi dong tai http://127.0.0.1:%PORT%
".venv\\Scripts\\python.exe" -m backend.launcher --host 127.0.0.1 --port %PORT%
"""

GUIDE_MACOS_VI = """VideoLab Studio — Hướng dẫn dùng thử nhanh trên macOS (Apple Silicon M1–M4 & Intel)
====================================================================================

Gói Portable này ĐÃ BUILD SẴN giao diện (frontend/dist) — bạn KHÔNG cần cài Node.js hay pnpm.

CÁCH CHẠY TRONG 3 BƯỚC:
1. Giải nén thư mục `VideoLab-Studio` ra Desktop hoặc thư mục Documents của bạn.
2. Lần đầu mở (do file tải từ Internet chưa ký chứng chỉ Apple Developer):
   - Cách A (chuột phải): Chuột phải vào `Install & Start VideoLab.command` -> chọn `Open` -> bấm `Open`.
   - Cách B (Terminal — nếu macOS báo chặn bảo mật):
     Mở Terminal, chạy 1 dòng để gỡ cờ cách ly thư mục vừa giải nén:
       xattr -cr ~/Downloads/VideoLab-Studio
     Sau đó nhấp đúp `Install & Start VideoLab.command`.
3. Trình cài sẽ tự chuẩn bị `uv` + Python 3.12 + thư viện backend, rồi tự mở cửa sổ VideoLab Studio!
   - Những lần sau, chỉ cần nhấp đúp `Start VideoLab.command`.

CHẠY THỬ NGAY KHÔNG TỐN CREDIT:
- Chọn chế độ `Demo nhanh` ở Bước 1, dán bất kỳ link TikTok nào rồi bấm `Tạo video ngay`.

CHẠY TẠO VIDEO AI THẬT (Google Flow + Antigravity CLI):
- Cài FFmpeg (nếu chưa có):   brew install ffmpeg
- Cài & đăng nhập gflow-cli:   uv tool install 'gflow-cli[tts,chain]'
                               gflow auth login --browser chrome
- Kiểm tra agy CLI:            agy --version
- Vào tab `Kết nối & Tín dụng` trong ứng dụng để kiểm tra trạng thái màu xanh.
"""

SKIP_PARTS = {
    "__pycache__",
    ".pytest_cache",
    "data",
    ".DS_Store",
}


def read_project_version(root_dir: Path = ROOT_DIR) -> str:
    pyproject = root_dir / "pyproject.toml"
    data = tomllib.loads(pyproject.read_text(encoding="utf-8"))
    return str(data.get("project", {}).get("version") or "0.1.0")


def _write_zip_text(zf: zipfile.ZipFile, arcname: str, content: str, executable: bool = False) -> None:
    info = zipfile.ZipInfo(arcname)
    info.compress_type = zipfile.ZIP_DEFLATED
    mode = (stat.S_IFREG | 0o755) if executable else (stat.S_IFREG | 0o644)
    info.external_attr = mode << 16
    zf.writestr(info, content.encode("utf-8"))


def _add_tree(zf: zipfile.ZipFile, src_dir: Path, arc_prefix: str) -> int:
    count = 0
    for path in sorted(src_dir.rglob("*")):
        rel = path.relative_to(src_dir)
        if any(part in SKIP_PARTS for part in rel.parts):
            continue
        if path.suffix in {".pyc", ".pyo", ".db", ".db-shm", ".db-wal"}:
            continue
        if path.is_file():
            arcname = f"{arc_prefix}/{rel.as_posix()}"
            info = zipfile.ZipInfo(arcname)
            info.compress_type = zipfile.ZIP_DEFLATED
            file_mode = 0o755 if path.suffix == ".sh" else 0o644
            info.external_attr = (stat.S_IFREG | file_mode) << 16
            zf.writestr(info, path.read_bytes())
            count += 1
    return count


def build_portable_zip(
    root_dir: Path = ROOT_DIR,
    out_dir: Path | None = None,
    version: str | None = None,
) -> Path:
    """Package a self-contained macOS/cross-platform 1-click portable .zip with prebuilt UI."""
    ver = version or read_project_version(root_dir)
    frontend_dist = root_dir / "frontend" / "dist"
    if not (frontend_dist / "index.html").is_file():
        raise FileNotFoundError(
            f"Missing built frontend at {frontend_dist}. Run `pnpm --dir frontend build` first."
        )

    target_dir = (out_dir or (root_dir / "dist")).resolve()
    target_dir.mkdir(parents=True, exist_ok=True)
    zip_path = target_dir / f"VideoLab-Studio-v{ver}-macOS-portable.zip"
    top = "VideoLab-Studio"

    with zipfile.ZipFile(zip_path, mode="w", compression=zipfile.ZIP_DEFLATED) as zf:
        _add_tree(zf, root_dir / "backend", f"{top}/backend")
        _add_tree(zf, frontend_dist, f"{top}/frontend/dist")
        _add_tree(zf, root_dir / "scripts", f"{top}/scripts")

        for filename in ("pyproject.toml", "README.md"):
            src = root_dir / filename
            if src.is_file():
                _write_zip_text(zf, f"{top}/{filename}", src.read_text(encoding="utf-8"))

        _write_zip_text(
            zf,
            f"{top}/Install & Start VideoLab.command",
            INSTALL_AND_START_COMMAND,
            executable=True,
        )
        _write_zip_text(
            zf,
            f"{top}/Start VideoLab.command",
            START_COMMAND,
            executable=True,
        )
        _write_zip_text(
            zf,
            f"{top}/Start VideoLab.bat",
            START_BAT.replace("\n", "\r\n"),
            executable=False,
        )
        _write_zip_text(
            zf,
            f"{top}/HUONG_DAN_CAI_DAT_MACOS.txt",
            GUIDE_MACOS_VI,
            executable=False,
        )

    return zip_path


def main() -> int:
    parser = argparse.ArgumentParser(description="Build VideoLab Studio portable installer zip")
    parser.add_argument("--out-dir", type=Path, default=ROOT_DIR / "dist")
    parser.add_argument("--version", default=None)
    args = parser.parse_args()
    zip_path = build_portable_zip(ROOT_DIR, out_dir=args.out_dir, version=args.version)
    print(f"Built portable bundle: {zip_path} ({zip_path.stat().st_size:,} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
