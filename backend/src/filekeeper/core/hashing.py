"""SHA-256 en streaming. Nunca carga el archivo completo en memoria."""

from __future__ import annotations

import hashlib
import os
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True, slots=True)
class HashResult:
    """Resultado de hashear un archivo.

    `stable` es False si el tamaño o la fecha de modificación cambiaron
    mientras se leía: el hash puede no corresponder al archivo actual.
    """

    sha256: str
    size: int
    mtime_ns: int
    stable: bool


def sha256_file(path: Path) -> HashResult:
    """Calcula el SHA-256 de `path` y detecta si cambió durante la lectura."""
    with path.open("rb") as handle:
        before = os.fstat(handle.fileno())
        digest = hashlib.file_digest(handle, "sha256").hexdigest()
        after = os.fstat(handle.fileno())

    return HashResult(
        sha256=digest,
        size=before.st_size,
        mtime_ns=before.st_mtime_ns,
        stable=(
            before.st_size == after.st_size
            and before.st_mtime_ns == after.st_mtime_ns
        ),
    )
