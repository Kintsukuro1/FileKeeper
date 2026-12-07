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

## Estado

Esqueleto inicial. Hoy solo hay:

- API mínima con `/health`.
- Escáner de archivos de solo lectura.
- Clasificación por extensión con marcas de riesgo.
- Esquema SQLite para el journal de operaciones y escaneos.
- Tests de esos puntos.

No hay watcher, ni borrado, ni UI todavía. Nada de lo que hay mueve ni borra
archivos del usuario.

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
uv run uvicorn filekeeper.main:app --reload --port 8765
```

La API queda en `http://127.0.0.1:8765`. El comando `scan` es de solo lectura.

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
3. No se siguen symlinks, junctions ni reparse points.
4. La limpieza es dry-run por defecto; borrar requiere confirmación explícita.
5. Toda operación aplicada queda en el journal; las que mueven archivos tienen
   vuelta atrás.
6. No se sube contenido a la nube. Como mucho, se consulta un hash.
7. No se ejecuta ni se abre ningún archivo descargado.

## Documentos

- `docs/arquitectura.md`
- `docs/decisiones/0001-una-sola-app.md`
- `docs/especificaciones/28-descargas.md`
- `docs/especificaciones/29-limpieza.md`
- `docs/roadmap.md`
