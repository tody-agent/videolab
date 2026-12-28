from __future__ import annotations

import argparse
import os
import shutil
import stat
import subprocess
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parent.parent
SKIP_PARTS = {"__pycache__", ".pytest_cache", "data", ".DS_Store"}


def read_project_version(root_dir: Path = ROOT_DIR) -> str:
    data = tomllib.loads((root_dir / "pyproject.toml").read_text(encoding="utf-8"))
    return str(data.get("project", {}).get("version") or "0.1.0")


INFO_PLIST_TEMPLATE = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>vi</string>
  <key>CFBundleDisplayName</key>
  <string>VideoLab Studio</string>
  <key>CFBundleExecutable</key>
  <string>VideoLabStudio</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>com.todyagent.videolab</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>VideoLab Studio</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>{version}</string>
  <key>CFBundleVersion</key>
  <string>{version}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
"""

BOOTSTRAP_SH = """#!/usr/bin/env bash
set -euo pipefail

APP_RESOURCES="$1"
DATA_DIR="$HOME/Library/Application Support/VideoLab Studio"
VENV_DIR="$DATA_DIR/.venv"
STAMP_FILE="$DATA_DIR/.installed_version"
APP_VERSION="__APP_VERSION__"

mkdir -p "$DATA_DIR"
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

echo "============================================================"
echo "  VideoLab Studio v${APP_VERSION} — Cài đặt lần đầu trên macOS"
echo "============================================================"
echo ""

if ! command -v uv >/dev/null 2>&1; then
  echo "==> Đang tải uv (tự quản lý Python 3.12 riêng cho máy Mac của bạn)..."
  curl -LsSf https://astral.sh/uv/install.sh | sh
  export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
fi

if ! command -v ffmpeg >/dev/null 2>&1 || ! command -v ffprobe >/dev/null 2>&1; then
  if command -v brew >/dev/null 2>&1; then
    echo "==> Đang cài FFmpeg qua Homebrew..."
    brew install ffmpeg || true
  else
    echo "[LƯU Ý] Chưa có FFmpeg. Sau khi mở app bạn nên cài qua: brew install ffmpeg"
  fi
fi

if [ ! -x "$VENV_DIR/bin/python" ]; then
  echo "==> Đang chuẩn bị Python 3.12 (tự chọn đúng bản Apple Silicon / Intel)..."
  uv venv "$VENV_DIR" --python 3.12
fi

echo "==> Đang cài thư viện VideoLab backend vào Application Support..."
uv pip install --python "$VENV_DIR/bin/python" \
  fastapi "uvicorn[standard]" "pydantic>=2.0" httpx pyyaml pillow python-multipart edge-tts yt-dlp

echo "$APP_VERSION" > "$STAMP_FILE"

echo ""
echo "==> Cài đặt hoàn tất! Đang mở cửa sổ VideoLab Studio..."
export VIDEOLAB_RESOURCE_ROOT="$APP_RESOURCES"
export VIDEOLAB_DATA_DIR="$DATA_DIR"
export PYTHONPATH="$APP_RESOURCES"
nohup "$VENV_DIR/bin/python" -m backend.launcher --host 127.0.0.1 --port 8420 \
  >"$DATA_DIR/launcher.stdout.log" 2>&1 </dev/null &
sleep 1
echo "==> Bạn có thể đóng cửa sổ Terminal này sau khi giao diện VideoLab mở lên."
"""

MACOS_EXECUTABLE = """#!/usr/bin/env bash
set -euo pipefail

BIN_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_RESOURCES="$(cd "$BIN_DIR/../Resources/app" && pwd)"
BOOTSTRAP="$BIN_DIR/../Resources/bootstrap.sh"
DATA_DIR="$HOME/Library/Application Support/VideoLab Studio"
VENV_PY="$DATA_DIR/.venv/bin/python"
STAMP_FILE="$DATA_DIR/.installed_version"
APP_VERSION="__APP_VERSION__"

mkdir -p "$DATA_DIR"
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

NEEDS_SETUP=0
if [ ! -x "$VENV_PY" ]; then
  NEEDS_SETUP=1
elif [ ! -f "$STAMP_FILE" ] || [ "$(cat "$STAMP_FILE" 2>/dev/null || true)" != "$APP_VERSION" ]; then
  NEEDS_SETUP=1
fi

if [ "$NEEDS_SETUP" -eq 1 ]; then
  # Open Terminal to show live first-time setup progress cleanly
  RUNNER="$DATA_DIR/first_run_setup.command"
  {
    printf '%s\n' '#!/usr/bin/env bash'
    printf 'exec /bin/bash %q %q\n' "$BOOTSTRAP" "$APP_RESOURCES"
  } > "$RUNNER"
  chmod +x "$RUNNER"
  if command -v open >/dev/null 2>&1; then
    open -a Terminal "$RUNNER"
  else
    exec /bin/bash "$BOOTSTRAP" "$APP_RESOURCES"
  fi
  exit 0
fi

export VIDEOLAB_RESOURCE_ROOT="$APP_RESOURCES"
export VIDEOLAB_DATA_DIR="$DATA_DIR"
export PYTHONPATH="$APP_RESOURCES"

exec "$VENV_PY" -m backend.launcher --host 127.0.0.1 --port 8420
"""


def _copy_tree_clean(src: Path, dst: Path) -> None:
    for path in sorted(src.rglob("*")):
        rel = path.relative_to(src)
        if any(part in SKIP_PARTS for part in rel.parts):
            continue
        if path.suffix in {".pyc", ".pyo", ".db", ".db-shm", ".db-wal"}:
            continue
        if path.is_file():
            target = dst / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, target)


def build_macos_app_bundle(
    stage_dir: Path,
    root_dir: Path = ROOT_DIR,
    version: str | None = None,
) -> Path:
    """Create a universal macOS VideoLab Studio.app bundle (Apple Silicon + Intel)."""
    ver = version or read_project_version(root_dir)
    frontend_dist = root_dir / "frontend" / "dist"
    if not (frontend_dist / "index.html").is_file():
        raise FileNotFoundError(
            f"Missing built frontend at {frontend_dist}. Run `pnpm --dir frontend build` first."
        )

    icns_path = root_dir / "packaging" / "assets" / "icon.icns"
    if not icns_path.is_file():
        import importlib.util

        spec = importlib.util.spec_from_file_location(
            "videolab_gen_icons", root_dir / "packaging" / "generate_icons.py"
        )
        assert spec is not None and spec.loader is not None
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        mod.generate_all_icons(root_dir / "packaging" / "assets")

    app_bundle = stage_dir / "VideoLab Studio.app"
    contents = app_bundle / "Contents"
    macos_dir = contents / "MacOS"
    resources = contents / "Resources"
    app_res = resources / "app"

    macos_dir.mkdir(parents=True, exist_ok=True)
    app_res.mkdir(parents=True, exist_ok=True)

    (contents / "Info.plist").write_text(
        INFO_PLIST_TEMPLATE.format(version=ver), encoding="utf-8"
    )
    shutil.copy2(icns_path, resources / "icon.icns")

    _copy_tree_clean(root_dir / "backend", app_res / "backend")
    _copy_tree_clean(frontend_dist, app_res / "frontend" / "dist")
    for fname in ("pyproject.toml", "README.md"):
        src = root_dir / fname
        if src.is_file():
            shutil.copy2(src, app_res / fname)

    bootstrap_path = resources / "bootstrap.sh"
    bootstrap_path.write_text(
        BOOTSTRAP_SH.replace("__APP_VERSION__", ver), encoding="utf-8"
    )
    bootstrap_path.chmod(0o755)

    exe_path = macos_dir / "VideoLabStudio"
    exe_path.write_text(
        MACOS_EXECUTABLE.replace("__APP_VERSION__", ver), encoding="utf-8"
    )
    exe_path.chmod(0o755)

    return app_bundle


def _zip_app_bundle(app_bundle: Path, zip_out: Path) -> Path:
    parent = app_bundle.parent
    with zipfile.ZipFile(zip_out, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for path in sorted(app_bundle.rglob("*")):
            if not path.is_file():
                continue
            arcname = path.relative_to(parent).as_posix()
            info = zipfile.ZipInfo(arcname)
            info.compress_type = zipfile.ZIP_DEFLATED
            mode = path.stat().st_mode & 0o777
            info.external_attr = (stat.S_IFREG | mode) << 16
            zf.writestr(info, path.read_bytes())
    return zip_out


def build_macos_universal_artifacts(
    root_dir: Path = ROOT_DIR,
    out_dir: Path | None = None,
    version: str | None = None,
) -> dict[str, Path]:
    """Build both VideoLab-Studio-v<ver>-macOS-Universal-App.zip and .dmg on Linux or macOS."""
    ver = version or read_project_version(root_dir)
    target_dir = (out_dir or (root_dir / "dist")).resolve()
    target_dir.mkdir(parents=True, exist_ok=True)

    results: dict[str, Path] = {}
    with tempfile.TemporaryDirectory(prefix="videolab-macos-stage-") as tmp:
        stage = Path(tmp)
        app_bundle = build_macos_app_bundle(stage, root_dir=root_dir, version=ver)

        zip_out = target_dir / f"VideoLab-Studio-v{ver}-macOS-Universal-App.zip"
        _zip_app_bundle(app_bundle, zip_out)
        results["app_zip"] = zip_out

        # Add /Applications symlink for drag-and-drop DMG installer
        os.symlink("/Applications", stage / "Applications")

        dmg_out = target_dir / f"VideoLab-Studio-v{ver}-macOS-Universal.dmg"
        if dmg_out.exists():
            dmg_out.unlink()

        hdiutil = shutil.which("hdiutil")
        genisoimage = shutil.which("genisoimage") or shutil.which("mkisofs")
        if hdiutil:
            subprocess.run(
                [
                    hdiutil,
                    "create",
                    "-volname",
                    "VideoLab Studio",
                    "-srcfolder",
                    str(stage),
                    "-ov",
                    "-format",
                    "UDZO",
                    str(dmg_out),
                ],
                check=True,
            )
            results["dmg"] = dmg_out
        elif genisoimage:
            subprocess.run(
                [
                    genisoimage,
                    "-V",
                    "VideoLab Studio",
                    "-R",
                    "-J",
                    "-joliet-long",
                    "-o",
                    str(dmg_out),
                    str(stage),
                ],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
            )
            results["dmg"] = dmg_out
        else:
            raise RuntimeError("Neither hdiutil nor genisoimage/mkisofs is installed to build .dmg")

    return results


def main() -> int:
    parser = argparse.ArgumentParser(description="Build universal macOS .app.zip and .dmg")
    parser.add_argument("--out-dir", type=Path, default=ROOT_DIR / "dist")
    parser.add_argument("--version", default=None)
    args = parser.parse_args()
    artifacts = build_macos_universal_artifacts(ROOT_DIR, out_dir=args.out_dir, version=args.version)
    for kind, path in artifacts.items():
        print(f"Built macOS {kind}: {path} ({path.stat().st_size:,} bytes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
