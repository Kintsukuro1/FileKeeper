//! Inventario de solo lectura. No mueve, no borra, no sigue links ni reparse
//! points.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".ruff_cache",
    "$RECYCLE.BIN",
    "System Volume Information",
];

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: SystemTime,
    pub error: Option<String>,
}

impl FileEntry {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("No existe la ruta: {0}")]
    NotFound(PathBuf),
    #[error("No es una carpeta: {0}")]
    NotADirectory(PathBuf),
}

/// Recorre `root` y devuelve archivos. Los errores por entrada van en
/// `FileEntry::error`; los directorios ilegibles se omiten como en `os.walk`.
pub fn scan(root: &Path, skip_dirs: &[&str]) -> Result<Vec<FileEntry>, ScanError> {
    if !root.exists() {
        return Err(ScanError::NotFound(root.to_path_buf()));
    }
    if !root.is_dir() {
        return Err(ScanError::NotADirectory(root.to_path_buf()));
    }

    let mut entries = Vec::new();
    walk(root, skip_dirs, &mut entries);
    Ok(entries)
}

fn walk(directory: &Path, skip_dirs: &[&str], entries: &mut Vec<FileEntry>) {
    let Ok(read_dir) = fs::read_dir(directory) else {
        return;
    };

    for item in read_dir.flatten() {
        let path = item.path();
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        if file_type.is_symlink() || is_link_like(&path) {
            continue;
        }

        if file_type.is_dir() {
            let skip = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| skip_dirs.contains(&name));
            if !skip {
                walk(&path, skip_dirs, entries);
            }
            continue;
        }

        if !file_type.is_file() {
            continue;
        }

        match item.metadata() {
            Ok(metadata) => entries.push(FileEntry {
                path,
                size: metadata.len(),
                mtime: metadata.modified().unwrap_or(UNIX_EPOCH),
                error: None,
            }),
            Err(error) => entries.push(FileEntry {
                path,
                size: 0,
                mtime: UNIX_EPOCH,
                error: Some(error.to_string()),
            }),
        }
    }
}

pub fn is_link_like(path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    metadata.file_type().is_symlink() || is_reparse_point(&metadata)
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cuenta_archivos_y_tamanos() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.txt"), b"hola").unwrap();
        let sub = root.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("b.bin"), b"12345").unwrap();

        let entries = scan(root.path(), DEFAULT_SKIP_DIRS).unwrap();
        let names: Vec<String> = entries
            .iter()
            .map(|entry| entry.path.file_name().unwrap().to_string_lossy().into())
            .collect();

        assert_eq!(names.len(), 2);
        assert!(names.contains(&"a.txt".to_string()));
        assert!(names.contains(&"b.bin".to_string()));
        assert_eq!(entries.iter().map(|entry| entry.size).sum::<u64>(), 9);
    }

    #[test]
    fn omite_directorios_ignorados() {
        let root = tempfile::tempdir().unwrap();
        let ignored = root.path().join("node_modules");
        fs::create_dir(&ignored).unwrap();
        fs::write(ignored.join("x.js"), b"x").unwrap();
        fs::write(root.path().join("ok.txt"), b"ok").unwrap();

        let entries = scan(root.path(), DEFAULT_SKIP_DIRS).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path.file_name().unwrap(), "ok.txt");
    }

    #[test]
    fn ruta_inexistente_falla() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("nope");

        let error = scan(&missing, DEFAULT_SKIP_DIRS).unwrap_err();

        assert!(matches!(error, ScanError::NotFound(_)));
    }
}
