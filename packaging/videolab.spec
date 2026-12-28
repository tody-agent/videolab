# -*- mode: python ; coding: utf-8 -*-
from __future__ import annotations

import platform
import tomllib
from pathlib import Path

from PyInstaller.utils.hooks import collect_data_files, collect_submodules

ROOT_DIR = Path(SPECPATH).resolve().parent
APP_VERSION = str(
    tomllib.loads((ROOT_DIR / "pyproject.toml").read_text(encoding="utf-8"))
    .get("project", {})
    .get("version")
    or "0.1.0"
)
FRONTEND_DIST = ROOT_DIR / "frontend" / "dist"
POLICY_YAML = ROOT_DIR / "backend" / "policies" / "tiktok_shop_vn.yaml"
ASSETS_DIR = ROOT_DIR / "packaging" / "assets"

if not (FRONTEND_DIST / "index.html").is_file():
    raise SystemExit(f"Missing frontend build at {FRONTEND_DIST}. Run `pnpm --dir frontend build` first.")

datas = [
    (str(FRONTEND_DIST), "frontend/dist"),
    (str(POLICY_YAML), "backend/policies"),
]
datas += collect_data_files("certifi")

hiddenimports = [
    "uvicorn.logging",
    "uvicorn.loops",
    "uvicorn.loops.auto",
    "uvicorn.protocols",
    "uvicorn.protocols.http",
    "uvicorn.protocols.http.auto",
    "uvicorn.protocols.http.h11_impl",
    "uvicorn.protocols.http.httptools_impl",
    "uvicorn.protocols.websockets",
    "uvicorn.protocols.websockets.auto",
    "uvicorn.lifespan",
    "uvicorn.lifespan.on",
    "uvicorn.lifespan.off",
    "multipart",
    "python_multipart",
    "edge_tts",
    "yt_dlp",
    "PIL",
    "yaml",
    "httpx",
    "anyio",
    "anyio._backends._asyncio",
    "pydantic",
]
hiddenimports += collect_submodules("backend")

system = platform.system()
icon_file = None
if system == "Darwin" and (ASSETS_DIR / "icon.icns").is_file():
    icon_file = str(ASSETS_DIR / "icon.icns")
elif system == "Windows" and (ASSETS_DIR / "icon.ico").is_file():
    icon_file = str(ASSETS_DIR / "icon.ico")

a = Analysis(
    [str(ROOT_DIR / "backend" / "launcher.py")],
    pathex=[str(ROOT_DIR)],
    binaries=[],
    datas=datas,
    hiddenimports=hiddenimports,
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=["tkinter", "pytest", "_pytest"],
    noarchive=False,
    optimize=0,
)

pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name="VideoLabStudio",
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=False,
    console=False,
    disable_windowed_traceback=False,
    argv_emulation=False,
    icon=icon_file,
)

coll = COLLECT(
    exe,
    a.binaries,
    a.datas,
    strip=False,
    upx=False,
    upx_exclude=[],
    name="VideoLabStudio",
)

if system == "Darwin":
    app = BUNDLE(
        coll,
        name="VideoLab Studio.app",
        icon=icon_file,
        bundle_identifier="com.todyagent.videolab",
        version=APP_VERSION,
        info_plist={
            "CFBundleDisplayName": "VideoLab Studio",
            "CFBundleName": "VideoLab Studio",
            "CFBundleShortVersionString": APP_VERSION,
            "CFBundleVersion": APP_VERSION,
            "NSHighResolutionCapable": True,
            "LSMinimumSystemVersion": "13.0",
        },
    )
