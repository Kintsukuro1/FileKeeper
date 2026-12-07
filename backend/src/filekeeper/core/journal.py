"""Journal de operaciones en SQLite.

El journal es la fuente de verdad para deshacer. Reglas:

- Todo item se registra como `planned` antes de tocar el disco y se confirma
  como `applied` después.
- `operations.status` describe la intención; `operation_items.status` describe
  la realidad por archivo. Una operación con items aplicados y otros fallidos es
  `applied`: el detalle vive en cada item, no en el estado global.
"""

from __future__ import annotations

import os
import sqlite3
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path

from ..config import Settings
from ..db import connect, init_db
from .hashing import sha256_file

ITEM_STATUSES = frozenset(
    {"planned", "applied", "delete_pending", "undone", "failed"}
)
OPERATION_STATUSES = frozenset({"planned", "applied", "undone", "failed"})


def utc_now() -> str:
    """Instante actual en UTC, con formato ISO 8601 y sufijo Z."""
    return datetime.now(UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


@dataclass(frozen=True, slots=True)
class NewItem:
    source: Path
    destination: Path | None = None
    size: int | None = None
    sha256: str | None = None


@dataclass(frozen=True, slots=True)
class Operation:
    id: int
    kind: str
    status: str
    created_at: str
    applied_at: str | None
    undone_at: str | None
    note: str | None


@dataclass(frozen=True, slots=True)
class OperationItem:
    id: int
    operation_id: int
    source: Path
    destination: Path | None
    size: int | None
    sha256: str | None
    status: str
    error: str | None


def _operation_from_row(row: sqlite3.Row) -> Operation:
    return Operation(
        id=row["id"],
        kind=row["kind"],
        status=row["status"],
        created_at=row["created_at"],
        applied_at=row["applied_at"],
        undone_at=row["undone_at"],
        note=row["note"],
    )


def _item_from_row(row: sqlite3.Row) -> OperationItem:
    destination = row["destination"]
    return OperationItem(
        id=row["id"],
        operation_id=row["operation_id"],
        source=Path(row["source"]),
        destination=Path(destination) if destination else None,
        size=row["size"],
        sha256=row["sha256"],
        status=row["status"],
        error=row["error"],
    )


def create_operation(
    conn: sqlite3.Connection,
    kind: str,
    *,
    items: Iterable[NewItem] = (),
    note: str | None = None,
) -> int:
    """Registra una operación y sus items como `planned`, en una transacción."""
    pending = list(items)
    with conn:
        cursor = conn.execute(
            "INSERT INTO operations (kind, status, created_at, note)"
            " VALUES (?, 'planned', ?, ?)",
            (kind, utc_now(), note),
        )
        operation_id = int(cursor.lastrowid)
        conn.executemany(
            "INSERT INTO operation_items"
            " (operation_id, source, destination, size, sha256, status)"
            " VALUES (?, ?, ?, ?, ?, 'planned')",
            [
                (
                    operation_id,
                    str(item.source),
                    str(item.destination) if item.destination is not None else None,
                    item.size,
                    item.sha256,
                )
                for item in pending
            ],
        )
    return operation_id


def get_operation(conn: sqlite3.Connection, operation_id: int) -> Operation:
    row = conn.execute(
        "SELECT * FROM operations WHERE id = ?", (operation_id,)
    ).fetchone()
    if row is None:
        raise LookupError(f"No existe la operación {operation_id}")
    return _operation_from_row(row)


def list_operations(
    conn: sqlite3.Connection, *, limit: int = 50, status: str | None = None
) -> list[Operation]:
    if status is None:
        rows = conn.execute(
            "SELECT * FROM operations ORDER BY id DESC LIMIT ?", (limit,)
        ).fetchall()
    else:
        rows = conn.execute(
            "SELECT * FROM operations WHERE status = ? ORDER BY id DESC LIMIT ?",
            (status, limit),
        ).fetchall()
    return [_operation_from_row(row) for row in rows]


def list_items(
    conn: sqlite3.Connection, operation_id: int, *, status: str | None = None
) -> list[OperationItem]:
    if status is None:
        rows = conn.execute(
            "SELECT * FROM operation_items WHERE operation_id = ? ORDER BY id",
            (operation_id,),
        ).fetchall()
    else:
        rows = conn.execute(
            "SELECT * FROM operation_items WHERE operation_id = ? AND status = ?"
            " ORDER BY id",
            (operation_id, status),
        ).fetchall()
    return [_item_from_row(row) for row in rows]


def mark_item(
    conn: sqlite3.Connection,
    item_id: int,
    status: str,
    *,
    destination: Path | None = None,
    size: int | None = None,
    sha256: str | None = None,
    error: str | None = None,
) -> None:
    """Confirma el estado real de un item después de actuar sobre el disco."""
    if status not in ITEM_STATUSES:
        raise ValueError(f"Estado de item inválido: {status}")
    conn.execute(
        """
        UPDATE operation_items
           SET status = ?,
               destination = COALESCE(?, destination),
               size = COALESCE(?, size),
               sha256 = COALESCE(?, sha256),
               error = ?
         WHERE id = ?
        """,
        (
            status,
            str(destination) if destination is not None else None,
            size,
            sha256,
            error,
            item_id,
        ),
    )
    conn.commit()


def set_item_destination(
    conn: sqlite3.Connection, item_id: int, destination: Path
) -> None:
    """Corrige el destino antes de mover: el plan es advisory, el disco manda."""
    conn.execute(
        "UPDATE operation_items SET destination = ? WHERE id = ?",
        (str(destination), item_id),
    )
    conn.commit()


def set_operation_status(
    conn: sqlite3.Connection,
    operation_id: int,
    status: str,
    *,
    note: str | None = None,
) -> None:
    if status not in OPERATION_STATUSES:
        raise ValueError(f"Estado de operación inválido: {status}")
    now = utc_now()
    conn.execute(
        """
        UPDATE operations
           SET status = ?,
               applied_at = COALESCE(?, applied_at),
               undone_at = COALESCE(?, undone_at),
               note = COALESCE(?, note)
         WHERE id = ?
        """,
        (
            status,
            now if status == "applied" else None,
            now if status == "undone" else None,
            note,
            operation_id,
        ),
    )
    conn.commit()


def reconcile(conn: sqlite3.Connection) -> list[int]:
    """Anota en el journal lo que el disco ya decidió. Nunca mueve archivos.

    Se llama al abrir el journal. Si otro proceso está aplicando en este
    instante, esa anotación es una suposición: el proceso vivo la sobrescribe al
    confirmar cada item, así que el estado final sigue siendo el real.

    Dos estados se marcan aparte para no mentir:

    - origen y destino existen con el mismo contenido: la copia se verificó y
      faltó borrar el origen (`delete_pending`);
    - no existe ninguno de los dos y tampoco la carpeta del origen: el volumen
      está desconectado o la carpeta se movió. Se deja `planned` para reintentar
      en el próximo arranque.
    """
    touched: list[int] = []
    rows = conn.execute(
        "SELECT id FROM operations WHERE status = 'planned' ORDER BY id"
    ).fetchall()

    for row in rows:
        operation_id = int(row["id"])

        for item in list_items(conn, operation_id, status="planned"):
            source_exists = os.path.lexists(item.source)
            destination_exists = (
                item.destination is not None and os.path.lexists(item.destination)
            )

            if destination_exists and not source_exists:
                if item.destination is not None and _matches_recorded(
                    item.destination, item.sha256
                ):
                    mark_item(conn, item.id, "applied")
                else:
                    mark_item(
                        conn,
                        item.id,
                        "failed",
                        error="el destino no coincide con el hash registrado",
                    )
            elif source_exists and destination_exists:
                if item.destination is not None and same_content(
                    item.source, item.destination, expected=item.sha256
                ):
                    mark_item(
                        conn,
                        item.id,
                        "delete_pending",
                        error="copia verificada: faltó borrar el origen",
                    )
                else:
                    mark_item(
                        conn,
                        item.id,
                        "failed",
                        error="ambigüedad: origen y destino existen y no coinciden",
                    )
            elif source_exists:
                mark_item(conn, item.id, "failed", error="interrumpida: no se aplicó")
            elif item.source.parent.is_dir():
                mark_item(
                    conn,
                    item.id,
                    "failed",
                    error="interrumpida: no existen ni el origen ni el destino",
                )
            # Sin origen, sin destino y sin carpeta de origen: no se puede saber
            # si el archivo se movió o si el volumen no está. Queda `planned`.

        items = list_items(conn, operation_id)
        unresolved = sum(1 for item in items if item.status == "planned")
        applied = sum(
            1 for item in items if item.status in {"applied", "delete_pending"}
        )

        if unresolved:
            set_operation_status(
                conn,
                operation_id,
                "planned",
                note=f"reconciliación pendiente: {unresolved} items sin resolver",
            )
        elif applied:
            pending_deletes = sum(1 for item in items if item.status == "delete_pending")
            detail = f", {pending_deletes} con borrado pendiente" if pending_deletes else ""
            set_operation_status(
                conn,
                operation_id,
                "applied",
                note=f"reconciliada al arrancar: {applied} de {len(items)} aplicados{detail}",
            )
        else:
            set_operation_status(
                conn,
                operation_id,
                "failed",
                note=f"reconciliada al arrancar: nada aplicado ({len(items)} items)",
            )
        touched.append(operation_id)

    return touched


def _matches_recorded(path: Path, expected: str | None) -> bool:
    """True si no hay hash registrado o si el archivo actual coincide con él."""
    if expected is None:
        return True
    try:
        return sha256_file(path).sha256 == expected
    except OSError:
        return False


def same_content(left: Path, right: Path, *, expected: str | None = None) -> bool:
    """Compara por tamaño y SHA-256.

    Si se conoce el hash que registró el journal, también tiene que coincidir:
    dos archivos iguales entre sí no alcanzan para afirmar que son los de esta
    operación. Ante cualquier error, responde que no.
    """
    try:
        left_digest = sha256_file(left)
        right_digest = sha256_file(right)
    except OSError:
        return False
    if left_digest.size != right_digest.size:
        return False
    if left_digest.sha256 != right_digest.sha256:
        return False
    if expected is not None and left_digest.sha256 != expected:
        return False
    return True


def open_journal(settings: Settings) -> sqlite3.Connection:
    """Abre la base, aplica el esquema y reconcilia operaciones pendientes."""
    conn = connect(settings.db_path)
    init_db(conn)
    reconcile(conn)
    return conn


def note_for(items: Sequence[OperationItem]) -> str | None:
    """Resumen de una lista de items para guardar como nota de la operación."""
    if not items:
        return None
    ok = sum(1 for item in items if item.status == "applied")
    pending = sum(1 for item in items if item.status == "delete_pending")
    failed = sum(1 for item in items if item.status == "failed")
    parts = [f"{ok} aplicados"]
    if pending:
        parts.append(f"{pending} con borrado pendiente")
    parts.extend([f"{failed} fallidos", f"{len(items)} en total"])
    return ", ".join(parts)
