# Licencias de terceros

FileKeeper se distribuye bajo MIT. Estos componentes tienen sus propias
licencias.

## eframe / egui

- Licencia: MIT OR Apache-2.0; FileKeeper lo usa bajo Apache-2.0.
- Uso: ventana nativa y dashboard de escritorio.
- Texto Apache-2.0: [LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt).

## sevenz-rust2

- Licencia: Apache-2.0.
- Uso: lectura y extracción de archivos 7z.
- Texto completo: [LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt).

## unrar-rs

- Licencia: Apache-2.0 más la restricción de la licencia unRAR.
- Uso: lectura y extracción de archivos RAR. FileKeeper no crea archivos RAR.
- Texto completo de Apache-2.0: [LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt).

Restricción de la licencia unRAR, aplicable al motor RAR y a cualquier software
que lo enlace:

> UnRAR source code may be used in any software to handle RAR archives without
> limitations free of charge, but cannot be used to develop RAR (WinRAR)
> compatible archiver and to re-create RAR compression algorithm, which is
> proprietary. Distribution of modified UnRAR source code in separate form or
> as a part of other software is permitted, provided that full text of this
> paragraph, starting from "UnRAR source code" words, is included in license,
> or in documentation if license is not available, and in source code comments
> of resulting package.

Copyright de la implementación original de unRAR: Alexander Roshal. El crate
`unrar-rs` es mantenido por scryer-media/rarpar.
