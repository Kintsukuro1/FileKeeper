from pathlib import Path

from fastapi.testclient import TestClient

from filekeeper.config import Settings
from filekeeper.main import create_app


def test_health(tmp_path: Path) -> None:
    settings = Settings(
        data_dir=tmp_path, db_path=tmp_path / "fk.db", downloads_root=tmp_path / "Descargas"
    )
    with TestClient(create_app(settings), base_url="http://127.0.0.1") as client:
        response = client.get("/health")

    assert response.status_code == 200
    assert response.json() == {"status": "ok", "app": "FileKeeper"}
