"""CLI de FileKeeper. En esta fase todo es de solo lectura."""

from __future__ import annotations

import argparse
from collections import defaultdict
from pathlib import Path

from .core.inventory import scan
from .core.rules import classify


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
        description="Inventario local de archivos. Solo lectura.",
    )
    subparsers = parser.add_subparsers(dest="command", required=True)
    scan_parser = subparsers.add_parser(
        "scan", help="Escanea una carpeta y resume por categoria."
    )
    scan_parser.add_argument("path", type=Path)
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


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.command == "scan":
        return _scan(args.path)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
