# Frontend

Pendiente. La UI se construye cuando el núcleo de inventario, el journal y
`safe_ops` estén probados.

Propuesta: React + Vite + TypeScript, compilado a `dist/` y servido por FastAPI
en `127.0.0.1`. No se inicializa todavía para no agregar un build vacío al repo.

## Pantallas

1. **Bandeja:** carpeta vigilada, reglas, cola de revisión, historial.
2. **Limpieza:** raíces, categorías, dry-run, detalle por ítem, confirmación.
3. **Historial:** operaciones, items, undo.

## Reglas de UI

- Nunca un botón de borrar sin mostrar qué se pierde.
- El dry-run es el estado inicial de Limpieza.
- Los errores se muestran por archivo, no en un toast genérico.
- Nada de modales para acciones destructivas: pantalla de confirmación con
  resumen y conteo.
- Teclado y foco visibles desde el primer prototipo.
