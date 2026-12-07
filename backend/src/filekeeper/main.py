"""API mínima. Todavía no expone operaciones de escritura."""

from fastapi import FastAPI

from .config import get_settings

app = FastAPI(title="FileKeeper", version="0.1.0")


@app.get("/health")
def health() -> dict[str, str]:
    return {"status": "ok", "app": get_settings().app_name}
