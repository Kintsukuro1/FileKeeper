# Backend

FastAPI + SQLite. Python 3.13 vía `uv`.

```powershell
uv sync
uv run pytest
uv run filekeeper scan C:\Users\Felipe\Downloads
uv run uvicorn filekeeper.main:app --reload --port 8765
```

## Mapa

- `src/filekeeper/core/inventory.py`: recorrido de solo lectura.
- `src/filekeeper/core/rules.py`: clasificación por extensión.
- `src/filekeeper/db.py`: esquema SQLite.
- `src/filekeeper/cli.py`: comando `scan`.
- `src/filekeeper/main.py`: API mínima.

No hay operaciones de escritura todavía.
