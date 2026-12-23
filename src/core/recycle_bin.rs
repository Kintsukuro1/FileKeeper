//! Envío seguro de carpetas detectadas a la Papelera de Windows.
//!
//! Valida que la carpeta exista, no sea un enlace y no toque ubicaciones
//! críticas de Windows. Mueve la carpeta completa con la API del shell.

use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// Comprueba que una carpeta se pueda mover a la papelera sin tocar rutas
/// críticas de Windows ni la raíz de una unidad.
pub fn validate_removable(source: &Path) -> Result<PathBuf, String> {
    validate_entry(source, true)
}

/// Igual que `validate_removable`, pero para archivos (copias duplicadas).
pub fn validate_removable_file(source: &Path) -> Result<PathBuf, String> {
    validate_entry(source, false)
}

fn validate_entry(source: &Path, expected_dir: bool) -> Result<PathBuf, String> {
    let missing = if expected_dir {
        "La carpeta detectada ya no existe o no se puede leer."
    } else {
        "La copia ya no existe o no se puede leer."
    };
    let metadata = std::fs::symlink_metadata(source).map_err(|_| missing.to_string())?;
    if metadata.file_type().is_symlink() || crate::core::inventory::is_link_like(source) {
        return Err(
            "La ubicación es un enlace o punto de unión; no se mueve por seguridad.".into(),
        );
    }
    let matches_kind = if expected_dir {
        metadata.is_dir()
    } else {
        metadata.is_file()
    };
    if !matches_kind {
        return Err(if expected_dir {
            "La ubicación detectada no es una carpeta.".into()
        } else {
            "La ubicación detectada no es un archivo.".into()
        });
    }
    let canonical = std::fs::canonicalize(source)
        .map_err(|error| format!("No se pudo resolver la ubicación: {error}"))?;
    let target = crate::core::safe_ops::strip_verbatim(&canonical);
    validate_protected(&target)?;
    Ok(target)
}

/// Envía una carpeta a la Papelera de Windows usando la API del shell.
/// Requiere confirmación previa en la interfaz.
pub fn move_to_recycle_bin(source: &Path) -> Result<(), String> {
    let target = validate_removable(source)?;
    imp::recycle(&target)
}

/// Envía un archivo a la Papelera de Windows usando la API del shell.
/// Requiere confirmación previa en la interfaz.
pub fn move_file_to_recycle_bin(source: &Path) -> Result<(), String> {
    let target = validate_removable_file(source)?;
    imp::recycle(&target)
}

/// Variante para archivos ya validados con `validate_removable_file`.
pub(crate) fn move_validated_file_to_recycle_bin(target: &Path) -> Result<(), String> {
    imp::recycle(target)
}

/// Envía varios archivos ya validados en una sola operación del shell.
pub(crate) fn move_validated_files_to_recycle_bin(targets: &[PathBuf]) -> Result<(), String> {
    if targets.is_empty() {
        return Ok(());
    }
    imp::recycle_batch(targets)
}

fn validate_protected(target: &Path) -> Result<(), String> {
    let normal_components = target
        .components()
        .filter(|component| matches!(component, Component::Normal(_)))
        .count();
    if normal_components < 2 {
        return Err(
            "La carpeta está demasiado cerca de la raíz de la unidad; no se mueve por seguridad."
                .into(),
        );
    }
    let target_norm = normalize_for_compare(target);
    let (exact_or_ancestors, blocked_descendants) = protected_paths();
    for protected in exact_or_ancestors {
        let protected_norm = normalize_for_compare(protected);
        if target_norm == protected_norm
            || format!("{protected_norm}\\").starts_with(&format!("{target_norm}\\"))
        {
            return Err(format!(
                "La carpeta toca una ubicación protegida de Windows ({}); no se mueve por seguridad.",
                protected.display()
            ));
        }
    }
    for protected in blocked_descendants {
        let protected_norm = normalize_for_compare(protected);
        if target_norm == protected_norm || target_norm.starts_with(&format!("{protected_norm}\\"))
        {
            return Err(format!(
                "La carpeta está dentro de una ubicación protegida de Windows ({}); no se mueve por seguridad.",
                protected.display()
            ));
        }
    }
    Ok(())
}

fn protected_paths() -> &'static (Vec<PathBuf>, Vec<PathBuf>) {
    static CACHE: OnceLock<(Vec<PathBuf>, Vec<PathBuf>)> = OnceLock::new();
    CACHE.get_or_init(build_protected_paths)
}

fn build_protected_paths() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut exact = Vec::new();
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
        if let Ok(value) = std::env::var(var) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                exact.push(PathBuf::from(trimmed));
            }
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        for name in ["Desktop", "Documents", "Downloads", "OneDrive"] {
            exact.push(PathBuf::from(&profile).join(name));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        exact.push(PathBuf::from(local).join("Programs"));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(base) = std::env::var(var) {
            for name in ["Common Files", "WindowsApps"] {
                exact.push(PathBuf::from(&base).join(name));
            }
        }
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        exact.push(PathBuf::from(&program_data).join("Package Cache"));
    }
    if let Ok(system_drive) = std::env::var("SystemDrive") {
        exact.push(PathBuf::from(&system_drive).join("$Recycle.Bin"));
    }
    let exact = exact
        .into_iter()
        .map(|path| canonical_or_self(&path))
        .collect();

    let mut descendants = Vec::new();
    for var in ["WINDIR", "SystemRoot"] {
        if let Ok(value) = std::env::var(var) {
            descendants.push(canonical_or_self(Path::new(&value)));
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(base) = std::env::var(var) {
            descendants.push(canonical_or_self(&Path::new(&base).join("Common Files")));
            descendants.push(canonical_or_self(&Path::new(&base).join("WindowsApps")));
        }
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        descendants.push(canonical_or_self(
            &Path::new(&program_data).join("Package Cache"),
        ));
    }
    if let Ok(system_drive) = std::env::var("SystemDrive") {
        descendants.push(canonical_or_self(
            &Path::new(&system_drive).join("$Recycle.Bin"),
        ));
    }
    (exact, descendants)
}

fn canonical_or_self(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .map(|canonical| crate::core::safe_ops::strip_verbatim(&canonical))
        .unwrap_or_else(|_| path.to_path_buf())
}

fn normalize_for_compare(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

#[cfg(windows)]
mod imp {
    use std::path::{Path, PathBuf};
    use std::ptr;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_WANTNUKEWARNING,
        SHFILEOPSTRUCTW, SHFileOperationW,
    };

    pub fn recycle(target: &Path) -> Result<(), String> {
        use std::os::windows::ffi::OsStrExt;

        let mut source: Vec<u16> = target.as_os_str().encode_wide().collect();
        if source.contains(&0) {
            return Err("La ruta del elemento no es válida.".into());
        }
        source.push(0);
        source.push(0);
        run_operation(&source)?;
        if target.exists() {
            return Err(
                "Windows no movió el elemento; puede estar en uso o requerir permisos de administrador."
                    .into(),
            );
        }
        Ok(())
    }

    pub fn recycle_batch(targets: &[PathBuf]) -> Result<(), String> {
        use std::os::windows::ffi::OsStrExt;

        if targets.len() == 1 {
            return recycle(&targets[0]);
        }
        let mut source = Vec::new();
        for target in targets {
            let units: Vec<u16> = target.as_os_str().encode_wide().collect();
            if units.contains(&0) {
                return Err("La ruta de un elemento no es válida.".into());
            }
            source.extend_from_slice(&units);
            source.push(0);
        }
        source.push(0);
        run_operation(&source)?;
        if let Some(remaining) = targets.iter().find(|target| target.exists()) {
            return Err(format!("Windows no movió {}", remaining.display()));
        }
        Ok(())
    }

    fn run_operation(source: &[u16]) -> Result<(), String> {
        let coinit = unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        let mut operation = SHFILEOPSTRUCTW {
            hwnd: ptr::null_mut(),
            wFunc: FO_DELETE,
            pFrom: source.as_ptr(),
            pTo: ptr::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_WANTNUKEWARNING)
                as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: ptr::null_mut(),
            lpszProgressTitle: ptr::null(),
        };
        let code = unsafe { SHFileOperationW(&mut operation) };
        if coinit >= 0 {
            unsafe {
                CoUninitialize();
            }
        }
        if operation.fAnyOperationsAborted != 0 {
            return Err("La operación se canceló antes de terminar.".into());
        }
        if code != 0 {
            return Err(recycle_error(code));
        }
        Ok(())
    }

    fn recycle_error(code: i32) -> String {
        let detail = match code {
            0x71 => {
                "acceso denegado; probá cerrar la aplicación o ejecutar con permisos suficientes"
            }
            0x78 => "acceso denegado",
            0x79 => "el elemento está en uso o no se encontró",
            0x7C => "ruta no válida",
            0x20 => "demasiados archivos abiertos",
            0x08 => "memoria insuficiente",
            _ => "error del shell de Windows",
        };
        format!("Windows no pudo mover el elemento a la papelera ({detail}; código 0x{code:X}).")
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::{Path, PathBuf};

    pub fn recycle(_target: &Path) -> Result<(), String> {
        Err("Enviar carpetas a la papelera solo está disponible en Windows.".into())
    }

    pub fn recycle_batch(_targets: &[PathBuf]) -> Result<(), String> {
        Err("Enviar archivos a la papelera solo está disponible en Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(windows)]
    #[test]
    fn rechaza_rutas_protegidas_y_acepta_una_carpeta() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir_all(&cache).unwrap();
        let validated = validate_removable(&cache).unwrap();
        assert_eq!(validated.file_name().unwrap().to_string_lossy(), "cache");

        let missing = dir.path().join("no-existe");
        assert!(validate_removable(&missing).is_err());

        let file = dir.path().join("archivo.txt");
        fs::write(&file, "x").unwrap();
        assert!(validate_removable(&file).is_err());

        for var in ["WINDIR", "ProgramFiles", "USERPROFILE", "LOCALAPPDATA"] {
            if let Ok(value) = std::env::var(var)
                && Path::new(&value).is_dir()
            {
                assert!(
                    validate_removable(Path::new(&value)).is_err(),
                    "debió rechazar {var}={value}"
                );
            }
        }
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let root = PathBuf::from(format!("{drive}\\"));
        assert!(validate_removable(&root).is_err());

        let copy = dir.path().join("copia.bin");
        fs::write(&copy, "copia").unwrap();
        assert!(validate_removable_file(&copy).is_ok());
        assert!(validate_removable(&copy).is_err());
        assert!(validate_removable_file(&cache).is_err());
        assert!(validate_removable_file(&dir.path().join("no-existe.bin")).is_err());
    }
}
