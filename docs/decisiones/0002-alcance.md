# 0002 — Alcance de la versión completa

- **Estado:** aceptada
- **Fecha:** 2026-12-07
- **Contexto:** el README define FileKeeper como Bandeja + Limpieza.

## Decisión

La versión completa incluye los dos módulos:

1. Bandeja: clasificación de Descargas, watcher, revisión, journal y undo.
2. Limpieza: escaneo de espacio, reporte, dry-run, cuarentena y undo.

No se declara “v1 completa” con solo Bandeja. Si el alcance se recorta por
tiempo, se recorta explícitamente en el README y se ejecuta M0, M1 y el
subconjunto de M2 que se mantenga.

## Consecuencias

- Limpieza se construye sobre el núcleo existente; no es una app aparte.
- El instalador debe entregar las dos pantallas.
- La definición de terminado incluye pruebas de Limpieza, no solo de Bandeja.
- El orden es: cerrar Bandeja instalable, jobs/progreso, Limpieza dry-run y
  recién después cuarentena/borrado.
