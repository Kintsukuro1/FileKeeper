"""Planificar, aplicar y deshacer movimientos. Única puerta de escritura.

Reglas duras:

1. Origen y destino dentro de raíces allowlisted, con ruta canónica.
2. Nunca se siguen links ni reparse points.
3. Nunca se sobrescribe: si el destino existe se agrega ` (1)`, ` (2)`, ...
4. Si el destino está en otro volumen: copiar, verificar SHA-256 y recién
   entonces borrar el origen.
5. El journal se escribe antes de tocar el disco y se confirma después.
6. Deshacer solo mueve de vuelta si el origen está libre.

Un plan es advisory: entre planificar y aplicar el disco puede cambiar, así que
el destino se vuelve a resolver antes de mover.
"""

from __future__ import annotations

import errno
import os
import shutil
import sqlite3
import tempfile
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Literal

from . import journal
from .hashing import sha256_file
from .inventory import is_link_like

Action = Literal["move", "copy"]

MAX_COLLISION_SUFFIX = 10_000
ERROR_NOT_SAME_DEVICE = 17


class SafeOpsError(Exception):
    """Una operación no se puede ejecutar con seguridad."""


class PlanRejected(SafeOpsError):
    """El plan tiene problemas: no se aplica ninguno de sus items."""


class PendingDeleteError(SafeOpsError):
    """La copia quedó verificada en el destino pero el origen no se pudo borrar."""

    def __init__(self, message: str, *, sha256: str, size: int) -> None:
        super().__init__(message)
        self.sha256 = sha256
        self.size = size


@dataclass(frozen=True, slots=True)
class MoveRequest:
    source: Path
    destination: Path
    sha256: str | None = None


@dataclass(frozen=True, slots=True)
class PlanProblem:
    source: Path
    code: str
    message: str


@dataclass(frozen=True, slots=True)
class PlanItem:
    source: Path
    destination: Path
    size: int
    mtime_ns: int
    action: Action
    sha256: str | None
    warnings: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class Plan:
    items: tuple[PlanItem, ...]
    problems: tuple[PlanProblem, ...]
    allowed_roots: tuple[Path, ...]

    @property
    def ok(self) -> bool:
        return not self.problems

    @property
    def total_bytes(self) -> int:
        return sum(item.size for item in self.items)

    @property
    def copied_bytes(self) -> int:
        return sum(item.size for item in self.items if item.action == "copy")


@dataclass(frozen=True, slots=True)
class ApplyResult:
    operation_id: int
    applied: int
    failed: int
    pending_delete: int
    errors: tuple[tuple[Path, str], ...]


@dataclass(frozen=True, slots=True)
class UndoResult:
    operation_id: int
    undone: int
    failed: int
    errors: tuple[tuple[Path, str], ...]


def canonical_roots(roots: Iterable[Path]) -> tuple[Path, ...]:
    return tuple(path.expanduser().resolve() for path in roots)


def is_within(path: Path, roots: Sequence[Path]) -> bool:
    """True si `path` cae dentro de alguna raíz. En Windows ignora mayúsculas."""
    target = os.path.normcase(os.path.abspath(path))
    for root in roots:
        base = os.path.normcase(os.path.abspath(root))
        try:
            if os.path.commonpath([target, base]) == base:
                return True
        except ValueError:  # rutas en volúmenes distintos
            continue
    return False


def plan_moves(
    requests: Iterable[MoveRequest],
    *,
    allowed_roots: Sequence[Path],
    hash_sources: bool = False,
) -> Plan:
    """Valida movimientos y resuelve colisiones sin tocar el disco."""
    roots = canonical_roots(allowed_roots)
    items: list[PlanItem] = []
    problems: list[PlanProblem] = []
    taken: set[str] = set()

    for request in requests:
        source = _absolute(request.source)
        problem = _check_source(source, roots)
        if problem is not None:
            problems.append(problem)
            continue

        resolved_source = source.resolve(strict=True)
        try:
            stat_result = resolved_source.stat()
        except OSError as exc:
            problems.append(
                PlanProblem(
                    source=source,
                    code="sin_metadata",
                    message=f"{type(exc).__name__}: {exc}",
                )
            )
            continue

        destination_path = _absolute(request.destination)
        problem = _check_destination(destination_path, roots)
        if problem is not None:
            problems.append(problem)
            continue

        if _norm(destination_path) == _norm(resolved_source):
            problems.append(
                PlanProblem(
                    source=source,
                    code="mismo_archivo",
                    message="El origen y el destino son el mismo archivo",
                )
            )
            continue

        destination, warnings = _free_destination(destination_path, taken)
        taken.add(_norm(destination))

        action: Action = (
            "move"
            if _same_drive(resolved_source, destination.parent)
            else "copy"
        )
        if action == "copy":
            warnings += (
                "el destino está en otro volumen: se copia, se verifica el hash "
                "y recién entonces se borra el origen",
            )

        digest: str | None = request.sha256
        if digest is None and hash_sources:
            hashed = sha256_file(resolved_source)
            digest = hashed.sha256
            if not hashed.stable:
                warnings += ("el archivo cambió mientras se calculaba el hash",)

        items.append(
            PlanItem(
                source=source,
                destination=destination,
                size=stat_result.st_size,
                mtime_ns=stat_result.st_mtime_ns,
                action=action,
                sha256=digest,
                warnings=warnings,
            )
        )

    return Plan(items=tuple(items), problems=tuple(problems), allowed_roots=roots)


def apply_plan(
    conn: sqlite3.Connection,
    plan: Plan,
    *,
    kind: str = "move",
    note: str | None = None,
) -> ApplyResult:
    """Ejecuta el plan. Un item que falla no bloquea a los demás."""
    if plan.problems:
        raise PlanRejected(_format_problems(plan.problems))
    if not plan.items:
        raise PlanRejected("El plan está vacío: no hay nada que aplicar")

    operation_id = journal.create_operation(
        conn,
        kind,
        items=[
            journal.NewItem(
                source=item.source,
                destination=item.destination,
                size=item.size,
                sha256=item.sha256,
            )
            for item in plan.items
        ],
        note=note,
    )
    records = journal.list_items(conn, operation_id)

    errors: list[tuple[Path, str]] = []
    applied = 0
    pending_delete = 0
    for plan_item, record in zip(plan.items, records, strict=True):
        try:
            _apply_item(conn, plan_item, record, plan.allowed_roots)
            applied += 1
        except PendingDeleteError as exc:
            message = f"{type(exc).__name__}: {exc}"
            journal.mark_item(
                conn,
                record.id,
                "delete_pending",
                sha256=exc.sha256,
                size=exc.size,
                error=message,
            )
            pending_delete += 1
            errors.append((plan_item.source, message))
        except (OSError, SafeOpsError) as exc:
            message = f"{type(exc).__name__}: {exc}"
            journal.mark_item(conn, record.id, "failed", error=message)
            errors.append((plan_item.source, message))

    failed = len(plan.items) - applied - pending_delete
    resumen = journal.note_for(journal.list_items(conn, operation_id))
    journal.set_operation_status(
        conn,
        operation_id,
        "applied" if (applied or pending_delete) else "failed",
        note=f"{note} | {resumen}" if note and resumen else (note or resumen),
    )
    return ApplyResult(
        operation_id=operation_id,
        applied=applied,
        failed=failed,
        pending_delete=pending_delete,
        errors=tuple(errors),
    )


def undo_operation(
    conn: sqlite3.Connection,
    operation_id: int,
    *,
    allowed_roots: Sequence[Path],
    note: str | None = None,
) -> UndoResult:
    """Devuelve los archivos aplicados a su origen y cierra copias pendientes.

    No sobrescribe y no borra: una copia pendiente se conserva en el destino.
    """
    operation = journal.get_operation(conn, operation_id)
    if operation.status == "undone":
        return UndoResult(operation_id=operation_id, undone=0, failed=0, errors=())

    roots = canonical_roots(allowed_roots)
    pending = [
        item
        for item in journal.list_items(conn, operation_id)
        if item.status in {"applied", "delete_pending"}
    ]
    errors: list[tuple[Path, str]] = []
    undone = 0

    for item in pending:
        try:
            if item.status == "delete_pending":
                if _undo_pending_delete(conn, item, roots):
                    undone += 1
            else:
                _undo_item(conn, item, roots)
                undone += 1
        except (OSError, SafeOpsError) as exc:
            message = f"{type(exc).__name__}: {exc}"
            journal.mark_item(conn, item.id, item.status, error=message)
            errors.append((item.source, message))

    remaining = [
        item
        for item in journal.list_items(conn, operation_id)
        if item.status in {"applied", "delete_pending"}
    ]
    kept = sum(1 for item in pending if item.status == "delete_pending")
    if undone and not remaining:
        texto = note or f"deshecha: {undone} de {len(pending)} items"
        if kept:
            texto += f"; {kept} copia(s) conservada(s) en el destino"
        journal.set_operation_status(conn, operation_id, "undone", note=texto)
    elif undone:
        journal.set_operation_status(
            conn,
            operation_id,
            "applied",
            note=f"deshecho parcial: {len(remaining)} items siguen aplicados",
        )

    return UndoResult(
        operation_id=operation_id,
        undone=undone,
        failed=len(errors),
        errors=tuple(errors),
    )


def _check_source(source: Path, roots: Sequence[Path]) -> PlanProblem | None:
    if is_link_like(source):
        return PlanProblem(
            source=source,
            code="es_link",
            message="El origen es un link, junction o reparse point",
        )
    if not source.exists():
        return PlanProblem(source=source, code="no_existe", message="El origen no existe")
    if not source.is_file():
        return PlanProblem(
            source=source, code="no_es_archivo", message="El origen no es un archivo"
        )
    resolved = source.resolve(strict=True)
    if not is_within(resolved, roots):
        return PlanProblem(
            source=source,
            code="fuera_de_raiz",
            message=f"{resolved} no está dentro de las raíces permitidas",
        )
    return None


def _check_destination(destination: Path, roots: Sequence[Path]) -> PlanProblem | None:
    resolved_parent = destination.parent.resolve()
    if not is_within(resolved_parent, roots):
        return PlanProblem(
            source=destination,
            code="destino_fuera_de_raiz",
            message=f"{resolved_parent} no está dentro de las raíces permitidas",
        )
    if destination.is_dir():
        return PlanProblem(
            source=destination,
            code="destino_es_carpeta",
            message=f"El destino {destination} es una carpeta",
        )
    return None


def _free_destination(
    destination: Path, taken: set[str] | None = None
) -> tuple[Path, tuple[str, ...]]:
    """Devuelve un destino libre, con sufijo ` (n)` si hace falta."""
    reserved = taken or set()
    if not _occupied(destination) and _norm(destination) not in reserved:
        return destination, ()

    parent = destination.parent
    stem = destination.stem
    suffix = destination.suffix
    for index in range(1, MAX_COLLISION_SUFFIX + 1):
        candidate = parent / f"{stem} ({index}){suffix}"
        if not _occupied(candidate) and _norm(candidate) not in reserved:
            return candidate, ("el destino ya existía: se agregó un sufijo",)
    raise SafeOpsError(
        f"No hay nombre libre para {destination} tras {MAX_COLLISION_SUFFIX} intentos"
    )


def _apply_item(
    conn: sqlite3.Connection,
    plan_item: PlanItem,
    record: journal.OperationItem,
    roots: Sequence[Path],
) -> None:
    source = plan_item.source
    if is_link_like(source):
        raise SafeOpsError("el origen se volvió un link")
    if not source.exists():
        raise SafeOpsError("el origen desapareció antes de moverlo")
    if not source.is_file():
        raise SafeOpsError("el origen ya no es un archivo")
    if not is_within(source.resolve(), roots):
        raise SafeOpsError("el origen se resolvió fuera de las raíces permitidas")

    destination = plan_item.destination
    if _occupied(destination) or destination.is_dir():
        destination, _ = _free_destination(destination)
    journal.set_item_destination(conn, record.id, destination)

    if not is_within(destination.parent.resolve(), roots):
        raise SafeOpsError(
            f"el destino {destination.parent} quedó fuera de las raíces permitidas"
        )
    destination.parent.mkdir(parents=True, exist_ok=True)
    if not is_within(destination.parent.resolve(), roots):
        raise SafeOpsError(
            f"el destino {destination.parent} se resolvió fuera de las raíces permitidas"
        )

    if plan_item.sha256 is not None:
        current = sha256_file(source)
        if not current.stable or current.sha256 != plan_item.sha256:
            raise SafeOpsError(
                "el archivo cambió desde que se planeó: no se mueve"
            )
        size = current.size
        # Verificar y renombrar no es atómico: un escritor externo en esos
        # microsegundos puede dejar en el journal un hash que ya no describe los
        # bytes movidos. El camino de copia sí cierra la ventana al verificar
        # la copia después de escribirla.
    else:
        size = source.stat().st_size
    digest, verified_size = _move(source, destination)
    journal.mark_item(
        conn,
        record.id,
        "applied",
        destination=destination,
        size=verified_size if verified_size is not None else size,
        sha256=digest,
    )


def _undo_item(
    conn: sqlite3.Connection,
    item: journal.OperationItem,
    roots: Sequence[Path],
) -> None:
    if item.destination is None:
        raise SafeOpsError("el item no tiene destino: no se puede deshacer")
    if is_link_like(item.destination):
        raise SafeOpsError("el destino es ahora un link")
    if not item.destination.exists():
        raise SafeOpsError(f"no está el archivo movido en {item.destination}")
    if not is_within(item.destination.resolve(), roots):
        raise SafeOpsError(
            f"el destino {item.destination} queda fuera de las raíces de esta corrida"
            " (¿pasaste la misma --root con la que aplicaste?)"
        )
    if not is_within(item.source.parent.resolve(), roots):
        raise SafeOpsError("el origen quedó fuera de las raíces permitidas")
    if _occupied(item.source):
        raise SafeOpsError(f"el origen {item.source} está ocupado")
    if item.sha256 is not None:
        current = sha256_file(item.destination)
        if current.sha256 != item.sha256:
            raise SafeOpsError(
                f"{item.destination} cambió desde el movimiento: no se mueve de vuelta"
            )

    item.source.parent.mkdir(parents=True, exist_ok=True)
    _move(item.destination, item.source)
    journal.mark_item(conn, item.id, "undone")


def _undo_pending_delete(
    conn: sqlite3.Connection,
    item: journal.OperationItem,
    roots: Sequence[Path],
) -> bool:
    """Confirma que el origen sigue ahí y cierra el item como deshecho.

    No borra la copia: en v1 el borrado no existe. La copia queda en el destino
    y el journal la tiene registrada; el usuario decide qué hacer con ella.
    Verificar antes evita marcar como deshecho algo que cambió por debajo.

    Devuelve True si el item quedó `undone`. Si el origen desapareció (y su
    carpeta sigue existiendo, así que no es un volumen desconectado), la copia
    pasa a ser la única y el item queda `applied`: devuelve False.
    """
    destination = item.destination
    if destination is None:
        raise SafeOpsError("el item no tiene destino: no se puede deshacer")
    if is_link_like(destination) or not destination.exists():
        raise SafeOpsError(f"no está la copia en {destination}")
    if not is_within(destination.resolve(), roots):
        raise SafeOpsError("la copia quedó fuera de las raíces permitidas")
    if not item.source.exists():
        if item.source.parent.is_dir():
            journal.mark_item(
                conn,
                item.id,
                "applied",
                error="el origen desapareció: la copia queda como definitiva",
            )
            return False
        raise SafeOpsError(
            f"el origen {item.source} no está: se conserva la copia {destination}"
        )
    if not journal.same_content(item.source, destination, expected=item.sha256):
        raise SafeOpsError(
            f"{item.source} y {destination} no coinciden: no se toca la copia"
        )

    journal.mark_item(conn, item.id, "undone")
    return True


def _move(source: Path, destination: Path) -> tuple[str | None, int | None]:
    """Mueve sin sobrescribir. Devuelve (sha256, tamaño) si hubo que copiar."""
    if _same_drive(source, destination.parent):
        try:
            _rename_noclobber(source, destination)
            return None, None
        except OSError as exc:
            if not _is_cross_device(exc):
                raise

    digest, size = _copy_verified(source, destination)
    try:
        source.unlink()
    except FileNotFoundError:
        # El origen desapareció por fuera entre la verificación y el borrado: la
        # copia verificada es la única que queda, así que no se deshace nada.
        pass
    except OSError as exc:
        try:
            destination.unlink()
        except OSError as rollback_exc:
            raise PendingDeleteError(
                f"copia verificada en {destination} pero el origen sigue en {source}"
                f" (error al borrarlo: {exc};"
                f" error al deshacer la copia: {rollback_exc})",
                sha256=digest,
                size=size,
            ) from exc
        raise SafeOpsError(f"no se pudo borrar el origen {source}: {exc}") from exc
    return digest, size


def _rename_noclobber(source: Path, destination: Path) -> None:
    if _occupied(destination):
        raise FileExistsError(errno.EEXIST, "el destino ya existe", str(destination))
    if os.name == "nt":
        # MoveFile falla si el destino existe: no hay ventana para pisarlo.
        os.rename(source, destination)
    else:
        # En POSIX os.rename sobrescribe; link + unlink no.
        os.link(source, destination)
        os.unlink(source)


def _copy_verified(source: Path, destination: Path) -> tuple[str, int]:
    source_digest = sha256_file(source)
    if not source_digest.stable:
        raise SafeOpsError(f"el origen {source} cambió mientras se leía: no se copia")

    handle, temporary_name = tempfile.mkstemp(
        dir=destination.parent, prefix=f".{destination.name}.", suffix=".fk-tmp"
    )
    os.close(handle)
    temporary = Path(temporary_name)

    try:
        shutil.copy2(source, temporary)
        with temporary.open("rb+") as copied:
            # En Windows fsync necesita un handle con permiso de escritura.
            os.fsync(copied.fileno())

        copied_digest = sha256_file(temporary)
        if (
            not copied_digest.stable
            or copied_digest.sha256 != source_digest.sha256
            or copied_digest.size != source_digest.size
        ):
            raise SafeOpsError(f"la copia de {source} no coincide con el original")

        # El temporal vive en el mismo directorio: rename no cruza volúmenes y,
        # a diferencia de os.replace, falla si el destino apareció.
        _rename_noclobber(temporary, destination)
    finally:
        temporary.unlink(missing_ok=True)

    return source_digest.sha256, source_digest.size


def _same_drive(left: Path, right: Path) -> bool:
    left_drive = os.path.splitdrive(os.path.abspath(left))[0]
    right_drive = os.path.splitdrive(os.path.abspath(right))[0]
    return os.path.normcase(left_drive) == os.path.normcase(right_drive)


def _is_cross_device(exc: OSError) -> bool:
    return exc.errno == errno.EXDEV or (
        getattr(exc, "winerror", None) == ERROR_NOT_SAME_DEVICE
    )


def _occupied(path: Path) -> bool:
    """`exists()` no ve links colgados; `lexists` sí, y esos también ocupan."""
    return os.path.lexists(path)


def _norm(path: Path) -> str:
    return os.path.normcase(os.path.abspath(path))


def _absolute(path: Path) -> Path:
    return Path(os.path.abspath(path.expanduser()))


def _format_problems(problems: Sequence[PlanProblem]) -> str:
    lines = [
        f"- {problem.source} [{problem.code}]: {problem.message}"
        for problem in problems
    ]
    return "El plan tiene problemas y no se aplicó nada:\n" + "\n".join(lines)
