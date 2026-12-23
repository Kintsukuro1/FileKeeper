# Guía de uso — FileKeeper 0.1.0

FileKeeper ordena la carpeta de Descargas y ayuda a liberar espacio sin borrar a
ciegas. Es una aplicación local para Windows 10/11: no sube archivos, no abre
archivos descargados y no necesita una cuenta.

La app tiene dos módulos que comparten reglas, historial y operaciones seguras:

- **Bandeja:** clasifica Descargas, detecta duplicados y manda los casos dudosos
  a `Revisar/`.
- **Limpieza:** escanea carpetas, explica qué ocupa espacio y mueve lo elegido a
  cuarentena. El borrado definitivo solo existe como purga explícita por CLI.

> **Ventana nativa:** el Dashboard ya corre en una ventana Rust (eframe/egui),
> sin navegador: espacio por aplicación, categorías, duplicados, archivos más
> grandes, Docker y apertura de carpetas. Las acciones con confirmación de
> Bandeja, Historial y Limpieza siguen disponibles en la CLI y en la UI web de
> depuración (`serve`) mientras se portan a la ventana nativa.

## 1. Instalación

### Instalador

1. Ejecutar `FileKeeper-0.1.0-setup.exe`.
2. Elegir si se quiere acceso directo y si debe iniciar con Windows.
3. Abrir FileKeeper desde el menú Inicio o desde el icono de bandeja: se abre
   la ventana nativa de FileKeeper, sin consola ni navegador.

Los accesos directos lanzan FileKeeper en segundo plano y abren la ventana
nativa (Rust + eframe/egui). El autoarranque con Windows deja solo el icono de
bandeja; la ventana se abre al hacer clic en el icono o en el acceso directo.

El instalador copia el programa a:

```text
%LOCALAPPDATA%\Programs\FileKeeper
```

Los datos, reglas, token, logs y cuarentena quedan en:

```text
%LOCALAPPDATA%\FileKeeper
```

Desinstalar **no borra** `%LOCALAPPDATA%\FileKeeper`. Si querés empezar de cero,
hacé un backup y borrá esa carpeta manualmente.

### Desde fuentes

Requisitos: Windows 10/11, Rust 1.97.1 o superior con toolchain MSVC y
PowerShell.

```powershell
git clone <repo> filekeeper
cd filekeeper
cargo build --release
.\target\release\filekeeper.exe start --tray
```

En desarrollo también podés usar `scripts\dev.ps1`. Ese script usa `data/` como
carpeta de estado.

## 2. Primer arranque

Al iniciar con `start --tray`, o al abrir un acceso directo del instalador:

- se abre la ventana nativa de FileKeeper (Rust/eframe, sin navegador ni
  consola visible);
- el watcher observa la raíz configurada;
- el icono de bandeja permite abrir la UI, pausar/reanudar el watcher o salir.

`start --no-open` arranca la API y el watcher sin abrir ventana; es el modo que
usa el autoarranque con Windows. `serve` queda para depurar la API/UI web sin
watcher; la app normal no usa navegador.

La primera vez conviene revisar **Configuración**:

| Campo | Qué significa |
|-------|---------------|
| Raíz vigilada | Carpeta que se clasifica. Por defecto, `%USERPROFILE%\Downloads`. |
| Destino de clasificados | Base de `Clasificado/<categoría>/<año>/`. Vacío = `raíz\Clasificado`. |
| Carpeta de revisión | Base de `Duplicados`, `Sospechosos`, `Errores`. Vacío = `raíz\Revisar`. |
| Estabilidad | Segundos que un archivo debe mantener su tamaño antes de tocarlo. |
| Duplicados | `revisar` (mover a `Revisar/Duplicados`) o `mantener`. |
| Sospechosos | `revisar` (mover a `Revisar/Sospechosos`) o `mantener`. |
| Incluir subcarpetas | Si el watcher y los planes recorren subcarpetas por defecto. |
| Extracción automática | Si se extraen ZIP/7z/RAR. Desactivada por defecto. |

Si usás variables de entorno, tienen prioridad sobre la UI. La UI muestra los
campos bloqueados y no permite cambiarlos hasta quitarlas.

Variables disponibles:

```text
FILEKEEPER_DATA_DIR
FILEKEEPER_DB_PATH
FILEKEEPER_DOWNLOADS_ROOT
FILEKEEPER_DESTINATION_ROOT
FILEKEEPER_REVIEW_ROOT
FILEKEEPER_RULES_PATH
FILEKEEPER_RECURSIVE
FILEKEEPER_STABLE_SECONDS
FILEKEEPER_DUPLICATE_POLICY
FILEKEEPER_SUSPICIOUS_POLICY
FILEKEEPER_UNPACK_ARCHIVES
```

## 3. Dashboard nativo (ventana Rust)

La ventana tiene una barra lateral con vistas separadas:

- **Resumen:** tarjetas con espacio total, archivos, duplicados y apps
  detectadas; consumo por aplicación, categorías de limpieza (con riesgo y
  explicación al pasar el mouse), duplicados y archivos grandes con acceso a
  cada sección.
- **Aplicaciones:** consumo detectado por app/caché y porcentaje del espacio
  escaneado; al hacer clic muestra las carpetas encontradas (por ejemplo cachés
  de Chrome/Edge, `node_modules`, `target`) y permite abrirlas o enviarlas a la
  papelera.
- **Temporales:** analiza `%TEMP%`, `%TMP%` y `Temp` de Windows en segundo plano
  y permite borrar definitivamente su contenido con confirmación.
- **Duplicados:** espacio recuperable, grupos con original y copias, tamaño y
  botón **Abrir carpeta**. Incluye **Enviar todas las copias a la papelera**
  con confirmación, conservando un original por grupo.
- **Archivos:** archivos más grandes con ruta, tamaño, marca `dup` y botón
  **Abrir carpeta**.
- **Docker:** imágenes, contenedores, volúmenes locales y build cache; los
  volúmenes solo se muestran como advertencia.
- **Escaneo:** carpeta a analizar, accesos rápidos, opciones y estado del
  escaneo.

- Los archivos grandes se filtran por una muestra de cabeza y cola antes de
  hashearse completos; en carpetas normales la búsqueda de duplicados se
  completa y solo se limita a 15 s cuando hay muchísimos candidatos (más de
  25.000). Si queda parcial, se avisa en **Resumen** y también en
  **Duplicados**. El recorrido y el hashing se pueden cancelar en cualquier
  momento con avance visible.

Controles:

- **Escanear** (cabecera o barra lateral) lanza el análisis en segundo plano;
  **Cancelar** lo detiene.
- **Descargas**, **Perfil (apps)** y **AppData Local** cambian la carpeta y
  lanzan el escaneo.
- **Buscar duplicados exactos** e **Incluir Docker (solo lectura)** ajustan el
  informe.
- El pie de la barra lateral resume el estado del último escaneo.

En carpetas con muchísimos archivos candidatos (por ejemplo `AppData\Local`),
el informe se genera igual aunque la búsqueda de duplicados alcance el límite
de 15 s: queda una advertencia visible de resultado parcial en **Resumen** y en
**Duplicados**, y el resto de las secciones está completo. En una carpeta común
como Descargas o un proyecto la búsqueda se completa aunque tarde algunos
segundos más, para no dejar copias sin listar.

Para ver consumo de aplicaciones del usuario, elegí **Perfil (apps)**.

### Aplicaciones detectadas: detalle y papelera

La vista **Aplicaciones** trabaja sobre lo que encontró el último escaneo
(Chrome, Edge, Firefox, Node.js/npm, Rust/Cargo, Python, Gradle,
Next.js/Nuxt, entre otras), no sobre la lista de programas instalados de
Windows:

- La lista ordena las apps/cachés detectadas por espacio consumido, con su
  porcentaje y archivos contados.
- Al hacer clic en una aplicación se muestra su nombre, el espacio detectado,
  los archivos y **dónde se encuentra**: cada carpeta encontrada por el escaneo
  (cachés de navegador, `node_modules`, `target`, etc.) con su tamaño.
- **Abrir carpeta** muestra una ubicación en el Explorador.
- **Enviar a la papelera** pide confirmación en un diálogo y mueve **esas
  carpetas detectadas** a la Papelera de Windows; después se vuelve a escanear
  para actualizar el informe. Podés restaurarlas desde la Papelera.
- No se desinstala el programa ni se toca el registro: solo se mueven las
  cachés/carpetas que el escaneo atribuyó a esa app. Las apps pueden
  regenerarlas; conviene cerrarlas antes de mover sus cachés.
- **Otros archivos** y **Temporales** agrupan archivos sueltos del escaneo, no
  una caché de aplicación; no se envían como app. Para archivos individuales
  usá las vistas **Archivos** o **Duplicados**; para limpiar `%TEMP%` usá la
  vista **Temporales**.
- Por seguridad se bloquean raíces de unidad, la carpeta de Windows, las
  raíces de `Program Files`, `ProgramData`, `AppData` y del perfil, y
  subcarpetas sensibles como `Common Files`, `WindowsApps`, `Package Cache` o
  la Papelera. Si una carpeta está en uso o requiere permisos de administrador,
  Windows devuelve el error, no se mueve y se muestra el motivo en pantalla.

### Temporales: limpiar %TEMP%

La vista **Temporales** analiza las carpetas temporales del usuario (`%TEMP%`,
`%TMP%`) y `%SystemRoot%\Temp`. El análisis corre en segundo plano y muestra el
total, la cantidad de archivos y el detalle de cada carpeta encontrada.

- **Actualizar** vuelve a analizar. La carpeta escaneada del informe (Descargas,
  Perfil, etc.) no interviene: los temporales del sistema se revisan siempre.
- **Borrar archivos temporales** pide confirmación con la cantidad y el espacio
  a liberar. El borrado es definitivo: no se envía a la Papelera y no se puede
  restaurar desde allí. Las aplicaciones pueden regenerar esos archivos.
- Se conservan las carpetas raíz (`%TEMP%` y `Temp` de Windows); solo se borra
  su contenido. No se siguen enlaces, junctions ni reparse points.
- Los archivos en uso o sin permisos se omiten y se cuentan al terminar. Si se
  borró el resto, se muestra **Limpieza parcial** con lo omitido; si no se pudo
  borrar nada, se informa el error. Al terminar se vuelve a analizar.
- Cerrá las aplicaciones abiertas antes de continuar para reducir archivos en
  uso. La vista no requiere permisos de administrador; lo que Windows no
  permita borrar queda omitido.

### Duplicados: enviar todas las copias a la papelera

En la vista **Duplicados**, la tarjeta **Copias duplicadas** permite enviar de
una sola vez todas las copias de los grupos del informe actual:

- El botón **Enviar todas las copias a la papelera** pide confirmación con la
  cantidad de copias y el espacio recuperable.
- Se conserva siempre el **Original** (keeper) de cada grupo; solo se mueven
  las copias. Si una ruta figura como keeper, queda excluida aunque aparezca
  repetida.
- Las copias se envían a la Papelera de Windows y al terminar se re-escanea
  automáticamente para actualizar el informe.
- La validación y el envío se hacen en segundo plano por lotes, así la ventana
  sigue respondiendo aunque haya miles de copias. Si una copia ya no existe o
  no se puede resolver, se informa el error; si una copia está en uso al
  moverla, se informa y el resto continúa. El botón actúa sobre los grupos
  encontrados en este informe (ver también la advertencia de búsqueda parcial
  en carpetas enormes).

## 4. Bandeja: ordenar Descargas (CLI/UI web)

Las acciones de organización con confirmación se pueden hacer desde la CLI o
desde la UI web de depuración (`filekeeper serve`):

1. Pulsar **Planificar**. No se mueve nada todavía.
2. Revisar la tabla: origen, destino, categoría, motivo y advertencias.
3. Leer los problemas y la cola de `Revisar/`. Un archivo con doble extensión,
   macro o ejecutable recibe una marca; no se ejecuta.
4. Pulsar **Aplicar el plan** y confirmar.
5. Si algo salió mal, abrir **Historial**, entrar a la operación y pulsar
   **Deshacer**.

El plan puede tardar en carpetas grandes; se puede cancelar. La aplicación nunca
sobrescribe: si el destino existe, agrega ` (1)`, ` (2)`, etc.

### Duplicados

Se comparan tamaño y SHA-256. El último keeper del grupo se protege: no se mueve
la única copia que quedaría. Según la política, el duplicado va a
`Revisar/Duplicados` o se deja en su lugar.

### Watcher

El watcher espera a que el tamaño se estabilice y aplica el plan por lotes. Se
puede pausar y reanudar desde la UI o la bandeja. Si un archivo falla varias
veces, se mueve a `Revisar/Errores` para no bloquear la cola.

Para probar una sola pasada desde consola:

```powershell
.\target\release\filekeeper.exe watch --once --stable-seconds 0
```

## 5. Archivos comprimidos (ZIP, 7z, RAR)

La extracción automática está desactivada por defecto. Se activa en
**Configuración → Permitir extracción automática** o con:

```powershell
$env:FILEKEEPER_UNPACK_ARCHIVES = "1"
```

Al aplicar el plan:

- el archivo se extrae a una carpeta junto al destino;
- cada archivo extraído se clasifica con las reglas activas y queda registrado
  en el detalle de la operación;
- los archivos extraídos **no se mueven otra vez**: permanecen dentro de la
  carpeta extraída;
- el undo restaura el archivo comprimido y borra la carpeta extraída si toda la
  operación queda deshecha.

La extracción rechaza rutas absolutas, `..`, symlinks/hardlinks, cifrado,
multi-volumen, nombres reservados de Windows y entradas que superen los límites
(512 MB por archivo, 2 GB por extracción, 10.000 archivos).

Un rechazo por entrada insegura manda el archivo a `Revisar/Sospechosos`; un
archivo corrupto o ilegible, a `Revisar/Errores`.

7z soporta LZMA, LZMA2 y COPY. Un códec no soportado rechaza la extracción sin
mover el archivo. RAR multi-volumen también se rechaza.

Extracción manual:

```powershell
.\target\release\filekeeper.exe unpack .\paquete.zip --output .\paquete
.\target\release\filekeeper.exe unpack .\paquete.7z --output .\paquete-7z
.\target\release\filekeeper.exe unpack .\paquete.rar --output .\paquete-rar
```

## 6. Limpieza: liberar espacio (CLI/UI web)

1. Ir a **Limpieza**.
2. Elegir la raíz a escanear (vacío = raíz vigilada).
3. Marcar si se incluyen duplicados y Docker.
4. Pulsar **Escanear**. Es un dry-run: no modifica archivos.
5. Revisar categorías, archivos más grandes y advertencias.
6. Seleccionar archivos y pulsar **Preparar cuarentena**.
7. Confirmar **Mover a cuarentena**.
8. Si hace falta, deshacer desde **Historial**.

El reporte se puede exportar a JSON o Markdown. Los volúmenes de Docker son
solo lectura y nunca se ofrecen para borrar.

La cuarentena vive en `%LOCALAPPDATA%\FileKeeper\quarantine`. No se borra sola:
la purga es explícita y por retención:

```powershell
.\target\release\filekeeper.exe quarantine-purge --days 30 --confirm
```

Sin `--confirm` no borra nada. La purga solo toca archivos dentro de la
cuarentena.

## 7. Historial y undo

El Historial lista las operaciones con estado, fecha y nota. **Ver** muestra los
archivos, destinos, errores y el contenido extraído.

**Deshacer** intenta devolver cada archivo a su origen. Si el origen está
ocupado, el archivo cambió o el destino ya no está, el undo falla para ese ítem y
lo informa; no fuerza ni sobrescribe.

## 8. Backup y restore

Backup consistente de la base:

```powershell
.\target\release\filekeeper.exe backup
.\target\release\filekeeper.exe backup --output D:\backup\filekeeper.db
```

Restaurar (detené la app antes; el restore crea un backup de seguridad):

```powershell
.\target\release\filekeeper.exe restore --from D:\backup\filekeeper.db --confirm
```

## 9. Referencia de consola

```text
filekeeper.exe scan <ruta>
filekeeper.exe organize [ruta] [--apply] [--recursive|--no-recursive]
                        [--skip-destination] [--root <ruta>]
filekeeper.exe undo <id> [--root <ruta>]
filekeeper.exe unpack <archivo> [--output <carpeta>]
filekeeper.exe backup [--output <archivo>]
filekeeper.exe restore --from <archivo> --confirm
filekeeper.exe quarantine-purge [--days 30] --confirm
filekeeper.exe serve [--port 8765]
filekeeper.exe start [--port 8765] [--tray] [--no-open]
filekeeper.exe watch [--once] [--stable-seconds N] [--tick-seconds N]
```

Ejemplos:

```powershell
# Dry-run de una carpeta concreta
.\target\release\filekeeper.exe organize C:\Users\Felipe\Downloads

# Aplicar de verdad, incluyendo subcarpetas
.\target\release\filekeeper.exe organize --apply --recursive

# Deshacer una operación
.\target\release\filekeeper.exe undo 12

# Solo UI/API, sin watcher
.\target\release\filekeeper.exe serve
```

## 10. Datos y desinstalación

```text
%LOCALAPPDATA%\FileKeeper\filekeeper.db     base SQLite
%LOCALAPPDATA%\FileKeeper\token             token local de la API
%LOCALAPPDATA%\FileKeeper\rules.yaml        reglas (si se editaron)
%LOCALAPPDATA%\FileKeeper\settings.json     configuración persistida
%LOCALAPPDATA%\FileKeeper\logs\             logs locales
%LOCALAPPDATA%\FileKeeper\backups\          backups por defecto
%LOCALAPPDATA%\FileKeeper\quarantine\       cuarentena reversible
```

Desinstalar desde **Configuración → Aplicaciones** elimina el programa y los
accesos directos. Los datos de arriba se conservan. Reinstalar la misma versión
reutiliza esa configuración y la base.

## 11. Problemas comunes

**No aparece la ventana nativa**

La ventana usa el renderer OpenGL local. Si no abre, ejecutá desde una consola
para ver el error:

```powershell
.\target\release\filekeeper.exe start --tray
```

Para diagnóstico sin ventana, `start --no-open` deja la API en
`http://127.0.0.1:8765` y `serve` sirve la UI web de depuración.

**No abre la UI o el puerto está ocupado**

```powershell
.\target\release\filekeeper.exe start --port 8877
```

Abrir `http://127.0.0.1:8877`.

**El watcher aparece en pausa**

Pulsar **Reanudar** en la UI o en la bandeja. Si hay otro proceso con el lock, la
UI muestra el heartbeat del watcher externo.

**Un archivo está bloqueado**

FileKeeper lo reporta y sigue con los demás. Cerrá el programa que lo tiene
abierto y volvé a planificar.

**Docker no responde**

La Limpieza sigue funcionando; la sección Docker muestra el error. Verificá con:

```powershell
docker info
docker system df --format "{{json .}}"
```

**Una extracción fue rechazada**

Mirar el Historial: el archivo puede estar en `Revisar/Sospechosos` o
`Revisar/Errores`. El detalle explica el motivo. No se ejecutó nada.

**El token no funciona**

El token está en `%LOCALAPPDATA%\FileKeeper\token`. La UI lo recibe al abrir la
página; si se copia una URL a otra ventana, puede faltar el token. Abrir la UI
desde la bandeja o desde `http://127.0.0.1:8765` de nuevo.

## 12. Seguridad y privacidad

- Solo escribe dentro de las raíces configuradas.
- No sobrescribe archivos.
- No sigue symlinks, junctions ni reparse points.
- No ejecuta, abre ni sube archivos.
- La API escucha solo en loopback y valida `Host`.
- Toda escritura exige el token local.
- Las respuestas llevan CSP, `nosniff`, `frame-ancestors 'none'` y
  `Cache-Control: no-store`.
- Los logs guardan rutas y metadata, no contenido.

## 13. Verificación y pendientes de esta versión

Verificado localmente: tests Rust, UI headless, clippy/fmt, instalador, CI,
extracción real ZIP/7z/RAR, headers de la API, rutas largas, archivos de solo
lectura, archivos bloqueados y Docker real.

Pendiente de una máquina/entorno que no está en esta sesión:

- Instalador en VM limpia.
- Recorrido manual con Narrator/NVDA.

Los comandos exactos están en [verificacion-manual.md](verificacion-manual.md).
Las limitaciones y el artefacto de esta versión están en
[release-notes-0.1.0.md](release-notes-0.1.0.md).
