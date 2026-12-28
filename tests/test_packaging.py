from __future__ import annotations

import importlib.util
import os
import stat
import sys
import zipfile
from pathlib import Path

import pytest

from backend.config import augment_runtime_path, get_default_user_data_dir, load_config
from backend.launcher import pick_port, run_self_check
from backend.pipeline.policy_filter import load_policy_rules

ROOT_DIR = Path(__file__).resolve().parent.parent


def _load_script_module(name: str, rel_path: str):
    spec = importlib.util.spec_from_file_location(name, ROOT_DIR / rel_path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


build_portable_zip = _load_script_module(
    "videolab_build_portable", "packaging/build_portable.py"
).build_portable_zip
generate_all_icons = _load_script_module(
    "videolab_generate_icons", "packaging/generate_icons.py"
).generate_all_icons


def test_load_config_respects_frozen_meipass_and_env_data_dir(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    bundle_dir = tmp_path / "meipass_bundle"
    (bundle_dir / "frontend" / "dist").mkdir(parents=True)
    (bundle_dir / "backend" / "policies").mkdir(parents=True)
    custom_data = tmp_path / "user_data"

    monkeypatch.setattr(sys, "frozen", True, raising=False)
    monkeypatch.setattr(sys, "_MEIPASS", str(bundle_dir), raising=False)
    monkeypatch.setenv("VIDEOLAB_DATA_DIR", str(custom_data))

    cfg = load_config()
    assert cfg.repo_root == bundle_dir.resolve()
    assert cfg.frontend_dist_dir == (bundle_dir / "frontend" / "dist").resolve()
    assert cfg.data_dir == custom_data.resolve()
    assert cfg.db_path == (custom_data / "videolab.db").resolve()

    monkeypatch.delenv("VIDEOLAB_DATA_DIR", raising=False)
    cfg_default = load_config()
    assert cfg_default.data_dir == get_default_user_data_dir().resolve()


def test_policy_filter_loads_from_frozen_meipass(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    bundle_dir = tmp_path / "frozen_policy"
    policy_dir = bundle_dir / "backend" / "policies"
    policy_dir.mkdir(parents=True)
    src_yaml = Path(__file__).resolve().parent.parent / "backend" / "policies" / "tiktok_shop_vn.yaml"
    (policy_dir / "tiktok_shop_vn.yaml").write_text(src_yaml.read_text(encoding="utf-8"), encoding="utf-8")

    monkeypatch.setattr(sys, "frozen", True, raising=False)
    monkeypatch.setattr(sys, "_MEIPASS", str(bundle_dir), raising=False)

    rules = load_policy_rules()
    assert len(rules) >= 5


def test_augment_runtime_path_adds_frozen_bin_dir(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    bundle_dir = tmp_path / "bundle"
    bin_dir = bundle_dir / "bin"
    bin_dir.mkdir(parents=True)
    monkeypatch.setattr(sys, "frozen", True, raising=False)
    monkeypatch.setattr(sys, "_MEIPASS", str(bundle_dir), raising=False)
    monkeypatch.setenv("PATH", "/usr/bin:/bin")

    added = augment_runtime_path()
    assert str(bin_dir.resolve()) in added
    assert os.environ["PATH"].split(os.pathsep)[0] == str(bin_dir.resolve())


def test_launcher_pick_port_and_self_check(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    port, already_running = pick_port("127.0.0.1", preferred=18420, span=8)
    assert port >= 18420
    assert already_running is False

    monkeypatch.setenv("VIDEOLAB_DATA_DIR", str(tmp_path / "check_data"))
    assert run_self_check() == 0


def test_generate_icons_creates_valid_png_ico_icns(tmp_path: Path) -> None:
    out = generate_all_icons(tmp_path / "assets")
    assert out["png"].is_file() and out["png"].stat().st_size > 1000
    assert out["ico"].is_file() and out["ico"].stat().st_size > 1000
    icns_bytes = out["icns"].read_bytes()
    assert icns_bytes[:4] == b"icns"
    assert b"ic10" in icns_bytes and b"ic09" in icns_bytes


def test_build_portable_zip_contains_executable_macos_launchers_and_dist(
    tmp_path: Path,
) -> None:
    zip_path = build_portable_zip(out_dir=tmp_path, version="0.1.0-test")
    assert zip_path.is_file()
    assert zip_path.name == "VideoLab-Studio-v0.1.0-test-macOS-portable.zip"

    with zipfile.ZipFile(zip_path, "r") as zf:
        names = set(zf.namelist())
        assert "VideoLab-Studio/frontend/dist/index.html" in names
        assert "VideoLab-Studio/backend/app.py" in names
        assert "VideoLab-Studio/backend/launcher.py" in names
        assert "VideoLab-Studio/backend/policies/tiktok_shop_vn.yaml" in names
        assert "VideoLab-Studio/Install & Start VideoLab.command" in names
        assert "VideoLab-Studio/Start VideoLab.command" in names
        assert "VideoLab-Studio/Start VideoLab.bat" in names
        assert "VideoLab-Studio/HUONG_DAN_CAI_DAT_MACOS.txt" in names
        assert not any("backend/data/" in n for n in names)
        assert not any("__pycache__" in n for n in names)

        for cmd_name in (
            "VideoLab-Studio/Install & Start VideoLab.command",
            "VideoLab-Studio/Start VideoLab.command",
        ):
            info = zf.getinfo(cmd_name)
            unix_mode = info.external_attr >> 16
            assert unix_mode & stat.S_IXUSR, f"{cmd_name} must be executable"


def test_build_macos_universal_app_bundle_and_resource_root(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    mod = _load_script_module("videolab_macos_univ", "packaging/build_macos_universal.py")
    app_bundle = mod.build_macos_app_bundle(tmp_path, version="0.1.0-test")

    exe = app_bundle / "Contents" / "MacOS" / "VideoLabStudio"
    bootstrap = app_bundle / "Contents" / "Resources" / "bootstrap.sh"
    plist = app_bundle / "Contents" / "Info.plist"
    icns = app_bundle / "Contents" / "Resources" / "icon.icns"
    app_res = app_bundle / "Contents" / "Resources" / "app"

    assert exe.is_file() and (exe.stat().st_mode & stat.S_IXUSR)
    assert bootstrap.is_file() and (bootstrap.stat().st_mode & stat.S_IXUSR)
    assert plist.is_file() and "com.todyagent.videolab" in plist.read_text(encoding="utf-8")
    assert icns.is_file() and icns.read_bytes()[:4] == b"icns"
    assert (app_res / "frontend" / "dist" / "index.html").is_file()
    assert (app_res / "backend" / "policies" / "tiktok_shop_vn.yaml").is_file()

    monkeypatch.setenv("VIDEOLAB_RESOURCE_ROOT", str(app_res))
    monkeypatch.setenv("VIDEOLAB_DATA_DIR", str(tmp_path / "data"))
    cfg = load_config()
    assert cfg.repo_root == app_res.resolve()
    assert cfg.frontend_dist_dir == (app_res / "frontend" / "dist").resolve()
    assert cfg.data_dir == (tmp_path / "data").resolve()

