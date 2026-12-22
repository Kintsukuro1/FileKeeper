# Plan de desarrollo para completar FileKeeper

## 0. Resumen ejecutivo

FileKeeper tiene hoy una Bandeja funcional: plan dry-run, watcher, clasificación,
duplicados, revisión, journal, undo y UI. Lo que falta para considerarlo un
producto completo no es un solo feature: es cerrar la Bandeja como aplicación de
escritorio y construir el módulo de Limpieza.

Este plan asume que **el alcance completo es la app de dos módulos** descrita en
el README (ideas 28 y 29). Si el alcance se recorta a Bandeja, se ejecutan M0,
M1 y el subconjunto de M2 que se mantenga, y se actualiza el README para declarar
Limpieza fuera de v1.

La estimación gruesa es **42–60 días ideales de un desarrollador**, con un
buffer del 20–30 % para pruebas manuales, empaquetado y casos de Windows: unas
**10–14 semanas** de calendario con un desarrollador. No es una promesa: es una
unidad para comparar alcance.

## 1. Definición de terminado

Una versión se considera completa cuando:

- Se instala en Windows 10/11 sin exigir Rust ni una terminal.
- Arranca en segundo plano, con bandeja del sistema y autoarranque opcional.
- La Bandeja configura raíz, destino, revisión, estabilidad y políticas desde la
  UI, sin editar archivos a mano.
- Limpieza tiene escaneo, reporte dry-run, explicación de riesgo y una pantalla
  propia.
- El borrado solo existe como movimiento a cuarentena, con undo y retención.
- Ninguna operación puede sobrescribir ni salir de las raíces permitidas.
- Una caída a mitad de operación se reconcilia al arrancar sin pérdida de datos.
- `cargo fmt`, `cargo clippy -D warnings`, tests Rust y UI E2E pasan en CI.
- El instalador, desinstalador y backup/restore se probaron en una máquina
  limpia.
- La documentación refleja la API y la UI reales, sin checklists obsoletos.

## 2. Estado de partida

| Área | Estado | Evidencia |
|------|--------|-----------|
| Inventario y reglas | Sólido, extensión + marcas | `src/core/inventory.rs`, `src/core/rules.rs` |
| `safe_ops` | Sólido: plan, apply, undo, colisiones | `src/core/safe_ops.rs` |
| Journal | Funcional, sin migraciones ni backup | `src/core/journal.rs:16` |
| Bandeja manual | Completa para el alcance actual | CLI `organize` y API |
| Watcher | Funcional por polling, sin shell de escritorio | `src/modules/downloads/watcher.rs` |
| API | Suficiente para Bandeja, sin scans ni jobs | `src/api.rs:246` |
| UI | Bandeja, Historial y Configuración | `frontend/index.html:39-176` |
| Limpieza | Ausente | no existe `src/modules/cleanup` |
| Distribución | Solo `cargo build --release` | `README.md:36-47` |
| CI/UI E2E | No versionado | no existe `.github` |
| Docs | Parcialmente desactualizadas | `docs/arquitectura.md:121-145` |

Base de referencia: commit `f81cd96`, 154 tests Rust, clippy/fmt limpios y 63
checks de UI headless.

## 2.1 Estado de avance

| Hito | Estado | Nota |
|------|--------|------|
| M0 | Completo | Cuatro ADR en `docs/decisiones/` |
| M1.1 Configuración | Completo | Destino, revisión, estabilidad y políticas |
| M1.2 Reglas | Completo | Editor con validación y backup |
| M1.3 Revisión | Completo | Procedencia y keeper |
| M1.4 Escritorio | Completo con límite | Instalador compilado y smoke test local; VM limpia queda en CI |
| M1.5 Datos/ops | Completo | Versión de esquema, backup, restore y log |
| M1.6 CI/UI | Completo | Harness versionado y workflow |
| M2.1 Jobs | Completo | Plan, apply y escaneos cancelables con progreso |
| M2.2 MIME/archivos | Completo | MIME + extracción segura ZIP/7z/RAR; contenido extraído clasificado y registrado con undo |
| M2.3 Watcher | Completo | Heartbeat, pausa/reanudación |
| M3 Limpieza dry-run | Completo | Categorías, top, duplicados, reporte y UI |
| M4 Cuarentena | Completo | Undo, última copia y purga CLI |
| M5 Integraciones | Parcial | Docker real, CI, CSP/headers, rutas largas, solo lectura, bloqueados, placeholders OneDrive, zoom 200% y ventana nativa con dashboard verificados; guía y notas 0.1.0 listas; VM limpia, lector de pantalla manual y portar acciones de Bandeja/Limpieza a la ventana nativa pendientes |

## 3. Principios de ejecución

1. **No perder archivos.** Cuarentena y journal antes que cualquier borrado.
2. **Dry-run primero.** Limpieza no borra hasta M4.
3. **No agregar framework de UI.** Sigue HTML/JS sin build.
4. **No agregar nube, telemetría ni ejecución de archivos.**
5. **Un cambio de alcance por ADR.** Tray vs servicio, formato de instalador,
   retención y categorías de Limpieza se deciden por escrito.
6. **Cada hito termina con tests y documentación.** No se pasa al siguiente con
   deuda de seguridad o de datos.
7. **Evitar sobreingeniería.** Un job runner se justifica porque lo necesitan
   plan/apply grandes y los escaneos de Limpieza; no se agregan microservicios ni
   una base distinta.

## 4. Hitos

### M0 — Decisiones, alcance y baseline (2 días)

Objetivo: evitar construir dos productos distintos por ambigüedad.

Tareas:

- **M0.1 ADR de alcance:** app completa (Bandeja + Limpieza) o Bandeja v1.
- **M0.2 ADR de distribución:** app de bandeja con tray/autoarranque, no servicio
  de Windows en v1. Instalador recomendado: Inno Setup; alternativa: WiX/MSIX.
- **M0.3 ADR de datos:** mover el estado a `%LOCALAPPDATA%\FileKeeper` en la
  versión instalada, mantener `FILEKEEPER_DATA_DIR` para portable/dev, y migrar
  el `data/` actual sin pérdida.
- **M0.4 ADR de borrado:** cuarentena con retención (30 días por defecto),
  restauración y borrado definitivo solo tras confirmación explícita.
- **M0.5 Baseline:** tag `v0.1.0`, issues por hito, CI mínimo.

Aceptación:

- Cuatro ADR aprobados en `docs/decisiones/`.
- Alcance de Limpieza v1 congelado: categorías incluidas y postergadas.
- Tag y checklist de release creados.

### M1 — Bandeja 1.0 instalable (13–18 días)

Objetivo: que una persona no técnica pueda instalar, configurar y usar la
Bandeja sin tocar YAML, entorno ni terminal.

#### M1.1 Configuración completa (2–3 días)

Backend:

- Extender `SettingsFile` y `Settings` con:
  - `destination_root`, `review_root`;
  - `stable_seconds` (mínimo 1);
  - `duplicate_policy` (`review`/`keep`);
  - `suspicious_policy` (`review`/`keep`);
  - `unpack_archives`;
  - `recursive` (mostrado como “Incluir subcarpetas”; no duplicar el campo).
- Validar: raíz existente, destino/revisión distintos, sin anidarse entre sí,
  rutas dentro de raíces permitidas.
- Mantener precedencia actual: env > `settings.json` > defaults. La UI debe
  rechazar cambios bloqueados por env con un mensaje claro.
- Persistir atómicamente y recargar en `start` y en `watch` externo.
- Pasar `stable_seconds` a `start` (hoy hardcodeado en `src/api.rs:282`).

UI:

- Formulario con raíz, destino, revisión, estabilidad, políticas y recursivo.
- Mostrar rutas efectivas y errores de validación por campo.
- No mostrar inputs de campos que el env tenga bloqueados.

Tests:

- Unitarios de parseo/validación.
- API PUT/GET con cada campo.
- Watch recarga configuración sin reiniciar.
- Migración de un `settings.json` viejo con solo raíz/recursivo.

#### M1.2 Editor de reglas (2 días)

- `PUT /api/rules` con validación YAML, backup del archivo anterior y respuesta
  con el error exacto si falla.
- UI: textarea editable, “Guardar”, “Restaurar ejemplo” y confirmación de
  recarga.
- Tests: YAML inválido no reemplaza el archivo; reglas válidas cambian la
  clasificación; reinicio conserva reglas.

#### M1.3 Revisión con semántica completa (2 días)

- `/api/review` devuelve `kind` (`duplicado`, `sospechoso`, `error`), `keeper`
  cuando aplica y motivo.
- UI muestra procedencia y una advertencia al aceptar un duplicado.
- Acciones mínimas: aceptar, copiar ruta y abrir carpeta contenedora.
- No agregar borrado en este hito.
- Tests: duplicado aceptado conserva keeper y no se pierde; sospechoso aceptado
  sale de Revisar; error de archivo no rompe la cola.

#### M1.4 Shell de escritorio, notificaciones e instalador (4–6 días)

- Tray icon con: abrir UI, pausar/reanudar watcher, salir.
- Instancia única: segunda ejecución enfoca la existente.
- Autoarranque opcional al iniciar sesión.
- Notificación Windows cuando el watcher mueve archivos o manda algo a Revisar.
- Instalador con Inno Setup: acceso directo, menú inicio, desinstalación.
- Migración de datos desde el layout portable.
- Prueba en VM limpia: instalar, ejecutar, cerrar, desinstalar, conservar datos
  según la decisión.

#### M1.5 Seguridad de datos y operación (2–3 días)

- `PRAGMA user_version` o tabla de migraciones; migraciones idempotentes.
- Backup automático antes de migrar y comando de restore documentado.
- Retención del journal (configurable) sin romper undo.
- Log a archivo rotativo en `data/logs/`; errores del watcher visibles en UI.
- Tests de backup/restore y arranque con DB vieja.

#### M1.6 CI y UI E2E versionados (1–2 días)

- Mover el harness CDP de `%TEMP%` a `tests/ui/` o `scripts/ui-smoke/`.
- Job de Windows: fmt, clippy, test, UI E2E en modo `serve` y `start`.
- Artefacto de release y capturas de fallo en CI.
- Regla: ningún PR entra con UI E2E rojo.

Aceptación de M1:

- Instalación limpia en Windows sin Rust.
- Configuración completa desde UI, sin YAML manual.
- Revisión con procedencia y acciones claras.
- Backup/restore probado.
- CI verde con tests Rust y UI.
- Cero P0 de Bandeja abiertos.

### M2 — Bandeja conforme a especificación (8–12 días)

Objetivo: cerrar los puntos de la especificación 28 que hoy están ausentes o
solo documentados.

#### M2.1 Jobs con progreso y cancelación (3–5 días)

- Módulo `jobs` con estados `queued/running/cancelled/failed/done`.
- `POST /api/jobs` para plan/apply; `GET /api/jobs/{id}`; `POST /api/jobs/{id}/cancel`.
- Token de cancelación cooperativo en el bucle de escaneo/hash/movimiento.
- UI: barra de progreso, archivos procesados, cancelar.
- Aplicar el plan mostrado sigue siendo la semántica por defecto.
- Tests: cancelar a mitad no deja items `planned` inconsistentes; reinicio
  reconcilia; no se mueve nada después de cancelar.

#### M2.2 MIME y archivos comprimidos (3–4 días)

- Detectar MIME por contenido para clasificar mejor, sin confiar solo en la
  extensión.
- Inspección de ZIP, 7z y RAR con dependencias puras de Rust (`zip`,
  `sevenz-rust2`, `unrar-rs`); sin binarios externos.
- `unpack_archives=false` por defecto; extracción manual con `filekeeper unpack`.
- Rechazar rutas absolutas, `..`, links internos, cifrado, multi-volumen y
  zip-slip.
- Extraer a temporal dentro del destino, registrar la salida en el journal y
  clasificar cada archivo extraído con las reglas activas. Los archivos quedan
  dentro de la carpeta extraída; el detalle se ve en la operación.
- Un rechazo por entrada insegura (zip-slip, links, cifrado) se mueve a
  `Revisar/Sospechosos`; un archivo corrupto o ilegible, a `Revisar/Errores`.
- Tests: ZIP/7z/RAR válidos, zip-slip en los tres formatos, symlink/reparse
  point, nombre reservado de Windows, límites, undo que borra la salida y
  contenido clasificado/persistido en el detalle de la operación.

#### M2.3 Watcher observable (2–3 días)

- Heartbeat de `watch` externo con última pasada, raíz y última operación.
- Pausa/reanudación desde tray y API.
- Tests de lock, heartbeat viejo y watcher caído.

Aceptación de M2:

- Un plan de miles de archivos se puede cancelar y no deja basura.
- ZIP con zip-slip se rechaza y va a Revisar/Sospechosos.
- La UI muestra estado real de un watcher externo, no solo “lock tomado”.

### M3 — Limpieza dry-run (8–12 días)

Objetivo: entregar la segunda mitad del producto sin borrar nada todavía.

#### M3.1 Módulo `cleanup` (4–5 días)

- Nuevo `src/modules/cleanup/`.
- Reusar `inventory`, reglas, hashing y `safe_ops`.
- Categorías v1:
  - temporales;
  - cachés de desarrollo (`node_modules`, `.venv`, `__pycache__`, `target`);
  - archivos grandes;
  - duplicados exactos.
- Reporte con: total, por categoría, top de archivos, duplicados, edad, riesgo
  (`seguro`/`cuidado`/`no tocar`) y explicación.
- Omitir links/junctions, placeholders de OneDrive y rutas sin permisos, con
  conteo de omitidos.
- No tocar `C:\Windows`, `Program Files` ni `ProgramData` fuera de categorías
  conocidas.

#### M3.2 API de escaneos (2–3 días)

- `POST /api/scans` crea un job de escaneo.
- `GET /api/scans/{id}` devuelve progreso/resumen.
- `GET /api/scans/{id}/report?format=json|md`.
- Token para crear/cancelar; lectura consistente con el resto.
- Persistir solo el resumen del escaneo, no el detalle completo.

#### M3.3 Pantalla Limpieza (2–4 días)

- Sección “Limpieza” en la UI.
- Elegir raíces y categorías, lanzar escaneo, ver progreso y cancelar.
- Tabla de categorías con riesgo, tamaño y explicación.
- Top de archivos y duplicados.
- Exportar JSON/Markdown y un botón dry-run sin acción destructiva.
- Accesibilidad y responsive desde el inicio, no al final.

Aceptación de M3:

- Escanear 100 000 archivos sin bloquear la UI.
- El reporte coincide con el árbol antes/después: dry-run no modifica nada.
- Un archivo sin permisos o un link no rompe el escaneo.
- Un escaneo cancelado no deja jobs zombis.

### M4 — Cuarentena, borrado seguro y undo (6–8 días)

Objetivo: que Limpieza pueda liberar espacio sin `unlink` directo ni pérdida de
datos.

- `safe_ops`/`quarantine`: mover a `data/quarantine/<operation_id>/`, con hash y
  metadata en journal.
- Retención configurable; limpieza de cuarentena solo tras confirmación.
- UI: selección de ítems, resumen de qué se pierde, confirmación explícita,
  progreso y undo.
- Undo restaura a la ruta original; si está ocupada, falla y lo explica.
- Tests: archivo bloqueado, disco lleno, corte de energía simulado, undo
  parcial, archivo que cambió, última copia de un duplicado.
- Prohibido borrar la última copia de un grupo de duplicados.

Aceptación de M4:

- No existe ningún borrado directo fuera de cuarentena.
- Un undo completo devuelve el árbol al estado anterior.
- La UI nunca borra sin mostrar categoría, tamaño y riesgo.
- Tests de crash/restart no pierden ni duplican archivos.

### M5 — Integraciones y cierre de calidad (5–8 días)

- Cachés de navegadores (Chrome/Edge/Firefox), solo lectura y con explicación.
- Docker: imágenes/containers/build cache; volúmenes nunca por defecto.
- OneDrive placeholders: omitir y contar; no hidratar.
- Rutas largas, permisos, archivos bloqueados y discos desconectados: tests
  dedicados.
- Auditoría visual: modo claro, 390 px, zoom 200 %, teclado y lector de pantalla.
- CSP y permisos del token; revisar headers de la API.
- Documentación final: README, arquitectura, API, roadmap y guía de usuario.
- Release candidate, notas de versión y prueba de desinstalación.

## 5. Orden de ataque y dependencias

```text
M0
 ├─ M1.1 Configuración ── M1.2 Reglas
 ├─ M1.3 Revisión
 ├─ M1.4 Shell/instalador
 └─ M1.5 Datos/ops ── M1.6 CI
        ↓
M2.1 Jobs ── M3.1 Cleanup ── M3.2 API ── M3.3 UI Limpieza
        ↓
M2.2 MIME/ZIP
        ↓
M4 Cuarentena/undo ── M5 Integraciones/pulido
```

Camino crítico: **M0 → M1.1 → M2.1 → M3 → M4**. La distribución (M1.4) y el
editor de reglas (M1.2) pueden ir en paralelo con M1.1, pero no se debe empezar
Limpieza real antes de tener jobs, cuarentena y tests de crash.

## 6. Backlog priorizado

### P0 — Sin esto no hay producto

- M1.1 configuración completa.
- M1.4 instalador, tray y autoarranque.
- M1.5 migraciones/backup.
- M2.1 progreso/cancelación.
- M3 Limpieza dry-run.
- M4 cuarentena y undo.

### P1 — Sin esto no cumple la especificación

- M1.2 editor de reglas.
- M1.3 semántica de revisión.
- M2.2 MIME/archivos.
- M2.3 watcher observable.
- M5 OneDrive/rutas largas/permisos.
- M1.6 CI/UI E2E.

### P2 — Calidad y escala, no bloqueante para v1

- filtros, búsqueda y acciones masivas en Historial/Revisión;
- notificaciones configurables;
- modo claro/oscuro manual;
- auto-update;
- exportación de journal;
- métricas locales de uso (sin telemetría remota).

## 7. Estrategia de pruebas

| Nivel | Qué cubre | Gate |
|-------|-----------|------|
| Unitarios Rust | reglas, paths, hashing, safe_ops | cada PR |
| Integración API | token, planes, apply, review, settings | cada PR |
| CLI | dry-run, apply, undo, watcher once | cada PR |
| UI E2E CDP | Bandeja, review, settings, auto-refresh, errores | cada PR que toque UI |
| Seguridad | links, junctions, `..`, long paths, permisos, OneDrive | M1 y M5 |
| Crash/restart | matar proceso a mitad de apply/undo | M1/M4 |
| Instalador | VM limpia, upgrade, uninstall | M1 |
| Performance | 10k/100k archivos, cancelación, memoria | M2/M3 |
| Accesibilidad | teclado, foco, lector, zoom, contraste | M5 |

Casos obligatorios antes de release:

- archivo bloqueado;
- destino existente;
- disco lleno/desconectado;
- zip-slip;
- última copia de un duplicado;
- corte de energía durante apply;
- restauración desde backup;
- desinstalación sin borrar datos del usuario.

## 8. Riesgos y mitigaciones

| Riesgo | Impacto | Mitigación |
|--------|---------|------------|
| Limpieza crece sin control | Alto | Congelar categorías v1; dry-run primero |
| Pérdida de datos al borrar | Crítico | Cuarentena, journal, undo, tests de crash |
| Docker/navegadores varían por versión | Medio | Integraciones read-only y opcionales |
| OneDrive placeholders/permisos | Medio | Omitir, contar y tests dedicados |
| Rutas largas/Windows | Medio | Pruebas con `\\?\`, límites y nombres inválidos |
| Instalador/tray agregan complejidad | Medio | Spike de 1 día antes de comprometer |
| Escaneos enormes bloquean la app | Alto | Jobs, progreso, cancelación y límites |
| UI sin CI | Medio | M1.6 antes de M3 |
| Docs desactualizadas | Bajo | Checklist de release y revisión por hito |

## 9. Decisiones que hay que tomar antes de empezar

1. ¿La v1 incluye Limpieza o se recorta del README? (recomendado: incluirla,
   porque es la mitad del producto).
2. ¿Tray + autoarranque o servicio de Windows? (recomendado: tray para v1).
3. ¿Inno Setup, WiX o MSIX? (recomendado: Inno Setup por simplicidad).
4. ¿Retención de cuarentena y política de borrado definitivo?
5. ¿Categorías de Limpieza v1 y cuáles quedan para v1.1?
6. ¿Datos en `%LOCALAPPDATA%` o junto al `.exe`? (recomendado: LocalAppData).
7. ¿Firma de código/auto-update en v1 o release manual?
8. ¿Se acepta una dependencia para 7z/RAR o solo ZIP en v1?

Sin estas decisiones, M1 y M3 pueden duplicar trabajo o producir una app que no
coincide con lo que el usuario espera.

## 10. Estimación

| Hito | Días ideales |
|------|--------------|
| M0 Decisiones | 2 |
| M1 Bandeja 1.0 | 13–18 |
| M2 Bandeja spec | 8–12 |
| M3 Limpieza dry-run | 8–12 |
| M4 Cuarentena/undo | 6–8 |
| M5 Integraciones/pulido | 5–8 |
| **Total** | **42–60** |

Con un desarrollador y buffer de pruebas/empaquetado: **10–14 semanas**. La
estimación no incluye firma de código, traducciones ni soporte multi-usuario.

## 11. Primer sprint concreto (2 semanas)

1. M0: ADRs de alcance, distribución, datos y borrado.
2. M1.1: backend de settings completo + tests; UI de configuración.
3. M1.2: `PUT /api/rules` + editor UI.
4. M1.6: mover el harness UI al repo y crear CI Windows.
5. Spike de M1.4: probar tray + autoarranque + Inno Setup en una VM.

Criterio de salida:

- Configuración completa editable sin YAML.
- Reglas editables desde la UI con validación.
- CI verde con Rust + UI E2E.
- Spike de instalador con decisión técnica tomada.
- Ningún P0 de Bandeja abierto al terminar.
