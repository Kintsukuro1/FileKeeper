# Frontend

UI local en HTML + JS plano, sin build ni `node_modules`. La API de Rust sirve
`index.html` (con el token inyectado en un `<meta>`), `app.js` y `style.css`.

## Pantallas

1. **Bandeja:** plan dry-run, confirmación con conteo, cola de revisión con
   acciones para mover a Clasificado o copiar la ruta.
2. **Historial:** operaciones paginadas, detalle por archivo y undo.
3. **Configuración:** raíz vigilada, modo recursivo, ruta y ejemplo de reglas.
4. **Limpieza:** pendiente (segunda mitad del proyecto).

## Reglas de UI

- Nunca un botón de borrar sin mostrar qué se pierde.
- El dry-run es el estado inicial de Limpieza.
- Los errores se muestran por archivo, no en un toast genérico.
- Nada de modales para acciones destructivas: pantalla de confirmación con
  resumen y conteo.
- Teclado y foco visibles desde el primer prototipo.
