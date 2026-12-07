# 0004 — Datos en LocalAppData

- **Estado:** aceptada
- **Fecha:** 2026-12-07
- **Contexto:** hoy el estado vive en `data/` junto al ejecutable de desarrollo.

## Decisión

La versión instalada guarda estado en:

```text
%LOCALAPPDATA%\FileKeeper\
  filekeeper.db
  settings.json
  rules.yaml
  token
  logs\
  backups\
  quarantine\
```

`FILEKEEPER_DATA_DIR` sigue existiendo para portable, tests y desarrollo. La
primera ejecución instalada migra el `data/` portable si existe y no hay estado
en LocalAppData.

## Consecuencias

- El instalador no escribe datos dentro de `Program Files`.
- Desinstalar no borra datos del usuario por defecto; se ofrece una opción
  explícita.
- Los backups y la cuarentena viven junto al journal y se pueden restaurar.
- La UI debe mostrar la ruta efectiva de datos.
