import sqlite3
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest

from filekeeper.core import journal, safe_ops
from filekeeper.core.hashing import sha256_file
from filekeeper.core.safe_ops import (
    MoveRequest,
    PlanRejected,
    apply_plan,
    plan_moves,
    undo_operation,
)
from filekeeper.db import connect, init_db


@pytest.fixture
def conn(tmp_path: Path) -> Iterator[sqlite3.Connection]:
    connection = connect(tmp_path / "safe.db")
    init_db(connection)
    yield connection
    connection.close()


@pytest.fixture
def roots(tmp_path: Path) -> tuple[Path, Path]:
    source_root = tmp_path / "origen"
    destination_root = tmp_path / "destino"
    source_root.mkdir()
    destination_root.mkdir()
    return source_root, destination_root


def _plan(roots: tuple[Path, Path], source: Path, destination: Path, **kwargs):
    return plan_moves(
        [MoveRequest(source, destination)],
        allowed_roots=list(roots),
        **kwargs,
    )


def test_plan_valido_no_toca_el_disco(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("hola", encoding="utf-8")

    plan = _plan(roots, source, destination_root / "documentos" / "2026" / "a.txt")

    assert plan.ok
    item = plan.items[0]
    assert item.action == "move"
    assert item.size == 4
    assert item.destination.name == "a.txt"
    assert item.source == source
    assert not (destination_root / "documentos").exists()


def test_plan_resuelve_colisiones_en_cadena(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("hola", encoding="utf-8")
    (destination_root / "a.txt").write_text("uno", encoding="utf-8")
    (destination_root / "a (1).txt").write_text("dos", encoding="utf-8")

    plan = _plan(roots, source, destination_root / "a.txt")

    assert plan.items[0].destination.name == "a (2).txt"
    assert plan.items[0].warnings


def test_plan_reserva_destinos_entre_items(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots
    first = source_root / "uno.txt"
    second = source_root / "dos.txt"
    first.write_text("uno", encoding="utf-8")
    second.write_text("dos", encoding="utf-8")

    plan = plan_moves(
        [
            MoveRequest(first, destination_root / "mismo.txt"),
            MoveRequest(second, destination_root / "mismo.txt"),
        ],
        allowed_roots=list(roots),
    )

    names = sorted(item.destination.name for item in plan.items)
    assert names == ["mismo (1).txt", "mismo.txt"]


def test_plan_rechaza_origen_fuera_de_raiz(
    roots: tuple[Path, Path], tmp_path: Path
) -> None:
    source_root, destination_root = roots
    outside = tmp_path / "afuera.txt"
    outside.write_text("x", encoding="utf-8")

    plan = _plan(roots, outside, destination_root / "afuera.txt")

    assert not plan.ok
    assert plan.problems[0].code == "fuera_de_raiz"
    assert plan.items == ()
    assert source_root.exists()


def test_plan_rechaza_destino_fuera_de_raiz(
    roots: tuple[Path, Path], tmp_path: Path
) -> None:
    source_root, _ = roots
    source = source_root / "a.txt"
    source.write_text("x", encoding="utf-8")

    plan = _plan(roots, source, tmp_path / "afuera" / "a.txt")

    assert not plan.ok
    assert plan.problems[0].code == "destino_fuera_de_raiz"


def test_plan_rechaza_origen_inexistente(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots

    plan = _plan(roots, source_root / "nope.txt", destination_root / "nope.txt")

    assert plan.problems[0].code == "no_existe"


def test_plan_rechaza_carpeta_como_origen(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots
    folder = source_root / "carpeta"
    folder.mkdir()

    plan = _plan(roots, folder, destination_root / "carpeta")

    assert plan.problems[0].code == "no_es_archivo"


def test_plan_rechaza_mismo_archivo(roots: tuple[Path, Path]) -> None:
    source_root, _ = roots
    source = source_root / "a.txt"
    source.write_text("x", encoding="utf-8")

    plan = _plan(roots, source, source)

    assert plan.problems[0].code == "mismo_archivo"


def test_rename_noclobber_mueve_cuando_el_destino_esta_libre(tmp_path: Path) -> None:
    source = tmp_path / "a.txt"
    destination = tmp_path / "b.txt"
    source.write_text("SRC", encoding="utf-8")

    safe_ops._rename_noclobber(source, destination)

    assert not source.exists()
    assert destination.read_text(encoding="utf-8") == "SRC"


def test_rename_noclobber_falla_si_el_destino_existe(tmp_path: Path) -> None:
    source = tmp_path / "a.txt"
    destination = tmp_path / "b.txt"
    source.write_text("SRC", encoding="utf-8")
    destination.write_text("DST", encoding="utf-8")

    with pytest.raises(FileExistsError):
        safe_ops._rename_noclobber(source, destination)

    # El pre-chequeo ve el archivo; en Windows, además, MoveFile falla solo.
    assert destination.read_text(encoding="utf-8") == "DST"
    assert source.read_text(encoding="utf-8") == "SRC"


def test_plan_rechaza_links(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots
    target = source_root / "real.txt"
    target.write_text("x", encoding="utf-8")
    link = source_root / "link.txt"
    try:
        link.symlink_to(target)
    except (OSError, NotImplementedError):
        pytest.skip("el entorno no permite crear links")

    plan = _plan(roots, link, destination_root / "link.txt")

    assert plan.problems[0].code == "es_link"


def _junction(link: Path, target: Path) -> None:
    """Crea un junction, que en Windows no requiere administrador."""
    completed = subprocess.run(
        ["cmd", "/c", "mklink", "/J", str(link), str(target)],
        capture_output=True,
        text=True,
        check=False,
    )
    if completed.returncode != 0:
        pytest.skip(f"no se pudo crear el junction: {completed.stderr}")


def test_plan_rechaza_un_junction_como_origen(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots
    target = source_root / "real"
    target.mkdir()
    link = source_root / "junction"
    _junction(link, target)

    plan = _plan(roots, link, destination_root / "junction")

    assert plan.problems[0].code == "es_link"


def test_plan_rechaza_lo_que_escapa_por_un_junction_intermedio(
    roots: tuple[Path, Path], tmp_path: Path
) -> None:
    source_root, destination_root = roots
    outside = tmp_path / "afuera"
    outside.mkdir()
    (outside / "secreto.txt").write_text("x", encoding="utf-8")
    link = source_root / "escape"
    _junction(link, outside)

    plan = _plan(roots, link / "secreto.txt", destination_root / "secreto.txt")

    assert plan.problems[0].code == "fuera_de_raiz"


def test_plan_conserva_el_hash_del_llamador(roots: tuple[Path, Path]) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("hola", encoding="utf-8")
    plan = plan_moves(
        [MoveRequest(source, destination_root / "a.txt", sha256="hash-conocido")],
        allowed_roots=list(roots),
    )

    assert plan.items[0].sha256 == "hash-conocido"


def test_apply_falla_si_el_archivo_cambio_desde_el_plan(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("original", encoding="utf-8")
    original = sha256_file(source).sha256
    plan = plan_moves(
        [MoveRequest(source, destination_root / "a.txt", sha256=original)],
        allowed_roots=list(roots),
    )
    source.write_text("editado", encoding="utf-8")

    result = apply_plan(conn, plan)

    assert result.applied == 0
    assert result.failed == 1
    assert source.read_text(encoding="utf-8") == "editado"
    assert not (destination_root / "a.txt").exists()
    item = journal.list_items(conn, result.operation_id)[0]
    assert item.status == "failed"
    assert "cambió" in (item.error or "")


def test_apply_mueve_y_registra(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("hola", encoding="utf-8")
    plan = _plan(roots, source, destination_root / "documentos" / "a.txt")

    result = apply_plan(conn, plan, kind="organize")

    destination = plan.items[0].destination
    assert result.applied == 1
    assert result.failed == 0
    assert not source.exists()
    assert destination.read_text(encoding="utf-8") == "hola"

    operation = journal.get_operation(conn, result.operation_id)
    assert operation.kind == "organize"
    assert operation.status == "applied"
    item = journal.list_items(conn, result.operation_id)[0]
    assert item.status == "applied"
    assert item.destination == destination
    assert item.size == 4


def test_apply_rechaza_el_plan_completo_si_hay_problemas(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    bueno = source_root / "bueno.txt"
    bueno.write_text("x", encoding="utf-8")

    plan = plan_moves(
        [
            MoveRequest(bueno, destination_root / "bueno.txt"),
            MoveRequest(source_root / "nope.txt", destination_root / "nope.txt"),
        ],
        allowed_roots=list(roots),
    )

    with pytest.raises(PlanRejected):
        apply_plan(conn, plan)

    assert bueno.exists()
    assert journal.list_operations(conn) == []


def test_apply_resuelve_la_colision_que_aparecio_despues_del_plan(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("hola", encoding="utf-8")
    plan = _plan(roots, source, destination_root / "a.txt")
    intruder = destination_root / "a.txt"
    intruder.write_text("intruso", encoding="utf-8")

    result = apply_plan(conn, plan)

    assert result.applied == 1
    assert intruder.read_text(encoding="utf-8") == "intruso"
    assert (destination_root / "a (1).txt").read_text(encoding="utf-8") == "hola"
    item = journal.list_items(conn, result.operation_id)[0]
    assert item.destination is not None
    assert item.destination.name == "a (1).txt"


def test_apply_sigue_con_el_resto_si_un_origen_desaparece(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    desaparece = source_root / "desaparece.txt"
    queda = source_root / "queda.txt"
    desaparece.write_text("x", encoding="utf-8")
    queda.write_text("y", encoding="utf-8")
    plan = plan_moves(
        [
            MoveRequest(desaparece, destination_root / "desaparece.txt"),
            MoveRequest(queda, destination_root / "queda.txt"),
        ],
        allowed_roots=list(roots),
    )
    desaparece.unlink()

    result = apply_plan(conn, plan)

    assert result.applied == 1
    assert result.failed == 1
    assert (destination_root / "queda.txt").read_text(encoding="utf-8") == "y"
    estado = {
        item.source.name: item.status
        for item in journal.list_items(conn, result.operation_id)
    }
    assert estado == {"desaparece.txt": "failed", "queda.txt": "applied"}


def test_undo_devuelve_el_archivo(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("hola", encoding="utf-8")
    plan = _plan(roots, source, destination_root / "a.txt")
    result = apply_plan(conn, plan)
    destination = plan.items[0].destination

    undo = undo_operation(conn, result.operation_id, allowed_roots=list(roots))

    assert undo.undone == 1
    assert undo.failed == 0
    assert source.read_text(encoding="utf-8") == "hola"
    assert not destination.exists()
    assert journal.get_operation(conn, result.operation_id).status == "undone"
    assert journal.list_items(conn, result.operation_id)[0].status == "undone"


def test_undo_falla_si_el_origen_esta_ocupado(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("hola", encoding="utf-8")
    plan = _plan(roots, source, destination_root / "a.txt")
    result = apply_plan(conn, plan)
    destination = plan.items[0].destination
    source.write_text("otra cosa", encoding="utf-8")

    undo = undo_operation(conn, result.operation_id, allowed_roots=list(roots))

    assert undo.undone == 0
    assert undo.failed == 1
    item = journal.list_items(conn, result.operation_id)[0]
    assert item.status == "applied"
    assert "ocupado" in (item.error or "")
    assert destination.exists()
    assert source.read_text(encoding="utf-8") == "otra cosa"


def test_camino_de_copia_verifica_y_borra_el_origen(
    conn: sqlite3.Connection, roots: tuple[Path, Path], monkeypatch
) -> None:
    monkeypatch.setattr(safe_ops, "_same_drive", lambda left, right: False)
    source_root, destination_root = roots
    source = source_root / "grande.bin"
    source.write_bytes(b"datos" * 1000)
    plan = _plan(roots, source, destination_root / "grande.bin")
    assert plan.items[0].action == "copy"

    result = apply_plan(conn, plan)

    destination = plan.items[0].destination
    assert result.applied == 1
    assert not source.exists()
    assert destination.read_bytes() == b"datos" * 1000
    item = journal.list_items(conn, result.operation_id)[0]
    assert item.sha256 == sha256_file(destination).sha256


def test_camino_de_copia_no_borra_la_ultima_copia_si_el_origen_desaparece(
    conn: sqlite3.Connection, roots: tuple[Path, Path], monkeypatch
) -> None:
    monkeypatch.setattr(safe_ops, "_same_drive", lambda left, right: False)
    source_root, destination_root = roots
    source = source_root / "a.bin"
    source.write_bytes(b"datos")
    destination = destination_root / "a.bin"
    plan = _plan(roots, source, destination)
    real_copy = safe_ops._copy_verified

    def copia_y_borra_el_origen(origen: Path, destino: Path):
        result = real_copy(origen, destino)
        origen.unlink()  # simula el borrado externo entre copiar y borrar
        return result

    monkeypatch.setattr(safe_ops, "_copy_verified", copia_y_borra_el_origen)

    result = apply_plan(conn, plan)

    assert result.applied == 1
    assert result.failed == 0
    assert not source.exists()
    assert destination.read_bytes() == b"datos"


def test_camino_de_copia_no_sobrescribe_si_el_destino_aparece(
    conn: sqlite3.Connection, roots: tuple[Path, Path], monkeypatch
) -> None:
    monkeypatch.setattr(safe_ops, "_same_drive", lambda left, right: False)
    source_root, destination_root = roots
    source = source_root / "a.bin"
    source.write_bytes(b"datos")
    destination = destination_root / "a.bin"
    plan = _plan(roots, source, destination)

    real_sha256_file = safe_ops.sha256_file

    def sha256_que_crea_intruso(path: Path):
        if path.name.startswith(f".{destination.name}."):
            destination.write_text("intruso", encoding="utf-8")
        return real_sha256_file(path)

    monkeypatch.setattr(safe_ops, "sha256_file", sha256_que_crea_intruso)

    result = apply_plan(conn, plan)

    assert result.applied == 0
    assert result.failed == 1
    assert destination.read_text(encoding="utf-8") == "intruso"
    assert source.read_bytes() == b"datos"
    assert journal.list_items(conn, result.operation_id)[0].status == "failed"


def test_undo_de_una_copia_pendiente_conserva_las_dos_copias(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    destination = destination_root / "a.txt"
    source.write_text("igual", encoding="utf-8")
    destination.write_text("igual", encoding="utf-8")
    operation_id = journal.create_operation(
        conn, "move", items=[journal.NewItem(source=source, destination=destination)]
    )
    journal.reconcile(conn)
    assert journal.list_items(conn, operation_id)[0].status == "delete_pending"

    undo = undo_operation(conn, operation_id, allowed_roots=list(roots))

    assert undo.undone == 1
    assert source.read_text(encoding="utf-8") == "igual"
    assert destination.read_text(encoding="utf-8") == "igual"
    assert journal.list_items(conn, operation_id)[0].status == "undone"
    assert "conservada" in (journal.get_operation(conn, operation_id).note or "")


def test_undo_de_copia_pendiente_sin_origen_la_deja_definitiva(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    destination = destination_root / "a.txt"
    source.write_text("igual", encoding="utf-8")
    destination.write_text("igual", encoding="utf-8")
    operation_id = journal.create_operation(
        conn, "move", items=[journal.NewItem(source=source, destination=destination)]
    )
    journal.reconcile(conn)
    source.unlink()

    undo = undo_operation(conn, operation_id, allowed_roots=list(roots))

    assert undo.undone == 0
    assert undo.failed == 0
    assert destination.read_text(encoding="utf-8") == "igual"
    item = journal.list_items(conn, operation_id)[0]
    assert item.status == "applied"
    assert "definitiva" in (item.error or "")
    assert journal.get_operation(conn, operation_id).status == "applied"


def test_undo_de_una_copia_pendiente_no_toca_si_no_coincide(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    destination = destination_root / "a.txt"
    source.write_text("igual", encoding="utf-8")
    destination.write_text("igual", encoding="utf-8")
    operation_id = journal.create_operation(
        conn, "move", items=[journal.NewItem(source=source, destination=destination)]
    )
    journal.reconcile(conn)
    destination.write_text("distinto", encoding="utf-8")

    undo = undo_operation(conn, operation_id, allowed_roots=list(roots))

    assert undo.undone == 0
    assert undo.failed == 1
    assert destination.read_text(encoding="utf-8") == "distinto"
    assert journal.list_items(conn, operation_id)[0].status == "delete_pending"


def test_undo_no_mueve_si_el_archivo_cambio(
    conn: sqlite3.Connection, roots: tuple[Path, Path]
) -> None:
    source_root, destination_root = roots
    source = source_root / "a.txt"
    source.write_text("original", encoding="utf-8")
    plan = _plan(roots, source, destination_root / "a.txt", hash_sources=True)
    result = apply_plan(conn, plan)
    destination = plan.items[0].destination
    destination.write_text("editado", encoding="utf-8")

    undo = undo_operation(conn, result.operation_id, allowed_roots=list(roots))

    assert undo.undone == 0
    assert undo.failed == 1
    assert destination.read_text(encoding="utf-8") == "editado"
    item = journal.list_items(conn, result.operation_id)[0]
    assert item.status == "applied"
    assert "cambió" in (item.error or "")


def test_copia_verificada_sin_borrar_origen_queda_pendiente(
    conn: sqlite3.Connection, roots: tuple[Path, Path], monkeypatch
) -> None:
    monkeypatch.setattr(safe_ops, "_same_drive", lambda left, right: False)
    source_root, destination_root = roots
    source = source_root / "a.bin"
    source.write_bytes(b"datos")
    destination = destination_root / "a.bin"
    plan = _plan(roots, source, destination)
    real_unlink = Path.unlink

    def unlink_que_falla(self, *args, **kwargs):
        if self in {source, destination}:
            raise PermissionError(13, "bloqueado", str(self))
        return real_unlink(self, *args, **kwargs)

    monkeypatch.setattr(Path, "unlink", unlink_que_falla)

    result = apply_plan(conn, plan)

    assert result.applied == 0
    assert result.pending_delete == 1
    assert result.failed == 0
    item = journal.list_items(conn, result.operation_id)[0]
    assert item.status == "delete_pending"
    assert item.sha256 is not None
    assert source.exists()
    assert destination.exists()
    assert journal.get_operation(conn, result.operation_id).status == "applied"
