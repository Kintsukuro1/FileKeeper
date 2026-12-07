# Arquitectura

## 1. Principio

El núcleo describe y ejecuta; los módulos deciden la política. El núcleo no sabe
si un archivo llegó por una descarga o si es un caché: recibe una ruta, la
clasifica y, si hay una operación, la valida y la registra.

Eso permite compartir todo lo delicado: allowlist de raíces, política de no
sobrescribir, journal y vuelta atrás. Los módulos solo agregan reglas de negocio.

## 2. Componentes

| Componente | Responsabilidad | Estado |
|------------|-----------------|--------|
| `core/inventory` | Recorrer raíces, juntar metadata, ignorar links y reparse points | Implementado, solo lectura |
| `core/rules` | Clasificar por extensión y marcar riesgos | Implementado, v1 por extensión |
| `core/safe_ops` | Planificar, validar y aplicar movimientos; nunca sobrescribir | Pendiente |
| `core/journal` | Persistir operaciones, items y escaneos en SQLite | Esquema listo |
| `modules/downloads` | Watcher, clasificación, descompresión, duplicados, cuarentena | Pendiente |
| `modules/cleanup` | Escaneo por categorías, espacio recuperable, reporte, dry-run | Pendiente |
| `api` | FastAPI local, JSON | Solo `/health` |
| `frontend` | UI local | Pendiente |

## 3. Flujo de Bandeja (idea 28)

1. `watchdog` observa la raíz de descargas.
2. Ignora archivos temporales (`.crdownload`, `.part`, `.tmp`, `.download`) y
   espera a que el tamaño se estabilice.
3. Clasifica por extensión/MIME y calcula marcas de riesgo.
4. Si es un comprimido y la opción está activa, lo inspecciona y descomprime en
   una carpeta temporal segura; rechaza rutas con `..` o absolutas.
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
- `operation_items.status`: `planned`, `applied`, `undone`, `failed`.
- El journal es la fuente de verdad para deshacer. Si la app se cae a mitad de
  una operación, al arrancar se reconcilian los items en estado `planned`.
- Los escaneos guardan solo el resumen. El detalle de archivos vive en memoria o
  en un archivo de reporte, para no inflar la base.

## 6. API propuesta

Todas las rutas son locales. La API se bindea a `127.0.0.1` y exige un token
generado al arrancar; la UI lo recibe en la página inicial. Nada de exponerla a
la LAN.

```text
GET  /health
GET  /api/settings
POST /api/scans                  {root, mode}
GET  /api/scans/{id}
GET  /api/operations
POST /api/operations/plan        {kind, items}
POST /api/operations/{id}/apply  {confirm: true}
POST /api/operations/{id}/undo
```

## 7. Capa de operaciones seguras

`safe_ops` es la única puerta para mover o borrar. Reglas:

1. La ruta de origen y la de destino deben estar dentro de raíces allowlisted.
2. Se resuelve la ruta canónica y se rechaza cualquier escape con `..`.
3. No se sigue ningún link ni reparse point.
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
- No sube contenido. El hash SHA-256 se puede consultar, el archivo no.
- Los logs no incluyen contenido de archivos, solo rutas y metadata.
- El token local evita que cualquier página web abierta llame a la API.

## 9. Decisiones pendientes

- UI: React + Vite vs. HTMX. Recomendación inicial: React + Vite, servida por
  FastAPI.
- Empaquetado: script con `uv` vs. instalador con PyInstaller/Tauri.
- Hash: bajo demanda vs. background. Recomendación: solo candidatos de
  duplicados y archivos que el usuario pida verificar.
- Cuarentena: carpeta propia con retención vs. Papelera de Windows. Recomendación:
  carpeta propia para permitir undo real.
- Watcher: proceso siempre activo vs. tarea programada. Recomendación: bandeja
  manual primero, watcher después.
