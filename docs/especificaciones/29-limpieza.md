# 29 — Limpieza (limpiador de disco con explicación)

## Objetivo

Mostrar qué ocupa espacio, explicar qué se puede borrar y cuánto cuesta
recuperarlo, y ejecutar solo lo que el usuario confirme. Primero entender;
después borrar.

## Fuera de alcance

- "Optimizaciones" de registro, RAM o velocidad.
- Borrar archivos personales por heurística.
- Desfragmentar discos.
- Requerir administrador para funcionar.
- Prometer espacio sin explicar qué se pierde.

## Flujo

1. El usuario elige raíces y categorías.
2. Se recorre el disco con `inventory`, sin seguir links.
3. Se agrupa por categoría y se calcula el espacio recuperable.
4. Se genera un reporte con:
   - tamaño por categoría y por raíz;
   - top de archivos grandes;
   - duplicados exactos;
   - edad y última modificación;
   - riesgo (`seguro`, `cuidado`, `no tocar`);
   - explicación de qué se pierde.
5. El usuario revisa el dry-run y exporta el reporte.
6. En v2, selecciona ítems y confirma. El borrado pasa por `safe_ops`.
7. La operación queda en el journal y se puede deshacer desde la cuarentena.
8. Los elementos no seleccionados no se tocan.

## Categorías

| Categoría | Qué incluye | Riesgo inicial |
|-----------|-------------|----------------|
| Temporales | `%TEMP%`, temporales de apps, instaladores a medio bajar | Seguro con excepciones |
| Cachés de navegador | Chrome, Edge, Firefox | Cuidado: borra sesión/caché, no contraseñas |
| Windows Update | `SoftwareDistribution\Download` | Cuidado: requiere admin; no borrar a mano |
| Cachés de desarrollo | `node_modules`, `.venv`, `__pycache__`, `target`, `.gradle`, `.next` | Cuidado: se regeneran, cuestan tiempo y datos |
| Docker | imágenes, contenedores detenidos, build cache, volúmenes | Peligroso: los volúmenes pueden tener datos |
| Archivos grandes | top N por tamaño | Solo lectura: no recomendar borrar |
| Instaladores viejos | `.exe`/`.msi` con más de N meses | Cuidado: pueden ser necesarios para reparar |
| Duplicados | mismo tamaño + mismo SHA-256 | Cuidado: conservar al menos una copia |

## Detección de duplicados

1. Agrupar por tamaño. Los grupos de un solo archivo se descartan.
2. Hashear solo los candidatos, en streaming, sin cargar el archivo en memoria.
3. Agrupar por SHA-256.
4. Elegir una copia a conservar:
   - la más antigua;
   - la que esté fuera de carpetas temporales;
   - la que tenga mejor ruta.
5. Mostrar las demás como candidatas, nunca borrar automáticamente.

## Reglas de seguridad

- Dry-run por defecto. Sin confirmación explícita, no se borra nada.
- Borrado a cuarentena propia (`data/quarantine/<operation_id>/`), no `unlink`
  directo, para permitir undo.
- No tocar `C:\Windows`, `Program Files`, `ProgramData` salvo categorías
  conocidas y en modo lectura.
- No tocar volúmenes de Docker por defecto.
- No hidratar archivos de OneDrive; si son placeholders, omitir.
- No seguir links, junctions ni reparse points.
- No borrar archivos bloqueados; registrar y seguir.
- No borrar la última copia de un duplicado.
- No borrar nada dentro de la carpeta de la app.

## Reporte

Formato inicial: JSON y Markdown. Campos:

```json
{
  "scan_id": 1,
  "root": "C:\\Users\\Felipe",
  "started_at": "2026-12-07T10:00:00Z",
  "finished_at": "2026-12-07T10:02:13Z",
  "files": 120345,
  "bytes": 98765432100,
  "categories": [
    {
      "name": "temporales",
      "bytes": 1234567890,
      "files": 456,
      "risk": "seguro",
      "explanation": "Archivos temporales; se regeneran solos."
    }
  ],
  "top_files": [],
  "duplicates": [],
  "warnings": []
}
```

## Casos borde

- Ruta sin permisos: omitir y avisar.
- Archivo que cambia durante el escaneo: registrar tamaño al momento de la
  lectura; no prometer consistencia.
- Disco externo desconectado: fallar el escaneo con un error claro.
- OneDrive placeholder: omitir y contar.
- Ruta larga: usar `\\?\` si hace falta.
- Archivos de sistema: no tocar.
- Docker no está corriendo: marcar la categoría como no disponible, no fallar
  todo.
- Escaneo enorme: progreso, cancelación y límite configurable.

## Criterios de aceptación

- [ ] El escaneo de una carpeta de prueba clasifica correctamente los archivos.
- [ ] El reporte muestra tamaño total, por categoría y top de archivos.
- [ ] Los duplicados se detectan por hash y se conserva al menos una copia.
- [ ] Un archivo sin permisos no rompe el escaneo.
- [ ] Un link o junction no se sigue.
- [ ] El dry-run no modifica nada (verificable por hash del árbol antes/después).
- [ ] La UI muestra la explicación y el riesgo antes de cualquier borrado.
- [ ] El borrado a cuarentena se puede deshacer.
- [ ] Docker apagado no rompe el reporte.

## Fases

1. **Escáner**: inventario + categorías + reporte dry-run.
2. **Duplicados**: tamaño + hash, reporte.
3. **UI**: tabla, filtros, exportación.
4. **Cuarentena**: mover a cuarentena, undo, retención.
5. **Docker y navegadores**: integraciones específicas.

## Métricas

- Espacio recuperable detectado.
- Porcentaje de falsos positivos.
- Tiempo de escaneo por 100k archivos.
- Undos exitosos.
- Cero archivos personales borrados sin confirmación.
