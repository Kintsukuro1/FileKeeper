# FileKeeper 0.1.0 — Release Candidate

- **Fecha:** 2026-12-22
- **Commit:** `2cba3d0851b63de3d9a74c2ce6124499c9591d2e`
- **Artefacto:** `dist/FileKeeper-0.1.0-setup.exe`
- **Tamaño:** 5.083.946 bytes
- **SHA-256:** `7524499CC06C06DAD567634DFD4F7455310787B36B373D4205E6D593D8455946`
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

### Distribución y seguridad

- Instalador Inno Setup, bandeja del sistema y autoarranque opcional.
- Los accesos directos abren la UI en una ventana de app (Edge/Chrome en modo
  app) sin consola visible; el autoarranque queda silencioso en la bandeja.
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
| `cargo test` | 192 tests: 118 lib + 50 API + 24 CLI |
| `cargo clippy --all-targets -- -D warnings` | limpio |
| `cargo fmt --check` | limpio |
| UI E2E headless | 68 checks, 0 fallos (390px, zoom 200%, modo claro) |
| Docker real | OK con Docker Desktop 4.94.0 / engine 29.8.2; aviso de volúmenes |
| CI GitHub Actions | verde: run `47936227805` |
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
- La ventana de app usa Edge o Chrome en modo app. Si no están instalados, se
  abre el navegador por defecto con la barra de direcciones.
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
4. Abrir FileKeeper desde Inicio o la bandeja; se abre la ventana de app sin
   consola. Revisar **Configuración**.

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
