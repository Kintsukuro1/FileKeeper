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
    downloads = tmp_path / "Descargas"
    downloads.mkdir()
    return Settings(
        data_dir=tmp_path,
        db_path=tmp_path / "fk.db",
        downloads_root=downloads,
    )


@pytest.fixture
def client(settings: Settings) -> Iterator[TestClient]:
    with TestClient(create_app(settings), base_url="http://127.0.0.1") as test_client:
        yield test_client


def _auth(settings: Settings) -> dict[str, str]:
    token = (settings.data_dir / "token").read_text(encoding="utf-8").strip()
    return {"X-FileKeeper-Token": token}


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


def test_escritura_sin_token_da_401(
    client: TestClient, settings: Settings
) -> None:
    pdf = settings.downloads_root / "factura.pdf"
    pdf.write_text("x", encoding="utf-8")

    response = client.post("/api/organize/plan", json={})

    assert response.status_code == 401
    assert pdf.exists()


def test_escritura_con_token_invalido_da_401(client: TestClient) -> None:
    response = client.post(
        "/api/organize/plan",
        json={},
        headers={"X-FileKeeper-Token": "no-es-el-token"},
    )

    assert response.status_code == 401


def test_plan_devuelve_items_y_no_mueve(
    client: TestClient, settings: Settings
) -> None:
    pdf = settings.downloads_root / "factura.pdf"
    pdf.write_text("x", encoding="utf-8")

    response = client.post("/api/organize/plan", json={}, headers=_auth(settings))

    assert response.status_code == 200
    body = response.json()
    assert body["root"] == str(settings.downloads_root.resolve())
    assert [Path(item["source"]) for item in body["items"]] == [pdf.resolve()]
    assert body["items"][0]["destination"].endswith("factura.pdf")
    assert body["problems"] == []
    assert pdf.exists()
    assert not (settings.downloads_root / "Clasificado").exists()
    assert client.get("/api/operations").json() == []


def test_aplicar_sin_confirmar_no_mueve(
    client: TestClient, settings: Settings
) -> None:
    pdf = settings.downloads_root / "factura.pdf"
    pdf.write_text("x", encoding="utf-8")

    response = client.post(
        "/api/organize/apply", json={}, headers=_auth(settings)
    )

    assert response.status_code == 400
    assert pdf.exists()
    assert client.get("/api/operations").json() == []


def test_aplicar_y_deshacer(client: TestClient, settings: Settings) -> None:
    pdf = settings.downloads_root / "factura.pdf"
    pdf.write_text("x", encoding="utf-8")

    response = client.post(
        "/api/organize/apply",
        json={"confirm": True},
        headers=_auth(settings),
    )

    assert response.status_code == 200
    body = response.json()
    assert body["applied"] == 1
    operation_id = body["operation_id"]
    detail = client.get(f"/api/operations/{operation_id}").json()
    destination = Path(detail["items"][0]["destination"])
    assert destination.exists()
    assert not pdf.exists()

    undo = client.post(
        f"/api/operations/{operation_id}/undo", headers=_auth(settings)
    )

    assert undo.status_code == 200
    assert undo.json()["undone"] == 1
    assert pdf.exists()
    assert not destination.exists()


def test_plan_de_ruta_inexistente_da_404(
    client: TestClient, settings: Settings
) -> None:
    response = client.post(
        "/api/organize/plan",
        json={"path": str(settings.downloads_root / "nope.txt")},
        headers=_auth(settings),
    )

    assert response.status_code == 404


def test_plan_fuera_de_raiz_devuelve_problema(
    client: TestClient, settings: Settings
) -> None:
    outside = settings.data_dir / "afuera.txt"
    outside.write_text("x", encoding="utf-8")

    response = client.post(
        "/api/organize/plan",
        json={"path": str(outside)},
        headers=_auth(settings),
    )

    assert response.status_code == 200
    assert response.json()["problems"][0]["code"] == "fuera_de_raiz"
    assert outside.exists()


def test_aplicar_con_problemas_da_400(
    client: TestClient, settings: Settings
) -> None:
    outside = settings.data_dir / "afuera.txt"
    outside.write_text("x", encoding="utf-8")

    response = client.post(
        "/api/organize/apply",
        json={"path": str(outside), "confirm": True},
        headers=_auth(settings),
    )

    assert response.status_code == 400
    assert outside.exists()
    assert client.get("/api/operations").json() == []


def test_undo_inexistente_da_404(
    client: TestClient, settings: Settings
) -> None:
    response = client.post(
        "/api/operations/99/undo", headers=_auth(settings)
    )

    assert response.status_code == 404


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
