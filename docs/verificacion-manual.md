# Verificación manual pendiente

Estas pruebas no se pudieron ejecutar en la sesión de desarrollo. Los comandos
quedan listos para correrlos en una máquina limpia.

## 1. CI en GitHub Actions

Requiere un remoto Git y, opcionalmente, GitHub CLI.

```powershell
git remote add origin https://github.com/<usuario>/filekeeper.git
git push -u origin main
gh workflow run CI
gh run watch
```

Sin `gh`, pushear y abrir la pestaña Actions del repositorio. El workflow corre
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`,
`scripts\ui-e2e.ps1`, compila el instalador y ejecuta
`scripts\test-installer.ps1`.

## 2. Instalador en VM limpia

En una VM Windows 11 sin Rust ni Visual Studio:

```powershell
# Copiar dist\FileKeeper-0.1.0-setup.exe a la VM y ejecutarlo.
Start-Process "$env:USERPROFILE\Downloads\FileKeeper-0.1.0-setup.exe" -Wait
& "$env:LOCALAPPDATA\Programs\FileKeeper\filekeeper.exe" --version
```

Comprobar:

- [ ] Arranca con `start --tray` y aparece el icono de bandeja.
- [ ] La UI abre en el navegador y responde.
- [ ] Desinstalar desde Configuración deja intacto
      `%LOCALAPPDATA%\FileKeeper`.
- [ ] Reinstalar conserva configuración, base y reglas.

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

## 3. Docker con daemon real

Con Docker Desktop iniciado y `docker info` respondiendo:

```powershell
.\target\release\filekeeper.exe start
```

Abrir Limpieza, marcar Docker y escanear. Verificar:

- [ ] Aparecen filas de imágenes, contenedores, caché y volúmenes.
- [ ] Los volúmenes se muestran solo como advertencia, sin opción de borrar.
- [ ] Detener Docker y volver a escanear degrada con un error legible, sin
      romper el resto del reporte.

## 4. Lector de pantalla

Con Narrator (`Win + Ctrl + Enter`) o NVDA:

- [ ] Recorrer Configuración, Bandeja y Limpieza con Tab.
- [ ] Los checkboxes, botones y estados tienen nombre accesible.
- [ ] El diálogo de confirmación de apply se anuncia completo.
- [ ] La tabla de cuarentena y el reporte de Limpieza se pueden leer.

## 5. Extracción 7z/RAR manual

```powershell
$env:FILEKEEPER_UNPACK_ARCHIVES = "1"
.\target\release\filekeeper.exe unpack .\paquete.7z --output .\paquete-7z
.\target\release\filekeeper.exe unpack .\paquete.rar --output .\paquete-rar
```

Verificar además que se rechazan sin mover el archivo:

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
