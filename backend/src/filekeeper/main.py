"""API local. Lectura abierta con Host validado; escritura con token local."""

from __future__ import annotations

import secrets
import sqlite3
from collections.abc import AsyncIterator, Iterator, Sequence
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Annotated

from fastapi import Depends, FastAPI, Header, HTTPException, Query, Request
from pydantic import BaseModel
from starlette.middleware.trustedhost import TrustedHostMiddleware

from .config import Settings, get_settings
from .core import journal
from .core.safe_ops import apply_plan, undo_operation
from .db import connect
from .modules.downloads.organize import (
    OrganizeConfig,
    OrganizePlan,
    plan_organize,
)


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
TokenHeader = Annotated[str | None, Header(alias="X-FileKeeper-Token")]


def _load_or_create_token(path: Path) -> str:
    path.parent.mkdir(parents=True, exist_ok=True)
    token = ""
    try:
        token = path.read_text(encoding="utf-8").strip()
    except FileNotFoundError:
        pass
    if not token:
        token = secrets.token_urlsafe(32)
        path.write_text(token + "\n", encoding="utf-8")
    return token


def _require_token(request: Request, token: TokenHeader = None) -> None:
    expected: str = request.app.state.token
    if token is None or not secrets.compare_digest(token, expected):
        raise HTTPException(status_code=401, detail="token inválido")


class OrganizeRequest(BaseModel):
    path: str | None = None
    recursive: bool = False
    include_archive: bool = True
    confirm: bool = False


def create_app(settings: Settings | None = None) -> FastAPI:
    resolved = settings or get_settings()

    @asynccontextmanager
    async def lifespan(app: FastAPI) -> AsyncIterator[None]:
        app.state.settings = resolved
        app.state.token = _load_or_create_token(resolved.data_dir / "token")
        app.state.organize = OrganizeConfig.from_settings(resolved)
        startup = journal.open_journal(resolved)
        startup.close()
        yield

    app = FastAPI(title="FileKeeper", version="0.1.0", lifespan=lifespan)
    # Sin esto, una página remota puede apuntar su DNS a 127.0.0.1 y leer la API
    # local. El token cubre la escritura; esto cubre la lectura.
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

    @app.post("/api/organize/plan", dependencies=[Depends(_require_token)])
    def api_organize_plan(
        body: OrganizeRequest, request: Request
    ) -> dict[str, object]:
        config: OrganizeConfig = request.app.state.organize
        return _plan_payload(_plan_for(body, config), config)

    @app.post("/api/organize/apply", dependencies=[Depends(_require_token)])
    def api_organize_apply(
        body: OrganizeRequest, request: Request, conn: DbConnection
    ) -> dict[str, object]:
        config: OrganizeConfig = request.app.state.organize
        if not body.confirm:
            raise HTTPException(
                status_code=400, detail="confirmá la operación para aplicarla"
            )
        snapshot = _plan_for(body, config)
        if snapshot.plan.problems:
            raise HTTPException(
                status_code=400,
                detail={
                    "message": "el plan tiene problemas",
                    "problems": [
                        {
                            "source": str(problem.source),
                            "code": problem.code,
                            "message": problem.message,
                        }
                        for problem in snapshot.plan.problems
                    ],
                },
            )
        if not snapshot.plan.items:
            raise HTTPException(
                status_code=400, detail="no hay archivos para organizar"
            )

        result = apply_plan(
            conn,
            snapshot.plan,
            kind="organize",
            note=f"api organize {config.watch_root}",
        )
        return {
            "operation_id": result.operation_id,
            "applied": result.applied,
            "failed": result.failed,
            "pending_delete": result.pending_delete,
            "errors": _errors_payload(result.errors),
        }

    @app.post(
        "/api/operations/{operation_id}/undo",
        dependencies=[Depends(_require_token)],
    )
    def api_undo(
        operation_id: int, request: Request, conn: DbConnection
    ) -> dict[str, object]:
        config: OrganizeConfig = request.app.state.organize
        try:
            result = undo_operation(
                conn, operation_id, allowed_roots=config.allowed_roots
            )
        except LookupError as exc:
            raise HTTPException(status_code=404, detail=str(exc)) from exc
        return {
            "operation_id": result.operation_id,
            "undone": result.undone,
            "failed": result.failed,
            "errors": _errors_payload(result.errors),
        }

    return app


def _plan_for(body: OrganizeRequest, config: OrganizeConfig) -> OrganizePlan:
    path = Path(body.path) if body.path else config.watch_root
    try:
        return plan_organize(
            path,
            config,
            recursive=body.recursive,
            archive=() if not body.include_archive else None,
        )
    except FileNotFoundError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc
    except (NotADirectoryError, ValueError) as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


def _plan_payload(
    snapshot: OrganizePlan, config: OrganizeConfig
) -> dict[str, object]:
    by_source = {decision.entry.path: decision for decision in snapshot.decisions}
    keeper_of = {
        path: group.keeper
        for group in snapshot.duplicates.groups
        for path in group.copies
    }
    items = []
    for item in snapshot.plan.items:
        decision = by_source.get(item.source)
        items.append(
            {
                "source": str(item.source),
                "destination": str(item.destination),
                "size": item.size,
                "action": item.action,
                "sha256": item.sha256,
                "category": decision.category if decision else None,
                "flags": list(decision.flags) if decision else [],
                "warnings": list(item.warnings),
                "duplicate_of": (
                    str(keeper_of[item.source]) if item.source in keeper_of else None
                ),
            }
        )
    return {
        "root": str(config.watch_root),
        "items": items,
        "problems": [
            {
                "source": str(problem.source),
                "code": problem.code,
                "message": problem.message,
            }
            for problem in snapshot.plan.problems
        ],
        "skipped": [
            {"path": str(item.path), "reason": item.reason}
            for item in snapshot.skipped
        ],
        "total_bytes": snapshot.plan.total_bytes,
        "copied_bytes": snapshot.plan.copied_bytes,
        "hashed": snapshot.duplicates.hashed,
        "duplicate_groups": [
            {
                "keeper": str(group.keeper),
                "copies": [str(path) for path in group.copies],
                "size": group.size,
            }
            for group in snapshot.duplicates.groups
        ],
    }


def _errors_payload(
    errors: Sequence[tuple[Path, str]],
) -> list[dict[str, str]]:
    return [
        {"source": str(source), "message": message} for source, message in errors
    ]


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
