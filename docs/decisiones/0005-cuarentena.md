# 0005 — Borrado solo por cuarentena

- **Estado:** aceptada
- **Fecha:** 2026-12-07
- **Contexto:** Limpieza necesita liberar espacio sin `unlink` directo.

## Decisión

Ninguna operación borra un archivo directamente. Todo borrado confirmado se
mueve primero a:

```text
<data>/quarantine/<operation_id>/
```

El journal registra origen, destino, tamaño y hash. El usuario puede restaurar
desde la UI mientras la retención esté vigente. La retención inicial es de 30
días, configurable; el borrado definitivo de la cuarentena requiere confirmación
explícita y nunca toca la última copia de un grupo de duplicados.

## Consecuencias

- `safe_ops` necesita una operación de cuarentena además de move/undo.
- La UI debe explicar qué se pierde antes de mover.
- El disco necesita espacio libre temporal para cuarentena.
- Los tests de crash, disco lleno y undo parcial son obligatorios antes de
  habilitar borrado real.
