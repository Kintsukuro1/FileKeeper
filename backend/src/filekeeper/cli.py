"""CLI de FileKeeper. `scan` es de solo lectura; `organize` mueve con --apply."""

from __future__ import annotations

import argparse
from collections import defaultdict
from pathlib import Path

from .config import get_settings
from .core import journal
from .core.duplicates import DuplicateScan, find_duplicates
from .core.inventory import FileEntry, scan
from .core.rules import classify
from .core.safe_ops import (
    MoveRequest,
    Plan,
    apply_plan,
    is_within,
    plan_moves,
    undo_operation,
)
from .modules.downloads.organize import (
    Decision,
    OrganizeConfig,
    Skipped,
    collect,
    decide,
)


def _format_bytes(value: int) -> str:
    units = ("B", "KiB", "MiB", "GiB", "TiB")
    size = float(value)
    for unit in units:
        if size < 1024 or unit == units[-1]:
            return f"{size:.1f} {unit}"
        size /= 1024
    return f"{value} B"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="filekeeper",
        description="Ordena descargas locales. Nada se mueve sin --apply.",
    )
    subparsers = parser.add_subparsers(dest="command", required=True)

    scan_parser = subparsers.add_parser(
        "scan", help="Escanea una carpeta y resume por categoria."
    )
    scan_parser.add_argument("path", type=Path)

    organize_parser = subparsers.add_parser(
        "organize",
        help="Clasifica archivos de Descargas. Dry-run por defecto.",
    )
    organize_parser.add_argument(
        "path",
        nargs="?",
        type=Path,
        default=None,
        help="Archivo o carpeta. Por defecto, la raíz de descargas.",
    )
    organize_parser.add_argument(
        "--root",
        type=Path,
        default=None,
        help="Raíz vigilada. Default: la de configuración.",
    )
    organize_parser.add_argument(
        "--recursive", action="store_true", help="Incluir subcarpetas."
    )
    organize_parser.add_argument(
        "--skip-destination",
        action="store_true",
        help="No comparar contra lo ya clasificado (más rápido).",
    )
    organize_parser.add_argument(
        "--apply", action="store_true", help="Mover de verdad y registrar."
    )

    undo_parser = subparsers.add_parser(
        "undo", help="Deshace una operación registrada en el journal."
    )
    undo_parser.add_argument("operation_id", type=int)
    undo_parser.add_argument(
        "--root",
        type=Path,
        default=None,
        help="La misma raíz vigilada que se usó al aplicar.",
    )

    return parser


def _scan(root: Path) -> int:
    totals: dict[str, int] = defaultdict(int)
    counts: dict[str, int] = defaultdict(int)
    errors = 0
    total_bytes = 0
    total_files = 0

    for entry in scan(root):
        if entry.error:
            errors += 1
            continue
        classification = classify(entry.path)
        totals[classification.category] += entry.size
        counts[classification.category] += 1
        total_bytes += entry.size
        total_files += 1

    print(f"{total_files} archivos, {_format_bytes(total_bytes)}")
    for category in sorted(totals, key=lambda key: totals[key], reverse=True):
        print(
            f"  {category:12} {counts[category]:8} archivos"
            f"  {_format_bytes(totals[category]):>10}"
        )
    if errors:
        print(f"  {errors} archivos no se pudieron leer")
    return 0


def _organize(args: argparse.Namespace) -> int:
    settings = get_settings()
    config = OrganizeConfig.from_settings(settings, watch_root=args.root)
    origin = (args.path or config.watch_root).expanduser().resolve()

    if is_within(origin, (config.destination_root, config.review_root)):
        print(f"{origin} ya está dentro de Clasificado o Revisar.")
        return 1

    try:
        entries, skipped = collect(origin, config, recursive=args.recursive)
    except (FileNotFoundError, NotADirectoryError, OSError) as exc:
        print(f"No se pudo leer {origin}: {exc}")
        return 1

    archive: list[FileEntry] = []
    if not args.skip_destination and config.destination_root.is_dir():
        archive = list(scan(config.destination_root))
    duplicates = find_duplicates(entries, archive=archive)

    duplicate_candidates = duplicates.duplicate_paths & {
        entry.path for entry in entries
    }
    decisions = [
        decide(
            entry,
            config,
            duplicate=entry.path in duplicate_candidates,
            sha256=duplicates.hashes.get(entry.path),
        )
        for entry in entries
    ]
    plan = plan_moves(
        [
            MoveRequest(
                decision.entry.path, decision.destination, decision.sha256
            )
            for decision in decisions
        ],
        allowed_roots=config.allowed_roots,
    )

    _print_plan(plan, config, decisions, skipped, origin, duplicates)
    if plan.problems:
        print("El plan tiene problemas: no se aplica.")
        return 1
    if not plan.items:
        print("No hay archivos para organizar.")
        return 0
    if not args.apply:
        print("Dry-run: no se movió nada. Usá --apply para ejecutar.")
        return 0

    conn = journal.open_journal(settings)
    try:
        result = apply_plan(
            conn, plan, kind="organize", note=f"organize {config.watch_root}"
        )
    finally:
        conn.close()

    print(
        f"Operación {result.operation_id}: "
        f"{result.applied} movidos, {result.failed} fallidos"
    )
    for source, message in result.errors:
        print(f"  {source}: {message}")
    if result.pending_delete:
        print(
            f"  {result.pending_delete} con borrado pendiente:"
            " la copia está verificada y el origen sigue ahí"
        )
    print(f"Deshacer: filekeeper undo {result.operation_id}")
    return 0 if not (result.failed or result.pending_delete) else 1


def _undo(args: argparse.Namespace) -> int:
    settings = get_settings()
    config = OrganizeConfig.from_settings(settings, watch_root=args.root)
    conn = journal.open_journal(settings)
    try:
        result = undo_operation(
            conn, args.operation_id, allowed_roots=config.allowed_roots
        )
    except LookupError as exc:
        print(exc)
        return 1
    finally:
        conn.close()

    print(
        f"Operación {result.operation_id}: "
        f"{result.undone} deshechos, {result.failed} fallidos"
    )
    for source, message in result.errors:
        print(f"  {source}: {message}")
    return 0 if result.failed == 0 else 1


def _print_plan(
    plan: Plan,
    config: OrganizeConfig,
    decisions: list[Decision],
    skipped: list[Skipped],
    origin: Path,
    duplicates: DuplicateScan,
) -> None:
    print(f"Plan para {origin}")
    print(f"  {len(plan.items)} archivos, {_format_bytes(plan.total_bytes)}")
    if duplicates.hashed:
        print(
            f"  {duplicates.hashed} archivos hasheados,"
            f" {len(duplicates.groups)} grupos de duplicados"
        )
    if plan.copied_bytes:
        print(
            f"  {_format_bytes(plan.copied_bytes)} se copiarán y verificarán"
            " (destino en otro volumen)"
        )

    keeper_of = {
        path: group.keeper for group in duplicates.groups for path in group.copies
    }
    by_source = {decision.entry.path: decision for decision in decisions}
    for item in plan.items:
        decision = by_source.get(item.source)
        notes: list[str] = []
        if decision is not None and decision.category == "error":
            notes.append(decision.reason)
        if item.source in keeper_of:
            notes.append(
                f"duplicado de {_relative(keeper_of[item.source], config.watch_root)}"
            )
        if (
            decision is not None
            and decision.category != "error"
            and decision.flags
        ):
            notes.append(", ".join(decision.flags))
        notes.extend(item.warnings)
        suffix = f"  [{'; '.join(notes)}]" if notes else ""
        destino = _relative(item.destination, config.watch_root)
        print(f"  {item.source.name}  ->  {destino}{suffix}")

    if duplicates.warnings:
        print(f"  {len(duplicates.warnings)} avisos del hash:")
        for path, message in duplicates.warnings[:10]:
            print(f"    {path.name}: {message}")

    if skipped:
        print(f"  {len(skipped)} omitidos:")
        for item in skipped[:10]:
            print(f"    {item.path.name}: {item.reason}")
        if len(skipped) > 10:
            print(f"    ... y {len(skipped) - 10} más")

    for problem in plan.problems:
        print(f"  problema: {problem.source} [{problem.code}]: {problem.message}")


def _relative(path: Path, root: Path) -> str:
    try:
        return str(path.relative_to(root))
    except ValueError:
        return str(path)


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.command == "scan":
        return _scan(args.path)
    if args.command == "organize":
        return _organize(args)
    if args.command == "undo":
        return _undo(args)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
