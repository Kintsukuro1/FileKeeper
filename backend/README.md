# Backend

FastAPI + SQLite. Python 3.13 vía `uv`.

```powershell
uv sync
uv run pytest
uv run filekeeper scan C:\Users\Felipe\Downloads
uv run filekeeper organize
uv run filekeeper organize --apply
uv run filekeeper undo 1
uv run uvicorn filekeeper.main:app --reload --port 8765
```

## Mapa

- `src/filekeeper/core/inventory.py`: recorrido de solo lectura.
- `src/filekeeper/core/rules.py`: clasificación por extensión.
- `src/filekeeper/core/hashing.py`: SHA-256 en streaming.
- `src/filekeeper/core/duplicates.py`: grupos por tamaño y SHA-256.
- `src/filekeeper/core/journal.py`: operaciones, items y reconciliación al abrir.
- `src/filekeeper/core/safe_ops.py`: plan, apply y undo; nunca sobrescribe.
- `src/filekeeper/modules/downloads/organize.py`: reglas de destino de la bandeja.
- `src/filekeeper/db.py`: esquema SQLite.
- `src/filekeeper/cli.py`: comandos `scan`, `organize` y `undo`.
- `src/filekeeper/main.py`: API mínima.

## Configuración

Todo por variables de entorno:

- `FILEKEEPER_DOWNLOADS_ROOT`: raíz vigilada (default `%USERPROFILE%\Downloads`).
- `FILEKEEPER_DESTINATION_ROOT`: default `<raíz>\Clasificado`.
- `FILEKEEPER_REVIEW_ROOT`: default `<raíz>\Revisar`.
- `FILEKEEPER_DATA_DIR`: default `data/` del repo.
- `FILEKEEPER_DB_PATH`: default `<data>/filekeeper.db`.

`organize` sin `--apply` no mueve nada. `--apply` registra la operación y
`filekeeper undo <id>` la deshace. Si aplicaste con `--root`, pasá la misma
raíz a `undo`.

Antes de planificar, `organize` compara los archivos de la bandeja contra
`Clasificado` para detectar duplicados exactos. Se conserva la copia ya
clasificada (o la más antigua del lote) y el resto va a `Revisar/Duplicados/`.
Con `--skip-destination` esa comparación se saltea.

## API

De solo lectura: la escritura espera el token local.

```text
GET /health
GET /api/settings
GET /api/operations?limit=50&status=applied
GET /api/operations/{id}
```

Al arrancar se abre el journal y se reconcilian las operaciones pendientes.
Cada pedido abre su propia conexión SQLite. La API solo acepta `Host`
`127.0.0.1`, `localhost` o `[::1]`: una página remota que apunte a loopback
recibe 400.
