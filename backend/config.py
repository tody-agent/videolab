from __future__ import annotations

import os
import platform
import sys
from dataclasses import dataclass
from pathlib import Path


def is_frozen_app() -> bool:
    """Return True when running inside a PyInstaller frozen bundle."""
    return bool(getattr(sys, "frozen", False) and hasattr(sys, "_MEIPASS"))


def get_resource_root(base_dir: Path | None = None) -> Path:
    """Resolve read-only bundle root (supports source checkout, macOS .app, and PyInstaller)."""
    if base_dir is not None:
        return Path(base_dir).resolve()
    env_resource = os.environ.get("VIDEOLAB_RESOURCE_ROOT", "").strip()
    if env_resource:
        return Path(env_resource).expanduser().resolve()
    if is_frozen_app():
        return Path(getattr(sys, "_MEIPASS")).resolve()
    return Path(__file__).resolve().parent.parent


def get_default_user_data_dir() -> Path:
    """Return the OS-standard writable data directory for frozen desktop installs."""
    system = platform.system()
    home = Path.home()
    if system == "Darwin":
        return home / "Library" / "Application Support" / "VideoLab Studio"
    if system == "Windows":
        local_app_data = os.environ.get("LOCALAPPDATA")
        if local_app_data:
            return Path(local_app_data) / "VideoLab Studio"
        return home / "AppData" / "Local" / "VideoLab Studio"
    xdg_data = os.environ.get("XDG_DATA_HOME")
    if xdg_data:
        return Path(xdg_data) / "videolab-studio"
    return home / ".local" / "share" / "videolab-studio"


def augment_runtime_path() -> list[str]:
    """Ensure GUI-launched macOS/Linux apps can locate Homebrew, uv, gflow, and agy CLIs."""
    extra_candidates: list[Path] = []
    if is_frozen_app():
        extra_candidates.append(Path(getattr(sys, "_MEIPASS")).resolve() / "bin")
        extra_candidates.append(Path(sys.executable).resolve().parent)

    system = platform.system()
    home = Path.home()
    if system == "Darwin":
        extra_candidates.extend(
            [
                Path("/opt/homebrew/bin"),
                Path("/opt/homebrew/sbin"),
                Path("/usr/local/bin"),
                home / ".local" / "bin",
                home / ".cargo" / "bin",
            ]
        )
    elif system == "Linux":
        extra_candidates.extend(
            [
                home / ".local" / "bin",
                Path("/usr/local/bin"),
            ]
        )

    current_entries = [p for p in os.environ.get("PATH", "").split(os.pathsep) if p]
    seen = set(current_entries)
    added: list[str] = []
    for candidate in extra_candidates:
        c_str = str(candidate)
        if c_str not in seen and candidate.is_dir():
            added.append(c_str)
            seen.add(c_str)
    if added:
        os.environ["PATH"] = os.pathsep.join(added + current_entries)
    return added


@dataclass(slots=True)
class AppConfig:
    """Resolved local filesystem paths for VideoLab Studio."""

    repo_root: Path
    data_dir: Path
    db_path: Path
    runs_dir: Path
    characters_dir: Path
    bgm_dir: Path
    cache_dir: Path
    exports_dir: Path
    frontend_dist_dir: Path

    def ensure_dirs(self) -> None:
        """Create required runtime data directories if they do not exist."""
        for directory in (
            self.data_dir,
            self.db_path.parent,
            self.runs_dir,
            self.characters_dir,
            self.bgm_dir,
            self.cache_dir,
            self.exports_dir,
        ):
            directory.mkdir(parents=True, exist_ok=True)


def load_config(base_dir: Path | None = None) -> AppConfig:
    """Build an AppConfig rooted at base_dir (or frozen bundle / user app-data)."""
    repo_root = get_resource_root(base_dir)
    env_data_dir = os.environ.get("VIDEOLAB_DATA_DIR", "").strip()
    if base_dir is not None:
        data_dir = repo_root / "backend" / "data"
    elif env_data_dir:
        data_dir = Path(env_data_dir).expanduser().resolve()
    elif is_frozen_app():
        data_dir = get_default_user_data_dir().resolve()
    else:
        data_dir = repo_root / "backend" / "data"

    return AppConfig(
        repo_root=repo_root,
        data_dir=data_dir,
        db_path=data_dir / "videolab.db",
        runs_dir=data_dir / "runs",
        characters_dir=data_dir / "characters",
        bgm_dir=data_dir / "bgm",
        cache_dir=data_dir / "cache",
        exports_dir=data_dir / "exports",
        frontend_dist_dir=repo_root / "frontend" / "dist",
    )

