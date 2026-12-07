# FileKeeper

Aplicación local para ordenar descargas y limpiar disco sin borrar a ciegas.
Nace de las ideas 28 y 29 de `Desktop/ideas.md`.

## Una app, dos módulos

- **Bandeja** (idea 28): vigila Descargas, clasifica, descomprime, detecta
  duplicados y marca archivos sospechosos.
- **Limpieza** (idea 29): escanea el disco, explica qué ocupa espacio y propone
  limpieza segura.

Comparten inventario de archivos, reglas, journal de operaciones, capa de
operaciones seguras y la misma UI. Separarlas duplicaría la mitad del código y
crearía dos formas distintas de decidir qué se mueve o se borra.

## Port a Rust (en curso)

La app se está migrando a Rust para tener un único ejecutable y APIs nativas de
Windows. `backend/` (Python) queda como implementación de referencia y spec
ejecutable hasta que el port alcance paridad; el código nuevo vive en `src/`.

```powershell
cargo test
cargo run -- scan C:\Users\Felipe\Downloads
```

Hoy el crate cubre inventario, reglas YAML, hashing, duplicados, journal,
`safe_ops` (plan/apply/undo), API local con token, watcher con lock y una UI
en HTML/JS servida por la API. Los comandos son `scan`, `organize`, `undo`,
`serve` y `watch`; `serve` queda en `http://127.0.0.1:8765`. 109 tests, clippy y
fmt limpios. El detalle está en `docs/roadmap.md`.

## Estado

Esqueleto inicial. Hoy solo hay:

- API local con lectura del journal y escritura autenticada por token.
- Escáner de archivos de solo lectura.
- Clasificación por extensión con marcas de riesgo.
- Esquema SQLite para el journal de operaciones y escaneos.
- Hash SHA-256 en streaming.
- Capa de escritura (`safe_ops`) con plan, apply y undo, y journal con
  reconciliación al abrir.
- Comando manual `organize` con dry-run por defecto, `--apply` y `undo`.
- Detección de duplicados por tamaño + SHA-256: se conserva una copia y el
  resto va a `Revisar/Duplicados/`.
- Tests de esos puntos.

No hay watcher, descompresión ni UI todavía. No hay borrado: lo que no se
clasifica va a `Revisar/`.

## Requisitos

- Windows 10/11.
- Python 3.12+ (el repo fija 3.13 con `uv`).
- [uv](https://docs.astral.sh/uv/).

## Arranque

```powershell
cd C:\Users\Felipe\Desktop\Proyectos\filekeeper\backend
uv sync
uv run pytest
uv run filekeeper scan C:\Users\Felipe\Downloads
uv run filekeeper organize
uv run filekeeper organize --apply
uv run filekeeper undo 1
uv run uvicorn filekeeper.main:app --reload --port 8765
```

La API queda en `http://127.0.0.1:8765`: `/health`, `/api/settings`,
`/api/operations` y `/api/operations/{id}`. Los `POST` (`/api/organize/plan`,
`/api/organize/apply`, `/api/operations/{id}/undo`) piden el token de
`data/token` en el header `X-FileKeeper-Token`. `scan` es de solo lectura.
`organize` sin `--apply` es un dry-run: muestra el plan y no mueve nada.

## Estructura

```
backend/    API, núcleo y módulos
frontend/   UI local (pendiente)
docs/       arquitectura, specs y roadmap
data/       base SQLite y cuarentena local (ignorada por git)
scripts/    helpers de desarrollo
```

## Reglas de seguridad

1. Ninguna operación sale de las raíces configuradas.
2. Nunca se sobrescribe un archivo: si hay colisión, se resuelve con sufijo.
3. No se entra a carpetas que son symlinks, junctions ni reparse points. Si la
   ruta indicada pasa por uno, se resuelve y se exige que la ruta real quede
   dentro de las raíces.
4. La limpieza es dry-run por defecto; borrar requiere confirmación explícita.
5. Toda operación aplicada queda en el journal; las que mueven archivos tienen
   vuelta atrás.
6. La API solo responde a `127.0.0.1`, `localhost` o `[::1]`; la escritura exige
   el token de `data/token`.
7. No se sube contenido a la nube. Como mucho, se consulta un hash.
8. No se ejecuta ni se abre ningún archivo descargado.

## Documentos

- `docs/arquitectura.md`
- `docs/decisiones/0001-una-sola-app.md`
- `docs/especificaciones/28-descargas.md`
- `docs/especificaciones/29-limpieza.md`
- `docs/roadmap.md`
