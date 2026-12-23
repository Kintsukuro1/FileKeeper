# FileKeeper 0.1.0 — Release Candidate

- **Fecha:** 2026-12-23
- **Commit:** `f28c97c4086f0a85bd95dfd7448f226bf9ca4126`
- **Artefacto:** `dist/FileKeeper-0.1.0-setup.exe`
- **Tamaño:** 7.326.164 bytes
- **SHA-256:** `7F10DAE83E0E6B6D76A614F4C66275EAA4C497409A24B415B8301B17763B568D`
- **Firma de código:** no firmado
- **Estado:** release candidate local; no publicado en GitHub ni en una tienda.

Esta es la primera versión candidata de FileKeeper. El objetivo de la RC es
cerrar el producto de dos módulos (Bandeja y Limpieza) y validar el instalador,
los datos y las operaciones reversibles antes de una publicación.

## Qué incluye

### Bandeja

- Plan dry-run, aplicación por lotes, cancelación y undo desde el historial.
- Clasificación por extensión y MIME, con reglas YAML editables desde la UI.
- Detección de duplicados por tamaño y SHA-256, con protección del último
  keeper.
- Cola de revisión para duplicados, sospechosos y errores.
- Watcher por polling con estabilidad de tamaño, heartbeat, pausa/reanudación y
  lock de instancia.
- Extracción segura de ZIP, 7z y RAR (opt-in) con journal, clasificación del
  contenido y undo.
- Rechazo de zip-slip, symlinks/hardlinks, cifrado, multi-volumen y nombres
  reservados; los rechazos van a `Revisar/`.
- Placeholders de OneDrive, links y junctions se omiten y cuentan; no se
  hidratan.

### Limpieza

- Escaneo dry-run por categorías, cachés de navegador, restos de desarrollo,
  archivos grandes e instaladores viejos.
- Duplicados y Docker read-only. Los volúmenes Docker nunca se ofrecen para
  borrar.
- Reporte JSON/Markdown y cuarentena reversible.
- Purga explícita de cuarentena por retención desde la CLI.

### Dashboard nativo

- Ventana de escritorio Rust con `eframe`/`egui` (OpenGL local), sin navegador.
- Barra lateral con vistas separadas (Resumen, Aplicaciones, Temporales,
  Duplicados, Archivos, Docker y Escaneo), tema oscuro, tarjetas y barras de
  consumo.
- Espacio por aplicación (Chrome, Edge, Firefox, Node.js/npm, Rust/Cargo, Python,
  Gradle, Next.js/Nuxt, Temporales, Otros), por categoría, duplicados, top de
  archivos grandes y Docker.
- Escaneo en segundo plano con cancelación, atajos Descargas/Perfil/AppData Local
  y acciones para abrir la carpeta de cada archivo o duplicado.
- En carpetas enormes (más de 25.000 candidatos) la búsqueda de duplicados
  filtra por muestra y tiene un plazo de 15 s; si queda parcial se avisa en
  Resumen y en Duplicados. En carpetas normales la búsqueda se completa. El
  avance se muestra en la ventana y se puede cancelar en cualquier momento.
- Vista **Aplicaciones** sobre lo detectado por el escaneo: al seleccionar una
  app/caché se muestran sus carpetas encontradas y se pueden abrir o enviar a
  la Papelera de Windows con confirmación y validaciones de rutas protegidas;
  luego se re-escanea para actualizar el informe.
- Vista **Temporales** para analizar en segundo plano `%TEMP%`, `%TMP%` y
  `%SystemRoot%\Temp` y borrar definitivamente su contenido con confirmación:
  conserva las carpetas raíz y omite archivos en uso, enlaces y sin permisos;
  al terminar vuelve a analizar.
- Vista **Duplicados** con **Enviar todas las copias a la papelera**: pide
  confirmación, conserva un original por grupo, valida cada copia y re-escanea
  al terminar. La validación y el envío se hacen en segundo plano por lotes,
  sin bloquear la ventana aunque haya miles de copias.
- Las acciones de organizar/cuarentena siguen disponibles por CLI y por la UI
  web de depuración (`filekeeper serve`) mientras se portan a la ventana nativa.

### Distribución y seguridad

- Instalador Inno Setup, bandeja del sistema y autoarranque opcional.
- Los accesos directos abren la ventana nativa sin consola visible; el
  autoarranque queda silencioso en la bandeja.
- `start --tray` abre la ventana automáticamente; `--no-open` permite arrancar
  solo API y watcher.
- Datos en `%LOCALAPPDATA%\FileKeeper`; desinstalar no los borra.
- API local con token, validación de `Host`, CSP, `nosniff`,
  `frame-ancestors 'none'`, `no-referrer`, `Permissions-Policy` y
  `Cache-Control: no-store`.
- Operaciones atómicas con journal, reconciliación al arrancar, sin
  sobrescritura y con soporte de rutas largas, solo lectura y archivos
  bloqueados.
- UI responsive hasta 390 px y zoom 200 %, modo claro y nombres accesibles
  automatizados.

## Verificación de esta build

| Comprobación | Resultado |
|--------------|-----------|
| `cargo test` | 210 tests: 136 lib + 50 API + 24 CLI |
| `cargo clippy --all-targets -- -D warnings` | limpio |
| `cargo fmt --check` | limpio |
| UI E2E headless | 68 checks, 0 fallos (390px, zoom 200%, modo claro) |
| Ventana nativa | capturas reales de las 7 vistas, estados de escaneo/Docker y tamaño mínimo 980x600 |
| Aplicaciones detectadas | detalle de app/caché del escaneo, modal de confirmación y envío de carpeta de prueba a la Papelera |
| Temporales | análisis real de `%TEMP%` (19.259 archivos, 1,9 GB en release); confirmación, borrado, conservación de raíz, omisión de archivos en uso/junctions y re-análisis verificados en carpeta de prueba |
| Duplicados | modal de confirmación, exclusión de originales y envío de copia de prueba a la Papelera |
| Duplicados en Downloads | 792 grupos / 3.380 copias abren sin bloquear la ventana; envío por lotes de 25 copias y re-escaneo verificados |
| Docker real | OK con Docker Desktop 4.94.0 / engine 29.8.2; aviso de volúmenes |
| CI GitHub Actions | workflow CI en `main` (Rust tests, UI E2E, instalador y smoke test) |
| Instalador local | compila, instala, responde `--version`, desinstala limpio |
| Extracción real ZIP/7z/RAR | OK, con contenido clasificado y undo |
| Headers de API | verificados contra el binario release |
| Rutas largas, solo lectura y bloqueo | tests dedicados |

Pendiente de un entorno externo:

- Instalador en VM limpia.
- Recorrido manual con Narrator/NVDA.

Los comandos exactos están en [verificacion-manual.md](verificacion-manual.md).

## Limitaciones conocidas

- Solo Windows 10/11 x64. No hay build para macOS ni Linux.
- El instalador no está firmado; Windows puede mostrar un aviso de SmartScreen.
- La ventana nativa usa el renderer OpenGL local. Requiere drivers gráficos
  básicos de Windows 10/11.
- El Dashboard nativo es de solo lectura más acciones de escaneo y apertura de
  carpetas; organizar, revisar y poner en cuarentena siguen por CLI o `serve`.
- En **Aplicaciones**, el botón Enviar a la papelera mueve las carpetas/cachés
  detectadas en el escaneo, no desinstala el programa ni borra entradas del
  registro. **Otros archivos** y **Temporales** no se envían como app. Las
  ubicaciones protegidas o en uso se rechazan con un mensaje.
- La vista **Temporales** borra definitivamente el contenido de `%TEMP%`, `%TMP%`
  y `%SystemRoot%\Temp` (no va a la Papelera); no eleva permisos, conserva las
  raíces y omite lo que esté en uso, sea enlace o no tenga permisos.
- El borrado masivo de **Duplicados** actúa sobre las copias de los grupos del
  informe actual y nunca mueve el original; si una copia está en uso se informa
  el error y el resto continúa.
- La extracción 7z cubre LZMA, LZMA2 y COPY. Códecs no soportados, cifrado y
  RAR multi-volumen se rechazan; el archivo va a revisión.
- El contenido extraído se clasifica y registra, pero no se mueve otra vez: queda
  dentro de la carpeta extraída.
- La cuarentena no se purga automáticamente. La purga definitiva es un comando
  explícito con `--confirm`.
- No hay auto-update ni telemetría. Tampoco se sube contenido a la nube.
- La integración Docker está implementada en modo lectura y se verificó contra
  Docker Desktop 4.94.0 / engine 29.8.2. La advertencia de volúmenes locales se
  muestra cuando existen.

## Instalación

1. Ejecutar `FileKeeper-0.1.0-setup.exe`.
2. Aceptar el directorio por defecto o elegir otro.
3. Elegir acceso directo y autoarranque si se desea.
4. Abrir FileKeeper desde Inicio o la bandeja; se abre la ventana nativa sin
   consola ni navegador. Revisar el Dashboard y **Configuración** (en `serve`).

Datos y estado:

```text
%LOCALAPPDATA%\Programs\FileKeeper   programa
%LOCALAPPDATA%\FileKeeper            base, token, reglas, logs, backups y cuarentena
```

## Actualización y desinstalación

Para actualizar, cerrar FileKeeper y ejecutar el instalador nuevo. La base se
migra al arrancar. Antes de una actualización importante:

```powershell
"%LOCALAPPDATA%\Programs\FileKeeper\filekeeper.exe" backup --output D:\backup\filekeeper-0.1.0.db
```

Para desinstalar, usar **Configuración → Aplicaciones → FileKeeper**. El
desinstalador elimina el programa, pero conserva `%LOCALAPPDATA%\FileKeeper`.
Si se quiere borrar todo, hacer backup y eliminar esa carpeta manualmente.

## Licencia

MIT para FileKeeper. Las dependencias de extracción tienen avisos adicionales:

- `sevenz-rust2`: Apache-2.0.
- `unrar-rs`: Apache-2.0 más la restricción unRAR.

Ver [THIRD_PARTY_LICENSES.md](../THIRD_PARTY_LICENSES.md) y
[LICENSES/Apache-2.0.txt](../LICENSES/Apache-2.0.txt).

## Checklist antes de publicar

- [x] Ejecutar el workflow de CI en GitHub Actions.
- [ ] Probar el instalador en una VM Windows limpia.
- [x] Repetir la prueba de Docker con Docker Desktop activo.
- [ ] Recorrer la UI con Narrator o NVDA.
- [ ] Reemplazar el checksum si se regenera el instalador.
- [ ] Publicar el artefacto y estas notas como release candidate.
