"""API local. El journal se abre, se reconcilia y se consulta.

Por ahora es de solo lectura: los endpoints que mueven archivos necesitan antes
el token local, para que ninguna página abierta en el navegador pueda llamarlos.
"""

from __future__ import annotations

import sqlite3
from collections.abc import AsyncIterator, Iterator
from contextlib import asynccontextmanager
from typing import Annotated

from fastapi import Depends, FastAPI, HTTPException, Query, Request
from starlette.middleware.trustedhost import TrustedHostMiddleware

from .config import Settings, get_settings
from .core import journal
from .db import connect
from .modules.downloads.organize import OrganizeConfig


def _request_connection(request: Request) -> Iterator[sqlite3.Connection]:
    """Una conexión por pedido: SQLite es barato en WAL y evita hilos compartidos.

    FastAPI abre esta dependencia en un hilo del threadpool y ejecuta el endpoint
    en otro, así que `check_same_thread` tiene que quedar en False. Cada pedido
    tiene su propia conexión: no hay uso simultáneo.
    """
    conn = connect(request.app.state.settings.db_path, check_same_thread=False)
    try:
        yield conn
    finally:
        conn.close()


DbConnection = Annotated[sqlite3.Connection, Depends(_request_connection)]


def create_app(settings: Settings | None = None) -> FastAPI:
    resolved = settings or get_settings()

    @asynccontextmanager
    async def lifespan(app: FastAPI) -> AsyncIterator[None]:
        app.state.settings = resolved
        startup = journal.open_journal(resolved)
        startup.close()
        yield

    app = FastAPI(title="FileKeeper", version="0.1.0", lifespan=lifespan)
    # Sin esto, una página remota puede apuntar su DNS a 127.0.0.1 y leer la API
    # local. El token cubrirá la escritura; esto cubre la lectura.
    app.add_middleware(
        TrustedHostMiddleware,
        allowed_hosts=["127.0.0.1", "localhost", "[::1]"],
    )

    @app.get("/health")
    def health() -> dict[str, str]:
        return {"status": "ok", "app": resolved.app_name}

    @app.get("/api/settings")
    def api_settings() -> dict[str, str]:
        config = OrganizeConfig.from_settings(resolved)
        return {
            "app": resolved.app_name,
            "downloads_root": str(config.watch_root),
            "destination_root": str(config.destination_root),
            "review_root": str(config.review_root),
            "data_dir": str(resolved.data_dir),
        }

    @app.get("/api/operations")
    def api_operations(
        conn: DbConnection,
        limit: Annotated[int, Query(ge=1, le=500)] = 50,
        status: str | None = None,
    ) -> list[dict[str, object]]:
        return [
            _operation_payload(operation)
            for operation in journal.list_operations(conn, limit=limit, status=status)
        ]

    @app.get("/api/operations/{operation_id}")
    def api_operation(
        operation_id: int, conn: DbConnection
    ) -> dict[str, object]:
        try:
            operation = journal.get_operation(conn, operation_id)
        except LookupError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        payload = _operation_payload(operation)
        payload["items"] = [
            _item_payload(item) for item in journal.list_items(conn, operation_id)
        ]
        return payload

    return app


def _operation_payload(operation: journal.Operation) -> dict[str, object]:
    return {
        "id": operation.id,
        "kind": operation.kind,
        "status": operation.status,
        "created_at": operation.created_at,
        "applied_at": operation.applied_at,
        "undone_at": operation.undone_at,
        "note": operation.note,
    }


def _item_payload(item: journal.OperationItem) -> dict[str, object]:
    return {
        "id": item.id,
        "source": str(item.source),
        "destination": str(item.destination) if item.destination else None,
        "size": item.size,
        "sha256": item.sha256,
        "status": item.status,
        "error": item.error,
    }


app = create_app()
