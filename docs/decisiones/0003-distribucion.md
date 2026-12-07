# 0003 — Distribución: app de bandeja, no servicio

- **Estado:** aceptada
- **Fecha:** 2026-12-07
- **Contexto:** el watcher debe seguir funcionando sin una terminal abierta.

## Decisión

La v1 se distribuye como aplicación de escritorio Windows con icono en la
bandeja del sistema:

- abrir la UI;
- pausar/reanudar el watcher;
- salir;
- autoarranque opcional al iniciar sesión;
- notificaciones locales cuando hay movimientos.

No se implementa un servicio de Windows en v1. El instalador recomendado es
Inno Setup; WiX/MSIX queda como alternativa si aparece una necesidad de
distribución empresarial.

## Consecuencias

- Cerrar la ventana no debe matar el watcher; salir desde la bandeja sí.
- La segunda ejecución debe enfocar la instancia existente, no abrir otra.
- La app debe poder ejecutarse sin privilegios de administrador.
- El servicio queda como decisión futura si se necesita correr antes del login
  o para varios usuarios.
