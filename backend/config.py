from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path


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
    """Build an AppConfig rooted at base_dir (defaults to repository root)."""
    repo_root = (
        Path(base_dir).resolve()
        if base_dir is not None
        else Path(__file__).resolve().parent.parent
    )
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
