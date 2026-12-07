# Roadmap

## Fase 0 — Núcleo

- [x] Estructura del repo.
- [x] API mínima con `/health`.
- [x] Inventario de solo lectura, sin seguir links.
- [x] Clasificación por extensión y marcas de riesgo.
- [x] Esquema SQLite para operaciones y escaneos.
- [x] Tests iniciales.
- [ ] Escáner con progreso y cancelación.
- [x] Hash SHA-256 en streaming.
- [ ] Reporte JSON/Markdown.
- [x] `safe_ops` con plan, apply y undo.
- [x] Journal integrado en la API (lectura; escritura espera el token).

## Fase 1 — Bandeja (28)

- [x] Comando manual `organize` con dry-run.
- [x] Reglas de destino y colisiones.
- [x] Detección de duplicados.
- [x] Cuarentena de sospechosos (a `Revisar/Sospechosos`; sin retención propia todavía).
- [ ] Watcher con debounce.
- [ ] Descompresión segura.
- [ ] Reglas editables.
- [x] Tests de integración con carpeta temporal.

## Fase 2 — Limpieza (29)

- [ ] Escaneo por categorías.
- [ ] Reporte dry-run exportable.
- [ ] Detección de duplicados.
- [ ] Top de archivos grandes.
- [ ] Cachés de desarrollo y navegadores.
- [ ] Integración con Docker (solo lectura).
- [ ] Cuarentena y undo.
- [ ] Tests de seguridad: links, permisos, rutas largas.

## Fase 3 — UI

- [ ] React + Vite.
- [ ] Pantalla Bandeja: reglas, cola de revisión, historial.
- [ ] Pantalla Limpieza: escaneo, categorías, dry-run, confirmación.
- [ ] Pantalla Historial: operaciones y undo.
- [x] Token local para la API (escritura autenticada; la UI lo recibe en la página).
- [ ] Accesibilidad y teclado.

## Fase 4 — Empaquetado

- [ ] Script de arranque para Windows.
- [ ] Backup de la base SQLite.
- [ ] Instalador o ejecutable.
- [ ] Documentación de uso.
- [ ] Prueba de restauración y desinstalación limpia.

## Port a Rust (en curso)

La app se migra a Rust (`Cargo.toml` + `src/`) para distribuir un solo `.exe` y
usar APIs nativas de Windows. El Python de `backend/` queda como referencia y
spec ejecutable hasta paridad; no se toca mientras tanto.

- [x] Crate base, inventario, reglas YAML, hashing y duplicados.
- [x] CLI `scan`.
- [ ] Journal y `safe_ops` (plan/apply/undo).
- [ ] CLI `organize` con dry-run y `undo`.
- [ ] API local con token y endpoints de lectura/escritura.
- [ ] Watcher con índice de hashes en memoria.
- [ ] UI.
- [ ] Retirar `backend/` Python.

## Regla de avance

No se pasa a la fase siguiente sin tests de la anterior y sin probar el caso
peligroso: qué pasa si la app se cierra a mitad de una operación, si el archivo
está bloqueado, si el destino existe y si el usuario se arrepiente.
