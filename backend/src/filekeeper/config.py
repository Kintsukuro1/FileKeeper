"""Configuración local. Todo se puede pisar con variables de entorno."""

from __future__ import annotations

import os
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path


def _default_data_dir() -> Path:
    project_root = Path(__file__).resolve().parents[3]
    if (project_root / "backend").is_dir():
        return project_root / "data"
    return Path.home() / ".filekeeper"


def _env_path(name: str, default: Path) -> Path:
    value = os.environ.get(name)
    return Path(value).expanduser() if value else default


def _env_optional_path(name: str) -> Path | None:
    value = os.environ.get(name)
    return Path(value).expanduser() if value else None


@dataclass(frozen=True, slots=True)
class Settings:
    app_name: str = "FileKeeper"
    data_dir: Path = Path("data")
    db_path: Path = Path("data/filekeeper.db")
    downloads_root: Path = Path.home() / "Downloads"
    destination_root: Path | None = None
    review_root: Path | None = None

    @classmethod
    def from_env(cls) -> Settings:
        data_dir = _env_path("FILEKEEPER_DATA_DIR", _default_data_dir())
        return cls(
            data_dir=data_dir,
            db_path=_env_path("FILEKEEPER_DB_PATH", data_dir / "filekeeper.db"),
            downloads_root=_env_path(
                "FILEKEEPER_DOWNLOADS_ROOT", Path.home() / "Downloads"
            ),
            destination_root=_env_optional_path("FILEKEEPER_DESTINATION_ROOT"),
            review_root=_env_optional_path("FILEKEEPER_REVIEW_ROOT"),
        )


@lru_cache
def get_settings() -> Settings:
    return Settings.from_env()
