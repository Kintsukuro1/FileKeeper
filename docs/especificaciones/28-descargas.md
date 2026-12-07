# 28 — Bandeja (organizador de descargas)

## Objetivo

Que la carpeta de Descargas deje de ser un basural. Cada archivo que llega se
clasifica, se mueve a una carpeta predecible y queda registrado. Los casos
dudosos van a revisión, no se borran.

## Fuera de alcance

- Ejecutar, abrir o previsualizar archivos.
- Subir contenido a la nube o a VirusTotal.
- Borrar archivos automáticamente.
- Sincronizar entre PCs.
- Gestionar descargas del navegador antes de que terminen.

## Flujo

1. Detectar un archivo nuevo en la raíz vigilada.
2. Ignorar temporales: `.crdownload`, `.part`, `.partial`, `.tmp`, `.download`,
   `.opdownload`.
3. Esperar a que el tamaño no cambie durante N segundos (default: 3).
4. Clasificar por extensión y MIME; calcular marcas de riesgo.
5. Si es comprimido y la opción está activa:
   - inspeccionar sin extraer;
   - rechazar entradas con rutas absolutas, `..` o links;
   - extraer a una carpeta temporal dentro del destino;
   - registrar el contenido y continuar con la carpeta.
6. Calcular SHA-256 si el archivo es candidato a duplicado o lo pide el usuario.
7. Decidir destino:
   - normal: `Clasificado/<categoria>/<año>/`;
   - duplicado: `Revisar/Duplicados/`;
   - sospechoso: `Revisar/Sospechosos/`;
   - error: `Revisar/Errores/`.
8. Planificar y aplicar el movimiento con `safe_ops`.
9. Registrar en el journal.
10. Notificar en la UI; nunca bloquear la bandeja por un archivo.

## Reglas de clasificación

| Categoría | Extensiones iniciales |
|-----------|-----------------------|
| ejecutables | `.exe`, `.msi`, `.msix`, `.appx` |
| documentos | `.pdf`, `.doc`, `.docx`, `.odt`, `.xls`, `.xlsx`, `.ods`, `.ppt`, `.pptx`, `.odp`, `.txt`, `.md`, `.rtf`, `.csv` |
| imagenes | `.jpg`, `.jpeg`, `.png`, `.gif`, `.webp`, `.bmp`, `.tif`, `.tiff`, `.svg`, `.heic`, `.avif` |
| video | `.mp4`, `.mkv`, `.avi`, `.mov`, `.wmv`, `.webm`, `.m4v` |
| audio | `.mp3`, `.flac`, `.wav`, `.ogg`, `.m4a`, `.aac`, `.wma` |
| comprimidos | `.zip`, `.7z`, `.rar`, `.tar`, `.gz`, `.bz2`, `.xz`, `.tgz` |
| codigo | `.py`, `.js`, `.mjs`, `.cjs`, `.ts`, `.tsx`, `.jsx`, `.json`, `.yaml`, `.yml`, `.toml`, `.ini`, `.rs`, `.go`, `.java`, `.kt`, `.c`, `.cpp`, `.h`, `.hpp`, `.cs`, `.rb`, `.php`, `.sql`, `.sh`, `.ps1` |
| discos | `.iso`, `.img`, `.vhd`, `.vhdx` |
| fuentes | `.ttf`, `.otf`, `.woff`, `.woff2` |
| otros | todo lo demás |

Marcas de riesgo:

- `ejecutable`: la extensión puede ejecutar código.
- `doble_extension`: termina en ejecutable y el nombre simula un documento,
  imagen, video, audio o comprimido. Ejemplo: `factura.pdf.exe`.
- `macro`: documento con macros (`.docm`, `.xlsm`, `.pptm`, `.dotm`, `.xlam`).

Una marca no es una acusación: es una señal para que el usuario mire. Un
instalador legítimo también lleva `ejecutable`.

## Configuración

- `watch_root`: por defecto, `%USERPROFILE%\Downloads`.
- `destination_root`: por defecto, `%USERPROFILE%\Downloads\Clasificado`.
- `review_root`: por defecto, `%USERPROFILE%\Downloads\Revisar`.
- `stable_seconds`: 3.
- `unpack_archives`: false por defecto.
- `duplicate_policy`: `review` (mover a revisión) o `keep` (no tocar).
- `suspicious_policy`: `review` o `keep`.
- `include_subfolders`: false por defecto.

## Casos borde

- Archivo bloqueado por otro proceso: reintentar N veces y mandar a
  `Revisar/Errores`.
- Nombre con caracteres inválidos o ruta larga: sanear el nombre; si no se puede,
  mandar a errores.
- Colisión de destino: `nombre (1).ext`, sin sobrescribir.
- Archivo que desaparece antes de moverlo: registrar y seguir.
- Comprimido corrupto: no extraer; mover a `Revisar/Errores`.
- Comprimido con zip slip: rechazar la extracción completa y mover a
  `Revisar/Sospechosos`.
- OneDrive placeholder: no hidratar; omitir y avisar.
- Link o junction: omitir.
- Archivo de 0 bytes: clasificar, no hashear, mover normal.
- Cambio de tamaño durante la espera: reiniciar el timer.

## Criterios de aceptación

- [ ] Un archivo `.pdf` nuevo termina en `Clasificado/documentos/<año>/`.
- [ ] Un `.zip` con un `.txt` adentro se clasifica; si `unpack_archives` está
  activo, se extrae sin salir del destino.
- [ ] Un `factura.pdf.exe` termina en `Revisar/Sospechosos/`, no se ejecuta.
- [ ] Un duplicado exacto termina en `Revisar/Duplicados/`, no se borra.
- [ ] El journal permite deshacer el movimiento y el archivo vuelve al origen.
- [ ] Un archivo bloqueado no rompe el watcher.
- [ ] El watcher ignora `.crdownload` y archivos que todavía cambian de tamaño.
- [ ] Correr el watcher dos veces no duplica movimientos ni registros.

## Fases

1. **Manual**: comando `filekeeper organize <archivo>` con dry-run y plan.
2. **Lote**: procesar una carpeta existente, con reporte y undo.
3. **Watcher**: observar en vivo, con debounce.
4. **Reglas editables**: archivo YAML/JSON y UI.
5. **Descompresión**: inspección y extracción segura.

## Métricas

- Porcentaje de archivos clasificados sin intervención.
- Cantidad de falsos positivos en sospechosos.
- Tiempo medio por archivo.
- Cantidad de undos exitosos.
- Cero pérdidas de archivos.
