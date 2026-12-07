# 0001 — Una sola app para las ideas 28 y 29

- **Estado:** aceptada
- **Fecha:** 2026-12-07
- **Contexto:** ideas 28 (descargas domésticas) y 29 (limpiador de disco).

## Contexto

Las dos ideas trabajan sobre el mismo sustrato:

- recorrer carpetas y juntar metadata;
- clasificar archivos y explicar la decisión;
- detectar duplicados por hash;
- mover o borrar sin romper nada;
- registrar lo hecho y poder deshacerlo.

La diferencia está en la política: Bandeja reacciona a archivos que llegan,
Limpieza analiza archivos que ya están. Si se construyen como dos apps, se
duplican inventario, reglas, journal, capa de seguridad, UI e historial.

## Decisión

Un solo proyecto, `filekeeper`, con dos módulos de negocio y un núcleo común.

```text
src/
  core/            inventario, reglas, safe_ops, journal, hashing, duplicados
  modules/downloads/   Bandeja (28)
  modules/cleanup/     Limpieza (29) — pendiente
  api.rs           API local + UI (frontend/)
```

Los módulos no se importan entre sí. Ambos usan `core`. La UI tiene dos modos
implementados, Bandeja e Historial; Limpieza queda para la segunda mitad.

## Alternativas consideradas

1. **Dos apps separadas.** Más simples de razonar por separado, pero duplican la
   parte peligrosa y crean dos definiciones de "seguro". Se descarta.
2. **Un solo flujo de "gestor de archivos".** Mezcla watcher, escaneo y limpieza
   en una sola pantalla. Difícil de explicar y de testear. Se descarta.
3. **Dos CLIs dentro del mismo repo, sin UI común.** Válido como fase 0, pero no
   escala al producto que se quiere. Se descarta como destino, no como paso.

## Consecuencias

- Una sola base SQLite, un solo journal, una sola capa de operaciones seguras.
- La UI comparte historial y configuración.
- El repo crece junto, pero los módulos quedan aislados.
- Si un módulo se vuelve un daemon siempre activo y el otro una herramienta
  ocasional, se pueden separar los procesos sin separar el código.
- El orden de construcción es: núcleo -> Bandeja -> Limpieza -> UI.

## Cuándo reconsiderar

- Si Limpieza necesita privilegios de administrador y Bandeja debe correr sin
  ellos, conviene separar el servicio privilegiado.
- Si el watcher necesita estar siempre activo y la limpieza es manual, se pueden
  separar los entrypoints manteniendo el núcleo compartido.
- Si el acoplamiento entre módulos empieza a crecer, se corta por imports: los
  módulos solo pueden depender de `core`.
