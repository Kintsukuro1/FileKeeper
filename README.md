# FileKeeper

Aplicación local para ordenar descargas y limpiar disco sin borrar a ciegas.
Nace de las ideas 28 y 29 de `Desktop/ideas.md`.

Guía de uso: [docs/guia-uso.md](docs/guia-uso.md). Notas de la versión
0.1.0: [docs/release-notes-0.1.0.md](docs/release-notes-0.1.0.md).

## Una app, dos módulos

- **Bandeja** (idea 28): clasifica Descargas, detecta duplicados, manda los
  casos dudosos a `Revisar/` y permite deshacer. Implementada.
- **Limpieza** (idea 29): escanea el disco, explica qué ocupa espacio y propone
  limpieza segura. Dry-run y cuarentena con undo implementados; retención y
  purga automática, pendientes.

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
- CLI `scan`, `organize` (dry-run por defecto), `undo`, `backup`, `watch` y `start`.
- API local con token y UI en HTML/JS servida por la misma API.
- Watcher por polling con estabilidad, lock de instancia y reintentos acotados.
- `start` corre la API y el watcher en un solo proceso; la UI muestra su estado
  y se refresca cuando hay movimientos.
- Configuración persistida de raíz, destino, revisión, estabilidad y políticas;
  reglas editables desde la UI con validación y backup.
- Journal con versión de esquema, backup consistente y log local rotativo.
- Runner de jobs con progreso y cancelación; apply también es un job.
- Limpieza dry-run: categorías, top de archivos, duplicados por hash, reporte
  JSON/Markdown, progreso y cancelación por jobs; incluye cachés de navegador y
  Docker read-only, verificado con Docker Desktop y warning de volúmenes locales.
- Cuarentena reversible para los ítems elegidos, con undo desde el historial,
  protección de la última copia y purga explícita por retención.
- MIME por contenido como fallback cuando la extensión no alcanza.
- Extracción segura de ZIP, 7z y RAR, manual y automática con `unpack_archives`;
  el undo restaura el archivo y borra la carpeta extraída. Desactivada por defecto.
  Rechaza cifrados, multi-volumen, enlaces y códecs no soportados. El contenido
  extraído se clasifica con las reglas activas y queda registrado en el detalle
  de la operación.
- Watcher con heartbeat y pausa/reanudación compartida.
- Ventana nativa Rust (`eframe`/`egui`) con barra lateral y vistas separadas
  (Resumen, Aplicaciones, Temporales, Duplicados, Archivos, Docker y Escaneo).
  Muestra espacio por aplicación, categorías, duplicados, archivos grandes y
  Docker sin usar navegador.
- **Aplicaciones detectadas:** consumo por app/caché del escaneo; al hacer clic
  muestra las carpetas encontradas y permite enviarlas a la Papelera con
  confirmación.
- **Temporales:** analiza `%TEMP%`, `%TMP%` y `%SystemRoot%\Temp` en segundo
  plano y permite borrar definitivamente su contenido con confirmación, sin
  tocar las carpetas raíz y omitiendo archivos en uso, enlaces o sin permisos.
- **Duplicados:** botón para enviar todas las copias a la Papelera con
  confirmación, conservando siempre un original por grupo.
- Bandeja del sistema con autoarranque opcional, datos en `%LOCALAPPDATA%` e
  instalador Inno Setup.

210 tests Rust, 68 checks de UI web headless (incluye 390px, zoom 200%, modo
claro y nombres accesibles), `cargo clippy -D warnings`, `cargo fmt --check` y CI
de GitHub Actions limpios.

La Limpieza (CLI/UI web) tiene dry-run, cuarentena reversible y purga explícita
por retención. No hay borrado directo fuera de la vista nativa **Temporales**,
que borra `%TEMP%` con confirmación; lo que no se clasifica va a `Revisar/`.

## Requisitos

- Windows 10/11.
- Rust 1.97.1+ con toolchain MSVC (`rustup default stable-msvc`).
- No hace falta Python ni Node.

## Arranque

```powershell
cargo build --release
.\target\release\filekeeper.exe start --tray
```

`start --tray` abre una ventana nativa de escritorio (Rust + eframe/egui, sin
navegador), deja el watcher activo y muestra el icono de bandeja para abrir,
pausar/reanudar o salir. La API local sigue en `http://127.0.0.1:8765` para
compatibilidad y diagnóstico. Con `--no-open` arranca solo el servidor y el
watcher, sin ventana; `serve` deja la UI web de depuración.

La app instalada guarda estado en `%LOCALAPPDATA%\FileKeeper`; en desarrollo,
`scripts\dev.ps1` usa `data/` y `FILEKEEPER_DATA_DIR` permite cambiarlo. El token
local está en esa carpeta (`token`).

Backup consistente de la base:

```powershell
.\target\release\filekeeper.exe backup
# o: .\target\release\filekeeper.exe backup --output D:\backup\filekeeper.db
```

Restaurar un backup (detené antes la app; crea un backup de seguridad):

```powershell
.\target\release\filekeeper.exe restore --from D:\backup\filekeeper.db --confirm
```

Purga explícita de cuarentena (borra definitivamente solo lo que supere la
retención):

```powershell
.\target\release\filekeeper.exe quarantine-purge --days 30 --confirm
```

Extracción segura de ZIP, 7z o RAR (requiere `unpack_archives=true` en
`settings.json` o `FILEKEEPER_UNPACK_ARCHIVES=1`):

```powershell
.\target\release\filekeeper.exe unpack paquete.7z --output .\paquete
```

La extracción rechaza rutas absolutas, `..`, symlinks/hardlinks, cifrado,
multi-volumen, destinos existentes y archivos que superen los límites de
seguridad. 7z soporta LZMA, LZMA2 y COPY; un códec no soportado rechaza el
archivo sin moverlo. Un archivo rechazado por una entrada insegura se mueve a
`Revisar/Sospechosos`; uno corrupto o ilegible, a `Revisar/Errores`. La
extracción automática crea una carpeta junto al archivo; sus archivos se
clasifican y registran en el journal, pero permanecen dentro de esa carpeta. El
undo borra la carpeta generada, así que no guardes cambios manuales allí antes
de deshacer.

Licencias de terceros: ver [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

También se pueden separar las piezas, por ejemplo para depurar:

```powershell
.\target\release\filekeeper.exe serve   # solo UI y API
.\target\release\filekeeper.exe watch   # solo watcher
```

## Instalador Windows

El instalador se genera con Inno Setup 6:

```powershell
cargo build --release
iscc scripts\installer.iss
# salida: dist\FileKeeper-0.1.0-setup.exe
.\scripts\test-installer.ps1
```

El instalador copia el ejecutable a `%LOCALAPPDATA%\Programs\FileKeeper`, crea
accesos directos que abren la ventana nativa (sin consola visible) y ofrece
iniciar con Windows; el autoarranque queda solo en la bandeja. Los datos quedan
en `%LOCALAPPDATA%\FileKeeper`; desinstalar no los borra por defecto.

La raíz vigilada y el modo recursivo se cambian desde **Configuración** en la UI
(o con `FILEKEEPER_DOWNLOADS_ROOT` / `FILEKEEPER_RECURSIVE`). Si usás esas
variables, tienen prioridad y la UI rechaza cambiarlas hasta que las quites, para
que la API y un `watch` externo no queden con raíces distintas. `scripts\dev.ps1`
usa la build de desarrollo y arranca `start`.

Reglas de destino: si `data/rules.yaml` no existe se usan los defaults. Si es
inválido, la app avisa en la UI y arranca con los defaults en vez de fallar. El
ejemplo completo está en `docs/rules.example.yaml` y también se puede ver y
copiar desde Configuración.

## Desarrollo

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
.\scripts\dev.ps1
.\scripts\ui-e2e.ps1          # Edge headless: Bandeja, reglas, settings, watcher
```

## Estructura

```
src/         crate Rust: core, módulos, API y CLI
frontend/    UI web de depuración, servida por la API (sin build)
src/gui/     ventana nativa Rust (eframe/egui): tema, widgets y vistas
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
   el token local. Todas las respuestas llevan CSP, `nosniff`,
   `frame-ancestors 'none'` y `Cache-Control: no-store`; el token no se cachea.
7. No se sube contenido a la nube. Como mucho, se consulta un hash.
8. No se ejecuta ni se abre ningún archivo descargado.

## Licencia

MIT. Las dependencias de extracción 7z/RAR tienen avisos adicionales; ver
`THIRD_PARTY_LICENSES.md` y `LICENSES/Apache-2.0.txt`.

## Documentos

- `docs/arquitectura.md`
- `docs/plan-desarrollo.md`
- `docs/decisiones/0001-una-sola-app.md`
- `docs/especificaciones/28-descargas.md`
- `docs/especificaciones/29-limpieza.md`
- `docs/roadmap.md`
- `docs/guia-uso.md`
- `docs/release-notes-0.1.0.md`
- `docs/verificacion-manual.md`
- `frontend/README.md`
