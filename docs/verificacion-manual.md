# Verificación manual pendiente

Estas comprobaciones requieren un entorno que no está disponible en la sesión de
desarrollo: remoto/CI, una VM limpia y un lector de pantalla humano. Docker real
ya se verificó localmente; los comandos de abajo permiten repetirlo.

Estado local ya verificado: 210 tests Rust, 68 checks de UI web headless,
clippy/fmt, instalador local, CI de GitHub Actions, extracción real ZIP/7z/RAR,
headers de API, rutas largas, solo lectura, archivos bloqueados, placeholders de
OneDrive, zoom 200%, Docker Desktop 4.94.0 / engine 29.8.2 y ventana nativa con
vistas separadas (capturas visuales revisadas, incluso a tamaño mínimo),
detalle de aplicaciones detectadas y envío de carpeta de prueba a la Papelera,
vista Temporales con análisis de `%TEMP%` en segundo plano, borrado definitivo
con confirmación, conservación de raíz y re-análisis verificados, y botón de
envío masivo de copias duplicadas con confirmación, aviso visible de búsqueda
parcial en Duplicados, envío por lotes en segundo plano y envío de archivo de
prueba a la Papelera.

## 1. CI en GitHub Actions

El workflow CI (Rust tests, UI E2E, instalador y smoke test) corre en cada push
a `main`. Los comandos siguientes sirven para repetirlo.

Requiere un repositorio remoto. GitHub CLI es opcional.

```powershell
git remote -v
gh auth status
git remote add origin https://github.com/<usuario>/filekeeper.git
git push -u origin main
gh workflow run CI
$run = gh run list --workflow CI --limit 1 --json databaseId --jq ".[0].databaseId"
gh run watch $run
```

Sin `gh`, después de `git push` abrir:

```text
https://github.com/<usuario>/filekeeper/actions
```

El workflow corre:

```text
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
.\scripts\ui-e2e.ps1
ISCC scripts\installer.iss
.\scripts\test-installer.ps1
```

Comprobar:

- [ ] El workflow termina en verde.
- [ ] El artefacto `installer` se descarga y tiene el `.exe`.
- [ ] El artefacto `ui-e2e` contiene capturas y no hay `ok: false`.
- [ ] El job de instalador no deja archivos en el directorio temporal.

## 2. Instalador en VM limpia

Crear una VM Windows 11 x64 sin Rust, Visual Studio ni Docker. Copiar
`dist\FileKeeper-0.1.0-setup.exe` y comparar el hash con
[release-notes-0.1.0.md](release-notes-0.1.0.md):

```powershell
Get-FileHash .\FileKeeper-0.1.0-setup.exe -Algorithm SHA256
```

Instalación silenciosa para la prueba:

```powershell
Start-Process .\FileKeeper-0.1.0-setup.exe -Wait -ArgumentList @(
  "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/TASKS="
)
& "$env:LOCALAPPDATA\Programs\FileKeeper\filekeeper.exe" --version
```

Comprobar:

- [ ] Responde `filekeeper 0.1.0`.
- [ ] Abrir el acceso directo abre la ventana nativa Rust sin consola ni navegador.
- [ ] `start --tray` muestra el icono de bandeja y abre la ventana nativa.
- [ ] La ventana nativa muestra la barra lateral con Resumen, Aplicaciones, Temporales, Duplicados, Archivos, Docker y Escaneo; el Resumen muestra apps, categorías, duplicados y el botón Abrir carpeta.
- [ ] La vista Temporales analiza `%TEMP%`, borra el contenido de una carpeta de prueba con confirmación, conserva la raíz y vuelve a mostrar 0 B.
- [ ] El icono de bandeja abre/enfoca la ventana y pausa/reanuda el watcher.
- [ ] La raíz por defecto es `%USERPROFILE%\Downloads`.
- [ ] Un archivo de prueba se clasifica y se puede deshacer.
- [ ] Desinstalar deja intacto `%LOCALAPPDATA%\FileKeeper`.

Desinstalación y comprobación de datos:

```powershell
& "$env:LOCALAPPDATA\Programs\FileKeeper\unins000.exe" `
  /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
if (Test-Path "$env:LOCALAPPDATA\Programs\FileKeeper") { throw "quedó el programa" }
if (-not (Test-Path "$env:LOCALAPPDATA\FileKeeper")) { throw "se perdieron los datos" }
```

Reinstalar y comprobar que la base, el token y las reglas siguen ahí.

Para probar desde fuentes en la VM:

```powershell
winget install --id Rustlang.Rustup -e
rustup default stable-msvc
git clone <repo> filekeeper
cd filekeeper
cargo test
.\scripts\ui-e2e.ps1
.\scripts\test-installer.ps1
```

`scripts\test-installer.ps1` instala en un directorio temporal; no reemplaza la
prueba en una VM limpia.

## 3. Docker con daemon real

Verificado localmente el 2026-12-07 con Docker Desktop 4.94.0 / engine 29.8.2:
el escaneo devolvió imágenes, contenedores, volúmenes locales y build cache, y
mostró la advertencia de volúmenes. Las líneas siguientes quedan como
re-verificación.

Con Docker Desktop instalado:

```powershell
if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
  throw "Docker CLI no está en PATH"
}
$docker = @(
  "$env:ProgramFiles\Docker\Docker\Docker Desktop.exe",
  "$env:LOCALAPPDATA\Docker\Docker Desktop.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($docker) { Start-Process $docker }
$deadline = (Get-Date).AddMinutes(5)
do {
  docker info *> $null
  if ($LASTEXITCODE -eq 0) { break }
  Start-Sleep -Seconds 5
} while ((Get-Date) -lt $deadline)
if ($LASTEXITCODE -ne 0) { throw "Docker no respondió" }
docker info --format "{{.ServerVersion}}"
docker system df --format "{{json .}}"
```

Arrancar la app:

```powershell
.\target\release\filekeeper.exe start
```

En **Limpieza**, marcar Docker y escanear. Comprobar:

- [ ] Aparecen filas de imágenes, contenedores, caché y volúmenes.
- [ ] Los volúmenes se muestran solo como advertencia, sin opción de borrar.
- [ ] El reporte dry-run no modifica Docker.
- [ ] Al cerrar Docker Desktop y volver a escanear, el error es legible y el
      resto del reporte sigue funcionando.

## 4. Lector de pantalla

Con Narrator (`Win + Ctrl + Enter`) o NVDA instalado:

1. Abrir la ventana nativa (`filekeeper.exe start --tray` o el acceso directo).
2. Recorrer con `Tab` y flechas: Bandeja, Historial, Limpieza, Configuración.
3. Activar un plan, abrir la confirmación y cancelar.
4. Abrir el detalle de una operación y el contenido extraído.
5. Recorrer la tabla de cuarentena y el reporte de Limpieza.

Comprobar:

- [ ] Cada checkbox, botón, campo y tabla tiene nombre y rol anunciados.
- [ ] El foco no queda atrapado ni se pierde al abrir/cerrar diálogos.
- [ ] Los mensajes de estado y error se anuncian (`aria-live`/`role=alert`).
- [ ] La confirmación de apply se lee completa antes de aplicar.
- [ ] Se puede completar un flujo sin usar el mouse.

## 5. Extracción ZIP/7z/RAR manual

```powershell
$env:FILEKEEPER_UNPACK_ARCHIVES = "1"
.\target\release\filekeeper.exe unpack .\paquete.7z --output .\paquete-7z
.\target\release\filekeeper.exe unpack .\paquete.rar --output .\paquete-rar
```

Verificar además que se rechazan sin extraer fuera del destino:

- [ ] 7z con contraseña.
- [ ] RAR multi-volumen (`part1.rar`, `part2.rar`).
- [ ] Cualquier archivo con una entrada `..\fuera.txt`.
- [ ] ZIP/7z/RAR que declare más de 512 MB por entrada.

Los rechazos por entrada insegura deben aparecer en `Revisar/Sospechosos`; los
archivos corruptos o ilegibles, en `Revisar/Errores`.

En el Historial, abrir la operación y comprobar:

- [ ] "Contenido extraído" muestra la cantidad de archivos y las categorías.
- [ ] Después del undo, la carpeta extraída desaparece y el detalle histórico
      sigue mostrando la clasificación registrada.

## 6. Checklist de cierre

- [x] CI verde (Rust tests, UI E2E, instalador y smoke test).
- [ ] Instalador probado en VM limpia.
- [x] Docker real probado (Docker Desktop 4.94.0 / engine 29.8.2).
- [ ] Narrator/NVDA probado.
- [x] Hash del artefacto actualizado en las notas de versión.
- [ ] Release candidate publicada.
