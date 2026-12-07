"""Reglas de la bandeja: qué destino le toca a cada archivo.

Este módulo decide la política. Mover, validar y registrar es de `safe_ops`.
Nada de acá toca el disco ni escribe en el journal: arma decisiones y las deja
listas para planificar.

Política de riesgo:

- `doble_extension` y `macro` van a `Revisar/Sospechosos/`;
- `ejecutable` solo no alcanza: un instalador legítimo lo lleva. Se clasifica
  normal y la marca queda a la vista en el plan.

Los duplicados exactos van a `Revisar/Duplicados/`: se conserva una copia (la
que ya está clasificada, o la más antigua del lote) y nunca se borra nada.

Los temporales de descarga (`.crdownload`, `.part`, ...) se omiten siempre.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from ...config import Settings
from ...core.duplicates import DuplicateScan, find_duplicates
from ...core.inventory import FileEntry, is_link_like, scan
from ...core.rules import classify
from ...core.safe_ops import MoveRequest, Plan, is_within, plan_moves

IGNORED_SUFFIXES = frozenset(
    {".crdownload", ".part", ".partial", ".tmp", ".download", ".opdownload"}
)
SUSPICIOUS_FLAGS = frozenset({"doble_extension", "macro"})


@dataclass(frozen=True, slots=True)
class OrganizeConfig:
    watch_root: Path
    destination_root: Path
    review_root: Path

    @classmethod
    def from_settings(
        cls, settings: Settings, *, watch_root: Path | None = None
    ) -> OrganizeConfig:
        root = (watch_root or settings.downloads_root).expanduser().resolve()
        return cls(
            watch_root=root,
            destination_root=(settings.destination_root or root / "Clasificado"),
            review_root=(settings.review_root or root / "Revisar"),
        )

    @property
    def allowed_roots(self) -> tuple[Path, ...]:
        return (self.watch_root, self.destination_root, self.review_root)


@dataclass(frozen=True, slots=True)
class Decision:
    entry: FileEntry
    destination: Path
    category: str
    flags: tuple[str, ...]
    reason: str
    duplicate: bool = False
    sha256: str | None = None

    @property
    def suspicious(self) -> bool:
        return any(flag in SUSPICIOUS_FLAGS for flag in self.flags)


@dataclass(frozen=True, slots=True)
class Skipped:
    path: Path
    reason: str


@dataclass(frozen=True, slots=True)
class OrganizePlan:
    plan: Plan
    decisions: tuple[Decision, ...]
    skipped: tuple[Skipped, ...]
    duplicates: DuplicateScan


def decide(
    entry: FileEntry,
    config: OrganizeConfig,
    *,
    duplicate: bool = False,
    sha256: str | None = None,
) -> Decision:
    """Elige destino para un archivo. No verifica colisiones: eso es de safe_ops."""
    name = entry.path.name
    if entry.error:
        return Decision(
            entry=entry,
            destination=config.review_root / "Errores" / name,
            category="error",
            flags=(),
            reason=f"no se pudo leer: {entry.error}",
        )

    classification = classify(entry.path)
    if any(flag in SUSPICIOUS_FLAGS for flag in classification.flags):
        destination = config.review_root / "Sospechosos" / name
    elif duplicate:
        destination = config.review_root / "Duplicados" / name
    else:
        destination = (
            config.destination_root
            / classification.category
            / str(_year(entry))
            / name
        )
    return Decision(
        entry=entry,
        destination=destination,
        category=classification.category,
        flags=classification.flags,
        reason=classification.reason,
        duplicate=duplicate,
        sha256=sha256,
    )


def collect(
    path: Path,
    config: OrganizeConfig,
    *,
    recursive: bool = False,
) -> tuple[list[FileEntry], list[Skipped]]:
    """Junta candidatos. No sigue links ni entra en Clasificado/Revisar."""
    path = path.expanduser().resolve()
    if is_link_like(path):
        return [], [Skipped(path, "es un link, junction o reparse point")]
    if path.is_file():
        if path.suffix.lower() in IGNORED_SUFFIXES:
            return [], [Skipped(path, "parece una descarga en curso")]
        return [_entry_for(path)], []
    if not path.is_dir():
        raise FileNotFoundError(f"No existe la ruta: {path}")

    if recursive:
        return _collect_recursive(path, config)
    return _collect_top_level(path, config)


def plan_organize(
    path: Path,
    config: OrganizeConfig,
    *,
    recursive: bool = False,
    archive: Sequence[FileEntry] | None = None,
) -> OrganizePlan:
    """Planifica sin tocar el disco.

    `archive=None` escanea el destino para comparar duplicados. Un `archive`
    explícito (aunque sea vacío) evita ese escaneo y permite reusar el índice en
    memoria del watcher.
    """
    origin = path.expanduser().resolve()
    if is_within(origin, (config.destination_root, config.review_root)):
        raise ValueError(f"{origin} ya está dentro de Clasificado o Revisar")

    entries, skipped = collect(origin, config, recursive=recursive)
    if archive is None:
        archive = (
            tuple(scan(config.destination_root))
            if config.destination_root.is_dir()
            else ()
        )

    duplicates = find_duplicates(entries, archive=archive)
    duplicate_candidates = duplicates.duplicate_paths & {
        entry.path for entry in entries
    }
    decisions = tuple(
        decide(
            entry,
            config,
            duplicate=entry.path in duplicate_candidates,
            sha256=duplicates.hashes.get(entry.path),
        )
        for entry in entries
    )
    plan = plan_moves(
        [
            MoveRequest(decision.entry.path, decision.destination, decision.sha256)
            for decision in decisions
        ],
        allowed_roots=config.allowed_roots,
    )
    return OrganizePlan(
        plan=plan,
        decisions=decisions,
        skipped=tuple(skipped),
        duplicates=duplicates,
    )


def _collect_top_level(
    directory: Path, config: OrganizeConfig
) -> tuple[list[FileEntry], list[Skipped]]:
    entries: list[FileEntry] = []
    skipped: list[Skipped] = []
    for child in sorted(directory.iterdir(), key=lambda item: item.name.lower()):
        if _managed(child, config):
            continue
        if is_link_like(child):
            skipped.append(Skipped(child, "es un link, junction o reparse point"))
            continue
        if child.is_dir():
            continue
        if child.suffix.lower() in IGNORED_SUFFIXES:
            skipped.append(Skipped(child, "parece una descarga en curso"))
            continue
        entries.append(_entry_for(child))
    return entries, skipped


def _collect_recursive(
    directory: Path, config: OrganizeConfig
) -> tuple[list[FileEntry], list[Skipped]]:
    entries: list[FileEntry] = []
    skipped: list[Skipped] = []
    for entry in scan(directory):
        if _managed(entry.path, config):
            continue
        if entry.path.suffix.lower() in IGNORED_SUFFIXES:
            skipped.append(Skipped(entry.path, "parece una descarga en curso"))
            continue
        entries.append(entry)
    return entries, skipped


def _managed(path: Path, config: OrganizeConfig) -> bool:
    """True si la ruta ya está dentro de las carpetas que maneja la app."""
    return is_within(path, (config.destination_root, config.review_root))


def _entry_for(path: Path) -> FileEntry:
    try:
        stat_result = path.stat()
    except OSError as exc:
        return FileEntry(
            path=path, size=0, mtime_ns=0, error=f"{type(exc).__name__}: {exc}"
        )
    return FileEntry(
        path=path, size=stat_result.st_size, mtime_ns=stat_result.st_mtime_ns
    )


def _year(entry: FileEntry) -> int:
    if not entry.mtime_ns:
        return datetime.now().year
    return datetime.fromtimestamp(entry.mtime_ns // 1_000_000_000).year
