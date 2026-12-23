# Arquitectura

## 1. Principio

El núcleo describe y ejecuta; los módulos deciden la política. El núcleo no sabe
si un archivo llegó por una descarga o si es un caché: recibe una ruta, la
clasifica y, si hay una operación, la valida y la registra.

Eso permite compartir todo lo delicado: allowlist de raíces, política de no
sobrescribir, journal y vuelta atrás. Los módulos solo agregan reglas de negocio.

Implementación: Rust en `src/` (crate `filekeeper`) y UI en `frontend/`,
servida por la misma API.

## 2. Componentes

| Componente | Responsabilidad | Estado |
|------------|-----------------|--------|
| `core/inventory` | Recorrer raíces, juntar metadata, ignorar links y reparse points | Implementado, solo lectura |
| `core/rules` | Clasificar por extensión y marcar riesgos | Implementado, v1 por extensión |
| `core/hashing` | SHA-256 en streaming, con detección de archivos que cambian | Implementado |
| `core/duplicates` | Agrupar por tamaño, muestra de cabeza/cola y SHA-256; búsqueda cancelable con plazo opcional | Implementado |
| `core/safe_ops` | Planificar, validar y aplicar movimientos; nunca sobrescribir | Implementado; expuesto por CLI y API |
| `core/journal` | Persistir operaciones, items y escaneos en SQLite | Implementado con reconciliación al abrir |
| `core/archive` | Extraer ZIP/7z/RAR a staging; rechazar traversal, links, cifrado y límites | Implementado, opt-in |
| `modules/downloads` | Organize manual y watcher: clasificación, riesgo, duplicados y colisiones. Descompresión opt-in | Implementado |
| `modules/cleanup` | Escaneo por categorías, espacio recuperable, reporte dry-run y cuarentena | Dry-run, Docker read-only y cuarentena |
| `modules/installed_apps` | Listar apps de escritorio del registro de Windows y enviar su carpeta a la Papelera con validaciones | Implementado (apps de escritorio, sin MSIX) |
| `api` | Axum local: journal, escritura autenticada y UI | Implementado |
| `src/gui/` | Ventana nativa Rust (eframe/egui): tema, widgets y vistas separadas (resumen, aplicaciones, instaladas, duplicados, archivos, Docker y escaneo) | Implementado |
| `frontend` | UI web de depuración en HTML/JS sin build | Implementado (se usa con `serve`) |

## 3. Flujo de Bandeja (idea 28)

1. El watcher (polling con estabilidad de tamaño) observa la raíz de descargas.
2. Ignora archivos temporales (`.crdownload`, `.part`, `.partial`, `.tmp`,
   `.download`, `.opdownload`) y espera a que el tamaño se estabilice.
3. Clasifica por extensión/MIME y calcula marcas de riesgo.
4. Si es un ZIP/7z/RAR y la opción está activa, lo extrae a una carpeta staging
   junto al destino; rechaza rutas con `..`, absolutas, links, cifrado y
   multi-volumen. Luego clasifica cada archivo extraído con las reglas activas
   y registra el detalle en el journal. El undo restaura el archivo y borra la
   salida extraída. Si el rechazo es por una entrada insegura, el archivo va a
   `Revisar/Sospechosos`; si está corrupto, a `Revisar/Errores`.
5. Detecta duplicados por tamaño y luego por SHA-256. No borra: mueve a
   `Revisar/Duplicados`.
6. Si hay marcas de riesgo, mueve a `Revisar/Sospechosos`; nunca ejecuta.
7. Arma un plan de movimiento a `Clasificado/<categoria>/<año>/`.
8. `safe_ops` valida raíces, resuelve colisiones y aplica.
9. El journal guarda origen, destino, tamaño, hash y estado.
10. El usuario puede deshacer desde el historial.

### Límites

- Solo trabaja dentro de las raíces configuradas.
- No sigue symlinks, junctions ni reparse points.
- No toca archivos bloqueados: los deja y registra el error.
- No borra archivos: mueve a revisión o cuarentena.
- No abre, ejecuta ni sube archivos.
- No procesa subcarpetas de la raíz de descargas en v1, salvo configuración
  explícita.

## 4. Flujo de Limpieza (idea 29)

1. El usuario elige una o más raíces.
2. `inventory` recorre y `cleanup` agrupa por categorías:
   - temporales;
   - cachés de navegador;
   - restos de Windows Update;
   - cachés de desarrollo (`node_modules`, `.venv`, `__pycache__`, `target`,
     `.gradle`, `.next`);
   - Docker (imágenes, build cache, volúmenes);
   - archivos grandes;
   - instaladores viejos;
   - duplicados.
3. Cada ítem lleva: ruta, tamaño, fecha, categoría, riesgo y explicación de qué
   se pierde si se borra.
4. El resultado es un reporte dry-run exportable (JSON/Markdown/CSV).
5. En v1 no se borra nada. En v2, el borrado pasa por `safe_ops`, usa cuarentena
   propia y requiere confirmación explícita.
6. Los volúmenes de Docker y los archivos de OneDrive no se tocan por defecto.

### Límites

- No requiere administrador. Si una ruta lo necesita, se reporta y se omite.
- No borra `node_modules`, `.venv` ni volúmenes por defecto.
- No sigue links.
- No toca `C:\Windows`, `Program Files` ni `ProgramData` salvo lectura explícita
  de categorías conocidas.
- No promete "espacio seguro" sin explicar el costo de reconstruir.

## 5. Datos

SQLite en `data/filekeeper.db`, modo WAL.

```sql
operations(id, kind, status, created_at, applied_at, undone_at, note)
operation_items(id, operation_id, source, destination, size, sha256, status, error)
scans(id, root, mode, status, started_at, finished_at, files, bytes, error)
```

- `operations.status`: `planned` -> `applied` -> `undone`, o `planned` ->
  `failed`.
- `operation_items.status`: `planned`, `applied`, `delete_pending`, `undone`,
  `failed`. `delete_pending` es una copia entre volúmenes ya verificada a la que
  solo faltó borrarle el origen; deshacerla verifica que siga coincidiendo y la
  deja en su lugar (v1 no borra nada). Si el origen desapareció, la copia pasa a
  ser la definitiva y el item queda `applied`.
- El journal es la fuente de verdad para deshacer. Si la app se cae a mitad de
  una operación, al arrancar se reconcilian los items en estado `planned`. Esa
  reconciliación nunca mueve archivos: solo compara origen y destino en disco,
  contra el hash registrado si existe y, si no, por contenido. Si no existe
  ninguno de los dos y tampoco la carpeta del origen, el item queda `planned`
  para reintentar en el próximo arranque (volumen desconectado).
- Los escaneos guardan solo el resumen. Para extracciones, `unpack_files` guarda
  ruta relativa, categoría, tamaño, motivo y flags de cada archivo extraído; el
  detalle se muestra en el historial y no se pierde al deshacer.

## 6. API

Todas las rutas son locales. La API se bindea a `127.0.0.1` y valida `Host`.
La lectura del journal es abierta; todo `POST` exige el token local que se
genera al arrancar en `data/token` (header `X-FileKeeper-Token`). La UI se sirve
desde la misma API con el token inyectado en el HTML.

Lectura:

```text
GET  /                          # UI (Bandeja e Historial)
GET  /static/app.js
GET  /static/style.css
GET  /health
GET  /api/settings
GET  /api/operations?limit=50&status=applied
GET  /api/operations/{id}          # operación + items + contenido extraído
GET  /api/review                   # cola de Revisar
```

Escritura (token):

```text
POST /api/organize/plan          {path?, recursive?, include_archive?}
POST /api/organize/apply         {path?, recursive?, include_archive?, confirm: true}
POST /api/operations/{id}/undo
```

Pendiente:

```text
POST /api/scans                  {root, mode}
GET  /api/scans/{id}
GET  /api/rules
```

El arranque abre el journal, aplica el esquema y reconcilia las operaciones
`planned`. Cada pedido usa su propia conexión SQLite: no hay conexión compartida
entre hilos.

## 7. Capa de operaciones seguras

`safe_ops` es la única puerta para mover o borrar. Reglas:

1. La ruta de origen y la de destino deben estar dentro de raíces allowlisted.
2. Se resuelve la ruta canónica y se rechaza cualquier escape con `..`.
3. No se entra a links ni reparse points. Un link que sea el último componente
   se rechaza; uno intermedio se resuelve y la ruta real debe caer dentro de las
   raíces.
4. Si el destino existe, se agrega sufijo ` (1)`, ` (2)`, etc. Nunca se
   sobrescribe.
5. Si el destino está en otro volumen, se copia, se verifica el hash y recién
   entonces se borra el origen.
6. Toda acción se escribe en el journal antes de ejecutarse y se confirma
   después.
7. Deshacer solo mueve de vuelta si el origen está libre; si no, falla y lo
   reporta.
8. El borrado definitivo no existe en v1. La cuarentena propia permite undo.

## 8. Seguridad

- La app corre sin privilegios de administrador.
- No ejecuta archivos descargados ni comandos del sistema.
- No usa `shell=True`.
- No abre puertos fuera de loopback.
- La API valida `Host` (`127.0.0.1`, `localhost`, `[::1]`): una página remota que
  apunte su DNS a 127.0.0.1 recibe 400 y no puede leer rutas locales.
- El token local en `data/token` (header `X-FileKeeper-Token`) protege toda
  escritura y la planificación: sin token o con token incorrecto, un `POST`
  recibe 401.
- Todas las respuestas agregan `Content-Security-Policy` restrictiva
  (`default-src 'self'`, `frame-ancestors 'none'`), `X-Content-Type-Options:
  nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`,
  `Permissions-Policy` y `Cache-Control: no-store` para no cachear el token.
- No sube contenido. El hash SHA-256 se puede consultar, el archivo no.
- Los logs no incluyen contenido de archivos, solo rutas y metadata.

## 9. Decisiones pendientes

- UI: HTML/JS sin build, servida por la API. Migrar a un framework solo si la
  UI crece más allá de Bandeja e Historial.
- Empaquetado: instalador o `.exe` único. El crate ya compila con `cargo build
  --release`; `start` corre API y watcher juntos.
- Hash: bajo demanda vs. background. Implementado bajo demanda con cache en
  memoria para duplicados.
- Cuarentena: carpeta propia con retención vs. Papelera de Windows. Implementado
  `Revisar/` con undo; el borrado definitivo no existe en v1.
- Watcher: polling con estabilidad cada 2 s y lock de instancia.
