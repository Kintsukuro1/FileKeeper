"""Inventario de solo lectura. No mueve, no borra, no sigue links."""

from __future__ import annotations

import os
import stat
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

FILE_ATTRIBUTE_REPARSE_POINT = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)

DEFAULT_SKIP_DIRS = frozenset(
    {
        ".git",
        ".hg",
        ".svn",
        "node_modules",
        ".venv",
        "venv",
        "__pycache__",
        ".pytest_cache",
        ".ruff_cache",
        "$RECYCLE.BIN",
        "System Volume Information",
    }
)


@dataclass(frozen=True, slots=True)
class FileEntry:
    path: Path
    size: int
    mtime_ns: int
    error: str | None = None


def is_link_like(path: Path) -> bool:
    """Detecta symlinks, junctions y otros reparse points de Windows."""
    try:
        if path.is_symlink():
            return True
        if hasattr(path, "is_junction") and path.is_junction():
            return True
        st = path.lstat()
    except OSError:
        return False
    return bool(getattr(st, "st_file_attributes", 0) & FILE_ATTRIBUTE_REPARSE_POINT)


def scan(
    root: Path,
    *,
    skip_dirs: frozenset[str] = DEFAULT_SKIP_DIRS,
    follow_links: bool = False,
) -> Iterator[FileEntry]:
    """Recorre `root` y devuelve archivos. Los errores se reportan por entrada."""
    root = root.expanduser()
    if not root.exists():
        raise FileNotFoundError(f"No existe la ruta: {root}")
    if not root.is_dir():
        raise NotADirectoryError(f"No es una carpeta: {root}")

    for dirpath, dirnames, filenames in os.walk(
        root, topdown=True, followlinks=follow_links
    ):
        current = Path(dirpath)
        if follow_links:
            dirnames[:] = [name for name in dirnames if name not in skip_dirs]
        else:
            dirnames[:] = [
                name
                for name in dirnames
                if name not in skip_dirs and not is_link_like(current / name)
            ]

        for name in filenames:
            path = current / name
            if not follow_links and is_link_like(path):
                continue
            try:
                st = path.stat()
            except OSError as exc:
                yield FileEntry(
                    path=path,
                    size=0,
                    mtime_ns=0,
                    error=f"{type(exc).__name__}: {exc}",
                )
                continue
            yield FileEntry(path=path, size=st.st_size, mtime_ns=st.st_mtime_ns)
