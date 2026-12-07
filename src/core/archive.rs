//! Extracción ZIP segura. No se usa automáticamente en el watcher todavía:
//! primero se valida y se prueba como operación explícita.

use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use zip::ZipArchive;

const MAX_FILES: usize = 10_000;
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("no se pudo abrir {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("ZIP inválido: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("entrada insegura: {0}")]
    UnsafeEntry(String),
    #[error("el ZIP supera el límite de {0} archivos")]
    TooManyFiles(usize),
    #[error("el ZIP supera el límite de {0} bytes")]
    TooLarge(u64),
}

#[derive(Debug, Clone)]
pub struct UnpackReport {
    pub output: PathBuf,
    pub files: u64,
    pub bytes: u64,
}

pub fn extract_zip(archive: &Path, output: &Path) -> Result<UnpackReport, ArchiveError> {
    if output.exists() {
        return Err(ArchiveError::Io {
            path: output.to_path_buf(),
            source: io::Error::new(io::ErrorKind::AlreadyExists, "el destino ya existe"),
        });
    }
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|source| ArchiveError::Io {
        path: parent.to_path_buf(),
        source,
    })?;
    let staging = tempfile::Builder::new()
        .prefix(".filekeeper-unpack-")
        .tempdir_in(parent)
        .map_err(|source| ArchiveError::Io {
            path: parent.to_path_buf(),
            source,
        })?;

    let file = fs::File::open(archive).map_err(|source| ArchiveError::Io {
        path: archive.to_path_buf(),
        source,
    })?;
    let mut zip = ZipArchive::new(file)?;
    if zip.len() > MAX_FILES {
        return Err(ArchiveError::TooManyFiles(MAX_FILES));
    }

    let mut files = 0_u64;
    let mut bytes = 0_u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.into_owned();
        if is_unsafe_name(&name) {
            return Err(ArchiveError::UnsafeEntry(name));
        }
        if is_symlink(&entry) {
            return Err(ArchiveError::UnsafeEntry(format!("{name}: symlink")));
        }
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| ArchiveError::UnsafeEntry(name.clone()))?;
        if has_unsafe_component(&relative) {
            return Err(ArchiveError::UnsafeEntry(name));
        }
        let target = staging.path().join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|source| ArchiveError::Io {
                path: target.clone(),
                source,
            })?;
            continue;
        }
        let size = entry.size();
        if size > MAX_ENTRY_BYTES {
            return Err(ArchiveError::TooLarge(MAX_ENTRY_BYTES));
        }
        bytes = bytes.saturating_add(size);
        if bytes > MAX_BYTES {
            return Err(ArchiveError::TooLarge(MAX_BYTES));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|source| ArchiveError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&target)
            .map_err(|source| ArchiveError::Io {
                path: target.clone(),
                source,
            })?;
        let copied = io::copy(&mut entry, &mut out).map_err(|source| ArchiveError::Io {
            path: target.clone(),
            source,
        })?;
        if copied != size {
            return Err(ArchiveError::UnsafeEntry(format!(
                "{name}: tamaño declarado {size} pero extraído {copied}"
            )));
        }
        files += 1;
    }

    let staging_path = staging.keep();
    fs::rename(&staging_path, output).map_err(|source| ArchiveError::Io {
        path: output.to_path_buf(),
        source,
    })?;
    Ok(UnpackReport {
        output: output.to_path_buf(),
        files,
        bytes,
    })
}

fn has_unsafe_component(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    })
}

fn is_unsafe_name(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    let bytes = normalized.as_bytes();
    normalized.starts_with('/')
        || normalized.split('/').any(|component| component == "..")
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

fn is_symlink<R: Read + ?Sized>(entry: &zip::read::ZipFile<'_, R>) -> bool {
    entry
        .unix_mode()
        .is_some_and(|mode| mode & 0o170000 == 0o120000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn make_zip(path: &Path, entries: &[(&str, &[u8], u32)]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        for (name, content, mode) in entries {
            let options = SimpleFileOptions::default()
                .system(zip::System::Unix)
                .external_attributes(*mode << 16);
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn extrae_un_zip_valido() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("bueno.zip");
        make_zip(&archive, &[("docs/a.txt", b"hola", 0o644)]);
        let output = dir.path().join("salida");

        let report = extract_zip(&archive, &output).unwrap();

        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, 4);
        assert_eq!(fs::read(output.join("docs/a.txt")).unwrap(), b"hola");
    }

    #[test]
    fn rechaza_zip_slip_y_no_escribe_fuera() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("malo.zip");
        make_zip(&archive, &[("../fuera.txt", b"malo", 0o644)]);
        let output = dir.path().join("salida");

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!dir.path().join("fuera.txt").exists());
        assert!(!output.exists());
    }

    #[test]
    fn rechaza_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("link.zip");
        make_zip(&archive, &[("link", b"destino", 0o120777)]);
        let output = dir.path().join("salida");

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
    }

    #[test]
    fn rechaza_ruta_absoluta() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("abs.zip");
        make_zip(&archive, &[("/absoluta.txt", b"x", 0o644)]);
        let output = dir.path().join("salida");

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::UnsafeEntry(_)));
        assert!(!output.exists());
    }

    #[test]
    fn rechaza_destino_existente() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        make_zip(&archive, &[("a.txt", b"a", 0o644)]);
        let output = dir.path().join("salida");
        fs::create_dir(&output).unwrap();

        let error = extract_zip(&archive, &output).unwrap_err();

        assert!(matches!(error, ArchiveError::Io { .. }));
    }
}
