# FileKeeper

Aplicación local para ordenar descargas y limpiar disco sin borrar a ciegas.
Nace de las ideas 28 y 29 de `Desktop/ideas.md`.

## Una app, dos módulos

- **Bandeja** (idea 28): clasifica Descargas, detecta duplicados, manda los
  casos dudosos a `Revisar/` y permite deshacer. Implementada.
- **Limpieza** (idea 29): escanea el disco, explica qué ocupa espacio y propone
  limpieza segura. Pendiente (segunda mitad).

Comparten inventario, reglas, journal, capa de operaciones seguras y la UI.
Separarlas duplicaría la mitad del código y crearía dos formas distintas de
decidir qué se mueve o se borra.

## Estado

Implementación en Rust (un solo crate; sin Python ni Node):

- Inventario de solo lectura, sin seguir links ni reparse points.
- Reglas YAML (`data/rules.yaml`) con defaults y validación.
- SHA-256 en streaming y detección de duplicados por tamaño + hash.
- `safe_ops` con plan, apply y undo; nunca sobrescribe y verifica las copias
  entre volúmenes.
- Journal SQLite con reconciliación al arrancar.
- CLI `scan`, `organize` (dry-run por defecto) y `undo`.
- API local con token y UI en HTML/JS servida por la misma API.
- Watcher por polling con estabilidad, lock de instancia y reintentos acotados.

109 tests, `cargo clippy -D warnings` y `cargo fmt --check` limpios.

La Limpieza (idea 29) todavía no está implementada. No hay borrado: lo que no se
clasifica va a `Revisar/`.

## Requisitos

- Windows 10/11.
- Rust 1.85+ con toolchain MSVC (`rustup default stable-msvc`).
- No hace falta Python ni Node.

## Arranque

```powershell
cargo build --release
.\target\release\filekeeper.exe serve
.\target\release\filekeeper.exe watch
```

La UI queda en `http://127.0.0.1:8765`. El token local está en `data/token`.
`serve` y `watch` son procesos separados; `scripts\dev.ps1` arranca los dos con
la build de desarrollo.

Reglas de destino: si `data/rules.yaml` no existe se usan los defaults; si es
inválido, la app falla con un error claro en vez de ignorarlo.

## Desarrollo

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
.\scripts\dev.ps1
```

## Estructura

```
src/         crate Rust: core, módulos, API y CLI
frontend/    UI HTML/JS servida por la API (sin build)
docs/        arquitectura, specs y roadmap
data/        base SQLite, token y reglas locales (ignorada por git)
scripts/     helpers de desarrollo
```

## Reglas de seguridad

1. Ninguna operación sale de las raíces configuradas.
2. Nunca se sobrescribe un archivo: si hay colisión, se resuelve con sufijo.
3. No se entra a carpetas que son symlinks, junctions ni reparse points. Si la
   ruta indicada pasa por uno, se resuelve y se exige que la ruta real quede
   dentro de las raíces.
4. La Limpieza será dry-run por defecto; borrar requerirá confirmación explícita.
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
- `frontend/README.md`
