# Roadmap

Plan detallado de lo que falta: [`docs/plan-desarrollo.md`](plan-desarrollo.md).

## Fase 0 — Núcleo

- [x] Estructura del repo.
- [x] API mínima con `/health`.
- [x] Inventario de solo lectura, sin seguir links.
- [x] Clasificación por extensión y marcas de riesgo.
- [x] Esquema SQLite para operaciones y escaneos.
- [x] Tests iniciales.
- [x] Escáner con progreso y cancelación.
- [x] Hash SHA-256 en streaming.
- [x] Reporte JSON/Markdown.
- [x] `safe_ops` con plan, apply y undo.
- [x] Journal integrado en la API (lectura y escritura autenticada).

## Fase 1 — Bandeja (28)

- [x] Comando manual `organize` con dry-run.
- [x] Reglas de destino y colisiones.
- [x] Detección de duplicados.
- [x] Cuarentena de sospechosos (a `Revisar/Sospechosos`; sin retención propia todavía).
- [x] Watcher con polling y estabilidad de tamaño (sin `watchdog`).
- [x] Estado del watcher visible en la UI y refresco automático al detectar movimientos.
- [x] Descompresión segura ZIP/7z/RAR automática, contenido extraído clasificado
  y registrado, con undo y extracción manual.
- [x] Reglas editables en YAML (`data/rules.yaml`).
- [x] Tests de integración con carpeta temporal.

## Fase 2 — Limpieza (29)

- [x] Escaneo por categorías.
- [x] Reporte dry-run exportable.
- [x] Detección de duplicados.
- [x] Top de archivos grandes.
- [x] Cachés de desarrollo.
- [x] Cachés de navegadores.
- [x] Integración con Docker (solo lectura).
- [x] Cuarentena y undo (purga CLI por retención).
- [x] Tests de seguridad: links, permisos, rutas largas y archivos bloqueados.

## Fase 3 — UI

- [x] UI HTML/JS sin build (servida por la API).
- [x] Pantalla Bandeja: plan, confirmación, cola de revisión.
- [x] Revisión accionable (mover a Clasificado, copiar ruta) y subcarpetas opcionales.
- [x] Pantalla Configuración: raíz, modo recursivo y reglas de ejemplo.
- [x] Pantalla Limpieza: escaneo, categorías, dry-run y cuarentena (purga por CLI).
- [x] Pantalla Historial: operaciones, detalle por archivo y undo.
- [x] Historial paginado, vista previa de lotes grandes y errores por archivo.
- [x] Token local para la API (escritura autenticada; la UI lo recibe en la página).
- [x] Accesibilidad y teclado (landmarks, foco visible, tablas semánticas,
  regiones live, nombres accesibles automatizados y zoom 200%; falta lector de
  pantalla manual).

## Fase 4 — Empaquetado

- [x] Script de arranque para Windows (`scripts/dev.ps1`).
- [x] Arranque conjunto de API y watcher (`filekeeper start`).
- [x] Icono de bandeja, pausa/reanudación y autoarranque opcional.
- [x] Script de instalador Inno Setup (compilado y smoke test local/CI).
- [x] Ejecutable único (`cargo build --release`).
- [x] Backup y restore de la base.
- [x] Documentación de uso (`docs/guia-uso.md`).
- [x] Notas de versión 0.1.0 y checksum del instalador.
- [x] Release candidate 0.1.0 preparado localmente.
- [ ] Prueba de desinstalación limpia en VM.

## Verificación de la release candidate

Verificado localmente:

- [x] `cargo test`, clippy, fmt y UI E2E.
- [x] Ventana nativa Rust con barra lateral y vistas separadas (eframe/egui):
  resumen, aplicaciones detectadas, duplicados, archivos, Docker y escaneo;
  accesos directos sin consola.
- [x] Aplicaciones detectadas: detalle de carpetas y envío a la Papelera con confirmación.
- [x] Duplicados: envío masivo de copias a la Papelera conservando el original.
- [ ] Portar acciones de Bandeja y cuarentena a la ventana nativa.
- [x] Instalador compila, instala, responde `--version` y desinstala limpio.
- [x] Extracción real ZIP/7z/RAR y clasificación del contenido.
- [x] CSP/token, rutas largas, solo lectura y archivos bloqueados.
- [x] Docker real, volúmenes locales y advertencia de solo lectura.
- [x] CI de GitHub Actions verde.
- [x] Guía de uso y notas de versión 0.1.0.

Pendiente de entorno externo (comandos en
[`docs/verificacion-manual.md`](verificacion-manual.md)):

- [ ] Instalador en VM Windows limpia.
- [ ] Recorrido manual con Narrator/NVDA.
## Port a Rust (completo)

La app quedó en Rust (`Cargo.toml` + `src/`). El Python de `backend/` se retiró;
su historia sigue en git.

- [x] Crate base, inventario, reglas YAML, hashing y duplicados.
- [x] CLI `scan`.
- [x] Journal y `safe_ops` (plan/apply/undo).
- [x] CLI `organize` con dry-run y `undo`.
- [x] API local con token y endpoints de lectura/escritura.
- [x] Watcher con índice de hashes en memoria.
- [x] UI.
- [x] Retirar `backend/` Python.

## Regla de avance

No se pasa a la fase siguiente sin tests de la anterior y sin probar el caso
peligroso: qué pasa si la app se cierra a mitad de una operación, si el archivo
está bloqueado, si el destino existe y si el usuario se arrepiente.
