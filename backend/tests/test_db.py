from pathlib import Path

from filekeeper.db import connect, init_db


def test_init_db_creates_tables(tmp_path: Path) -> None:
    conn = connect(tmp_path / "test.db")
    init_db(conn)

    tables = {
        row["name"]
        for row in conn.execute(
            "SELECT name FROM sqlite_master WHERE type = 'table'"
        )
    }
    assert {"operations", "operation_items", "scans"} <= tables
    conn.close()


def test_operation_roundtrip(tmp_path: Path) -> None:
    conn = connect(tmp_path / "test.db")
    init_db(conn)

    cursor = conn.execute(
        "INSERT INTO operations (kind, status, created_at) VALUES (?, ?, ?)",
        ("move", "planned", "2026-12-07T00:00:00Z"),
    )
    operation_id = cursor.lastrowid
    conn.execute(
        "INSERT INTO operation_items (operation_id, source, status) VALUES (?, ?, ?)",
        (operation_id, "a.txt", "planned"),
    )
    conn.commit()

    operation = conn.execute(
        "SELECT kind, status FROM operations WHERE id = ?", (operation_id,)
    ).fetchone()
    item = conn.execute(
        "SELECT source, status FROM operation_items WHERE operation_id = ?",
        (operation_id,),
    ).fetchone()

    assert operation["kind"] == "move"
    assert operation["status"] == "planned"
    assert item["source"] == "a.txt"
    assert item["status"] == "planned"
    conn.close()
