from collections.abc import Iterator
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from types import SimpleNamespace

import pytest
from fastapi.testclient import TestClient

from filekeeper import main
from filekeeper.config import Settings
from filekeeper.core import journal
from filekeeper.db import connect, init_db
from filekeeper.main import create_app


@pytest.fixture
def settings(tmp_path: Path) -> Settings:
    return Settings(
        data_dir=tmp_path,
        db_path=tmp_path / "fk.db",
        downloads_root=tmp_path / "Descargas",
    )


@pytest.fixture
def client(settings: Settings) -> Iterator[TestClient]:
    with TestClient(create_app(settings), base_url="http://127.0.0.1") as test_client:
        yield test_client


def test_settings_expone_las_raices(client: TestClient, settings: Settings) -> None:
    response = client.get("/api/settings")

    assert response.status_code == 200
    body = response.json()
    assert body["app"] == "FileKeeper"
    assert body["downloads_root"] == str(settings.downloads_root.resolve())
    assert body["destination_root"] == str(
        (settings.downloads_root / "Clasificado").resolve()
    )


def test_operations_vacio(client: TestClient) -> None:
    response = client.get("/api/operations")

    assert response.status_code == 200
    assert response.json() == []


def test_rechaza_un_host_desconocido(client: TestClient) -> None:
    response = client.get("/api/operations", headers={"Host": "evil.example"})

    assert response.status_code == 400
    assert response.text == "Invalid host header"


def test_operation_inexistente(client: TestClient) -> None:
    response = client.get("/api/operations/99")

    assert response.status_code == 404
    assert "99" in response.json()["detail"]


def test_operations_lista_y_detalle(
    client: TestClient, settings: Settings, tmp_path: Path
) -> None:
    conn = connect(settings.db_path)
    init_db(conn)
    operation_id = journal.create_operation(
        conn,
        "organize",
        items=[
            journal.NewItem(
                source=tmp_path / "a.txt",
                destination=tmp_path / "b.txt",
                size=3,
                sha256="abc",
            )
        ],
        note="prueba",
    )
    journal.set_operation_status(conn, operation_id, "applied")
    journal.mark_item(conn, journal.list_items(conn, operation_id)[0].id, "applied")
    conn.close()

    listado = client.get("/api/operations").json()
    detalle = client.get(f"/api/operations/{operation_id}").json()

    assert len(listado) == 1
    assert listado[0]["id"] == operation_id
    assert listado[0]["status"] == "applied"
    assert listado[0]["note"] == "prueba"
    assert detalle["items"][0]["source"] == str(tmp_path / "a.txt")
    assert detalle["items"][0]["sha256"] == "abc"
    assert detalle["items"][0]["status"] == "applied"


def test_operations_filtra_por_estado(
    client: TestClient, settings: Settings
) -> None:
    conn = connect(settings.db_path)
    init_db(conn)
    applied = journal.create_operation(conn, "move")
    journal.set_operation_status(conn, applied, "applied")
    journal.create_operation(conn, "move")
    conn.close()

    aplicadas = client.get("/api/operations", params={"status": "applied"}).json()

    assert [operation["id"] for operation in aplicadas] == [applied]


def test_la_conexion_del_pedido_se_puede_usar_en_otro_hilo(
    settings: Settings,
) -> None:
    """FastAPI crea la dependencia y ejecuta el endpoint en hilos distintos.

    La conexión se abre en un hilo del threadpool y se usa en otro, así que no
    puede quedarse con `check_same_thread=True`.
    """
    request = SimpleNamespace(
        app=SimpleNamespace(state=SimpleNamespace(settings=settings))
    )
    journal.open_journal(settings).close()
    dependency = main._request_connection(request)
    conn = next(dependency)
    try:
        with ThreadPoolExecutor(max_workers=1) as pool:
            row = pool.submit(conn.execute, "SELECT 1").result()
        assert row.fetchone()[0] == 1
    finally:
        dependency.close()


def test_la_api_reconcilia_el_journal_al_arrancar(tmp_path: Path) -> None:
    settings = Settings(
        data_dir=tmp_path, db_path=tmp_path / "fk.db", downloads_root=tmp_path
    )
    destination = tmp_path / "destino.txt"
    destination.write_text("x", encoding="utf-8")
    conn = connect(settings.db_path)
    init_db(conn)
    operation_id = journal.create_operation(
        conn,
        "move",
        items=[journal.NewItem(source=tmp_path / "origen.txt", destination=destination)],
    )
    conn.close()

    with TestClient(create_app(settings), base_url="http://127.0.0.1") as client:
        detalle = client.get(f"/api/operations/{operation_id}").json()

    assert detalle["status"] == "applied"
    assert detalle["items"][0]["status"] == "applied"
