"""Detección de duplicados exactos: tamaño primero, SHA-256 después.

Solo describe: devuelve grupos y no mueve, borra ni registra nada. La política
(qué copia se conserva y adónde van las demás) es de cada módulo.

Reglas:

- los archivos de 0 bytes no se hashean (todos son iguales y no aporta);
- solo se hashean los tamaños que se repiten al menos dos veces;
- un archivo que cambia o no se puede leer queda fuera del grupo, con aviso;
- `copies` puede incluir archivos que ya viven en el destino si comparten grupo
  con otros del destino; el llamador mueve solo los que son candidatos.
"""

from __future__ import annotations

from collections import defaultdict
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

from .hashing import sha256_file
from .inventory import FileEntry


@dataclass(frozen=True, slots=True)
class DuplicateGroup:
    sha256: str
    size: int
    keeper: Path
    copies: tuple[Path, ...]
    files: tuple[Path, ...]


@dataclass(frozen=True, slots=True)
class DuplicateScan:
    groups: tuple[DuplicateGroup, ...]
    hashes: dict[Path, str]
    warnings: tuple[tuple[Path, str], ...]
    hashed: int

    @property
    def duplicate_paths(self) -> set[Path]:
        return {path for group in self.groups for path in group.copies}


def find_duplicates(
    candidates: Sequence[FileEntry],
    *,
    archive: Sequence[FileEntry] = (),
) -> DuplicateScan:
    """Agrupa por tamaño y confirma con SHA-256.

    `archive` son los archivos que ya están clasificados: si uno coincide con un
    candidato, se conserva el del archivo y el candidato es la copia. Ningún
    archivo de `archive` sale en `copies` salvo que comparta grupo con otro del
    archivo; el llamador solo mueve candidatos.
    """
    unique: dict[Path, FileEntry] = {}
    for entry in [*candidates, *archive]:
        if entry.error or entry.size <= 0:
            continue
        unique.setdefault(entry.path, entry)

    archive_paths = {entry.path for entry in archive}
    by_size: dict[int, list[FileEntry]] = defaultdict(list)
    for entry in unique.values():
        by_size[entry.size].append(entry)

    hashes: dict[Path, str] = {}
    warnings: list[tuple[Path, str]] = []
    hashed = 0
    groups: list[DuplicateGroup] = []

    for entries in by_size.values():
        if len(entries) < 2:
            continue

        by_digest: dict[str, list[FileEntry]] = defaultdict(list)
        for entry in entries:
            try:
                digest = sha256_file(entry.path)
            except OSError as exc:
                warnings.append((entry.path, f"{type(exc).__name__}: {exc}"))
                continue
            if not digest.stable:
                warnings.append((entry.path, "cambió mientras se hasheaba"))
                continue
            hashed += 1
            hashes[entry.path] = digest.sha256
            by_digest[digest.sha256].append(entry)

        for sha256, same in by_digest.items():
            if len(same) < 2:
                continue
            if not any(entry.path not in archive_paths for entry in same):
                continue  # duplicados que ya estaban en el archivo: no es de este lote
            keeper = min(same, key=_keeper_key(archive_paths))
            copies = tuple(
                entry.path for entry in same if entry.path != keeper.path
            )
            groups.append(
                DuplicateGroup(
                    sha256=sha256,
                    size=keeper.size,
                    keeper=keeper.path,
                    copies=copies,
                    files=tuple(entry.path for entry in same),
                )
            )

    groups.sort(key=lambda group: str(group.keeper).lower())
    return DuplicateScan(
        groups=tuple(groups),
        hashes=hashes,
        warnings=tuple(warnings),
        hashed=hashed,
    )


def _keeper_key(
    archive_paths: set[Path],
) -> Callable[[FileEntry], tuple[int, int, str]]:
    """Orden de preferencia: ya clasificado, más antiguo, mejor ruta."""

    def key(entry: FileEntry) -> tuple[int, int, str]:
        return (
            0 if entry.path in archive_paths else 1,
            entry.mtime_ns,
            str(entry.path).lower(),
        )

    return key
