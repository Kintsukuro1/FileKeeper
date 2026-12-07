import sqlite3
from collections.abc import Iterator
from pathlib import Path

import pytest

from filekeeper.config import Settings
from filekeeper.core import journal
from filekeeper.db import connect, init_db


@pytest.fixture
def conn(tmp_path: Path) -> Iterator[sqlite3.Connection]:
    connection = connect(tmp_path / "journal.db")
    init_db(connection)
    yield connection
    connection.close()


def test_create_operation_registra_items_planned(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    operation_id = journal.create_operation(
        conn,
        "move",
        items=[
            journal.NewItem(
                source=tmp_path / "origen.txt",
                destination=tmp_path / "destino.txt",
                size=3,
                sha256="abc",
            )
        ],
        note="prueba",
    )

    operation = journal.get_operation(conn, operation_id)
    items = journal.list_items(conn, operation_id)

    assert operation.status == "planned"
    assert operation.note == "prueba"
    assert operation.applied_at is None
    assert len(items) == 1
    assert items[0].status == "planned"
    assert items[0].source == tmp_path / "origen.txt"
    assert items[0].destination == tmp_path / "destino.txt"
    assert items[0].size == 3


def test_mark_item_confirma_y_limpia_el_error(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    operation_id = journal.create_operation(
        conn, "move", items=[journal.NewItem(source=tmp_path / "a.txt")]
    )
    item = journal.list_items(conn, operation_id)[0]

    journal.mark_item(conn, item.id, "failed", error="bloqueado")
    assert journal.list_items(conn, operation_id)[0].error == "bloqueado"

    journal.mark_item(
        conn, item.id, "applied", size=10, sha256="def", error=None
    )
    item = journal.list_items(conn, operation_id)[0]

    assert item.status == "applied"
    assert item.size == 10
    assert item.sha256 == "def"
    assert item.error is None


def test_mark_item_rechaza_estado_invalido(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    operation_id = journal.create_operation(
        conn, "move", items=[journal.NewItem(source=tmp_path / "a.txt")]
    )
    item = journal.list_items(conn, operation_id)[0]

    with pytest.raises(ValueError):
        journal.mark_item(conn, item.id, "inventado")


def test_set_operation_status_conserva_los_timestamps(
    conn: sqlite3.Connection,
) -> None:
    operation_id = journal.create_operation(conn, "move")

    journal.set_operation_status(conn, operation_id, "applied", note="ok")
    operation = journal.get_operation(conn, operation_id)
    assert operation.status == "applied"
    assert operation.applied_at is not None
    assert operation.note == "ok"

    journal.set_operation_status(conn, operation_id, "undone")
    operation = journal.get_operation(conn, operation_id)
    assert operation.status == "undone"
    assert operation.undone_at is not None
    assert operation.applied_at is not None


def test_get_operation_inexistente(conn: sqlite3.Connection) -> None:
    with pytest.raises(LookupError):
        journal.get_operation(conn, 999)


def test_reconcile_marca_aplicado_lo_que_ya_se_movio(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    source = tmp_path / "origen.txt"
    destination = tmp_path / "destino.txt"
    destination.write_text("x", encoding="utf-8")
    operation_id = journal.create_operation(
        conn,
        "move",
        items=[journal.NewItem(source=source, destination=destination, size=1)],
    )

    touched = journal.reconcile(conn)

    assert touched == [operation_id]
    item = journal.list_items(conn, operation_id)[0]
    assert item.status == "applied"
    operation = journal.get_operation(conn, operation_id)
    assert operation.status == "applied"
    assert "1 de 1" in (operation.note or "")


def test_reconcile_marca_fallido_lo_que_nunca_se_movio(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    source = tmp_path / "origen.txt"
    source.write_text("x", encoding="utf-8")
    operation_id = journal.create_operation(
        conn,
        "move",
        items=[journal.NewItem(source=source, destination=tmp_path / "destino.txt")],
    )

    journal.reconcile(conn)

    item = journal.list_items(conn, operation_id)[0]
    assert item.status == "failed"
    assert "no se aplicó" in (item.error or "")
    assert source.exists()
    assert journal.get_operation(conn, operation_id).status == "failed"


def test_reconcile_detecta_ambiguedad(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    source = tmp_path / "origen.txt"
    destination = tmp_path / "destino.txt"
    source.write_text("x", encoding="utf-8")
    destination.write_text("y", encoding="utf-8")
    operation_id = journal.create_operation(
        conn, "move", items=[journal.NewItem(source=source, destination=destination)]
    )

    journal.reconcile(conn)

    item = journal.list_items(conn, operation_id)[0]
    assert item.status == "failed"
    assert "existen" in (item.error or "")


def test_reconcile_no_marca_delete_pending_si_el_hash_no_coincide(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    source = tmp_path / "origen.txt"
    destination = tmp_path / "destino.txt"
    source.write_text("igual", encoding="utf-8")
    destination.write_text("igual", encoding="utf-8")
    operation_id = journal.create_operation(
        conn,
        "move",
        items=[
            journal.NewItem(
                source=source, destination=destination, sha256="hash-de-otro-archivo"
            )
        ],
    )

    journal.reconcile(conn)

    item = journal.list_items(conn, operation_id)[0]
    assert item.status == "failed"
    assert "no coinciden" in (item.error or "")


def test_reconcile_no_marca_aplicado_si_el_destino_no_coincide(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    destination = tmp_path / "destino.txt"
    destination.write_text("otro", encoding="utf-8")
    operation_id = journal.create_operation(
        conn,
        "move",
        items=[
            journal.NewItem(
                source=tmp_path / "origen.txt",
                destination=destination,
                sha256="hash-esperado",
            )
        ],
    )

    journal.reconcile(conn)

    item = journal.list_items(conn, operation_id)[0]
    assert item.status == "failed"
    assert "no coincide con el hash registrado" in (item.error or "")


def test_reconcile_no_toca_operaciones_ya_aplicadas(
    conn: sqlite3.Connection, tmp_path: Path
) -> None:
    operation_id = journal.create_operation(
        conn, "move", items=[journal.NewItem(source=tmp_path / "origen.txt")]
    )
    journal.set_operation_status(conn, operation_id, "applied")

    assert journal.reconcile(conn) == []


def test_open_journal_crea_la_base_y_reconcilia(tmp_path: Path) -> None:
    settings = Settings(
        data_dir=tmp_path, db_path=tmp_path / "filekeeper.db", downloads_root=tmp_path
    )
    source = tmp_path / "origen.txt"
    destination = tmp_path / "destino.txt"
    destination.write_text("x", encoding="utf-8")

    previous = connect(settings.db_path)
    init_db(previous)
    operation_id = journal.create_operation(
        previous,
        "move",
        items=[journal.NewItem(source=source, destination=destination)],
    )
    previous.close()

    conn = journal.open_journal(settings)
    try:
        assert journal.get_operation(conn, operation_id).status == "applied"
    finally:
        conn.close()
