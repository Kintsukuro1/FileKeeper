//! Limpieza de archivos temporales de Windows.
//!
//! Analiza y elimina el contenido de las carpetas temporales del usuario
//! (`%TEMP%`, `%TMP%`, `temp_dir`) y de `%SystemRoot%\Temp`. Nunca elimina las
//! carpetas raíz, no sigue enlaces/reparse points y omite elementos en uso o
//! sin permisos.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::core::safe_ops::strip_verbatim;

const MAX_RECORDED_ERRORS: usize = 6;

#[derive(Debug, Clone, Default)]
pub struct TempRootInfo {
    pub path: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct TempSummary {
    pub roots: Vec<TempRootInfo>,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct TempCleanResult {
    pub deleted_files: u64,
    pub freed_bytes: u64,
    pub removed_dirs: u64,
    pub skipped: u64,
    pub errors: Vec<String>,
}

/// Carpetas temporales válidas y existentes, sin duplicados.
pub fn roots() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for name in ["TEMP", "TMP"] {
        if let Ok(value) = env::var(name) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
            }
        }
    }
    candidates.push(env::temp_dir());
    if let Ok(windir) = env::var("WINDIR") {
        candidates.push(Path::new(&windir).join("Temp"));
    }

    let mut validated = Vec::new();
    for candidate in candidates {
        let Some(root) = validate_root(&candidate) else {
            continue;
        };
        let key = normalize_key(&root);
        if validated
            .iter()
            .any(|existing: &PathBuf| normalize_key(existing) == key)
        {
            continue;
        }
        validated.push(root);
    }
    validated
}

/// Analiza las carpetas temporales del sistema.
pub fn analyze() -> TempSummary {
    analyze_roots(&roots())
}

/// Limpia el contenido de las carpetas temporales del sistema.
pub fn clean() -> TempCleanResult {
    clean_roots(&roots())
}

pub fn analyze_roots(roots: &[PathBuf]) -> TempSummary {
    let mut summary = TempSummary::default();
    for root in roots {
        let mut files = 0_u64;
        let mut bytes = 0_u64;
        count_tree(root, &mut files, &mut bytes);
        summary.files = summary.files.saturating_add(files);
        summary.bytes = summary.bytes.saturating_add(bytes);
        summary.roots.push(TempRootInfo {
            path: root.to_string_lossy().into_owned(),
            files,
            bytes,
        });
    }
    summary
}

pub(crate) fn clean_roots(roots: &[PathBuf]) -> TempCleanResult {
    let mut result = TempCleanResult::default();
    for root in roots {
        clean_contents(root, true, &mut result);
    }
    result
}

fn count_tree(directory: &Path, files: &mut u64, bytes: &mut u64) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if is_link_metadata(&metadata) {
            continue;
        }
        if metadata.is_dir() {
            count_tree(&entry.path(), files, bytes);
        } else if metadata.is_file() {
            *files = files.saturating_add(1);
            *bytes = bytes.saturating_add(metadata.len());
        }
    }
}

fn clean_contents(directory: &Path, is_root: bool, result: &mut TempCleanResult) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            if !is_root {
                result.skipped = result.skipped.saturating_add(1);
            }
            push_error(result, format!("{}: {error}", directory.display()));
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            result.skipped = result.skipped.saturating_add(1);
            continue;
        };
        if is_link_metadata(&metadata) {
            result.skipped = result.skipped.saturating_add(1);
            continue;
        }
        if metadata.is_dir() {
            clean_contents(&path, false, result);
            if fs::remove_dir(&path).is_ok() {
                result.removed_dirs = result.removed_dirs.saturating_add(1);
            }
        } else if metadata.is_file() {
            let size = metadata.len();
            match fs::remove_file(&path) {
                Ok(()) => {
                    result.deleted_files = result.deleted_files.saturating_add(1);
                    result.freed_bytes = result.freed_bytes.saturating_add(size);
                }
                Err(error) => {
                    result.skipped = result.skipped.saturating_add(1);
                    push_error(result, format!("{}: {error}", path.display()));
                }
            }
        } else {
            result.skipped = result.skipped.saturating_add(1);
        }
    }
}

fn is_link_metadata(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn push_error(result: &mut TempCleanResult, message: String) {
    if result.errors.len() < MAX_RECORDED_ERRORS {
        result.errors.push(message);
    }
}

fn validate_root(candidate: &Path) -> Option<PathBuf> {
    let metadata = fs::metadata(candidate).ok()?;
    if !metadata.is_dir() {
        return None;
    }
    let canonical = strip_verbatim(&fs::canonicalize(candidate).ok()?);
    let name = canonical.file_name()?.to_string_lossy().to_lowercase();
    if name != "temp" && name != "tmp" {
        return None;
    }
    let target_norm = normalize_key(&canonical);
    for protected in protected_roots() {
        let protected_norm = normalize_key(&protected);
        if target_norm == protected_norm
            || format!("{protected_norm}\\").starts_with(&format!("{target_norm}\\"))
        {
            return None;
        }
    }
    if let Ok(windir) = env::var("WINDIR") {
        let windir_norm = normalize_key(&strip_verbatim(
            &fs::canonicalize(&windir).unwrap_or_else(|_| PathBuf::from(&windir)),
        ));
        let windows_temp = normalize_key(&strip_verbatim(
            &fs::canonicalize(Path::new(&windir).join("Temp"))
                .unwrap_or_else(|_| Path::new(&windir).join("Temp")),
        ));
        if target_norm.starts_with(&format!("{windir_norm}\\")) && target_norm != windows_temp {
            return None;
        }
    }
    Some(canonical)
}

fn protected_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for var in [
        "WINDIR",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "LOCALAPPDATA",
        "APPDATA",
        "USERPROFILE",
        "PUBLIC",
    ] {
        if let Ok(value) = env::var(var) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                roots.push(PathBuf::from(trimmed));
            }
        }
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        for name in ["Desktop", "Documents", "Downloads", "OneDrive"] {
            roots.push(PathBuf::from(&profile).join(name));
        }
    }
    if let Ok(system_drive) = env::var("SystemDrive") {
        roots.push(PathBuf::from(format!("{system_drive}\\")));
    }
    roots
}

fn normalize_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analiza_y_limpia_solo_el_contenido() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Temp");
        let nested = root.join("sub");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("a.tmp"), vec![1_u8; 100]).unwrap();
        fs::write(nested.join("b.tmp"), vec![2_u8; 50]).unwrap();

        let summary = analyze_roots(std::slice::from_ref(&root));
        assert_eq!(summary.files, 2);
        assert_eq!(summary.bytes, 150);
        assert_eq!(summary.roots.len(), 1);

        let result = clean_roots(std::slice::from_ref(&root));
        assert_eq!(result.deleted_files, 2);
        assert_eq!(result.freed_bytes, 150);
        assert_eq!(result.removed_dirs, 1);
        assert_eq!(result.skipped, 0);
        assert!(root.is_dir(), "la carpeta raíz no se borra");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

        let after = analyze_roots(std::slice::from_ref(&root));
        assert_eq!(after.files, 0);
        assert_eq!(after.bytes, 0);
    }

    #[cfg(windows)]
    #[test]
    fn raiz_temporal_valida_y_rechaza_rutas_generales() {
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path().join("Temp");
        fs::create_dir(&temp).unwrap();
        assert!(validate_root(&temp).is_some());

        let other = dir.path().join("Documentos");
        fs::create_dir(&other).unwrap();
        assert!(validate_root(&other).is_none());

        if let Ok(profile) = env::var("USERPROFILE") {
            assert!(validate_root(Path::new(&profile)).is_none());
        }
        let drive = env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        assert!(validate_root(Path::new(&format!("{drive}\\"))).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn raiz_ilegible_no_se_cuenta_como_elemento_omitido() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-existe");
        let result = clean_roots(std::slice::from_ref(&missing));
        assert_eq!(result.skipped, 0);
        assert!(!result.errors.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn omite_archivos_en_uso_y_borra_el_resto() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Temp");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("libre.tmp"), b"abc").unwrap();
        fs::write(root.join("bloqueado.tmp"), b"def").unwrap();
        let _lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(root.join("bloqueado.tmp"))
            .unwrap();

        let result = clean_roots(std::slice::from_ref(&root));

        assert_eq!(result.deleted_files, 1);
        assert_eq!(result.freed_bytes, 3);
        assert_eq!(result.skipped, 1);
        assert!(!root.join("libre.tmp").exists());
        assert!(root.join("bloqueado.tmp").exists());
        assert!(root.is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn no_sigue_junctions_ni_toca_el_destino() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Temp");
        let target = dir.path().join("target");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(root.join("propio.tmp"), b"12345").unwrap();
        fs::write(target.join("ajeno.txt"), b"no tocar").unwrap();
        let link = root.join("acceso");
        let created = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if !created {
            return;
        }

        let summary = analyze_roots(std::slice::from_ref(&root));
        assert_eq!(summary.files, 1);
        assert_eq!(summary.bytes, 5);

        let result = clean_roots(std::slice::from_ref(&root));
        assert_eq!(result.deleted_files, 1);
        assert_eq!(result.freed_bytes, 5);
        assert_eq!(result.skipped, 1);
        assert!(root.is_dir());
        assert!(target.join("ajeno.txt").exists());
        let _ = fs::remove_dir(&link);
    }
}
