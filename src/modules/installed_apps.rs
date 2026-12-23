//! Aplicaciones instaladas en Windows y envío de su carpeta a la papelera.
//!
//! La lista sale de las claves `Uninstall` del registro (HKLM/HKCU, 32 y 64
//! bits). El tamaño es el estimado que informa Windows. Enviar a la papelera
//! mueve la carpeta de instalación completa; no ejecuta el desinstalador
//! oficial ni borra entradas del registro.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub estimated_bytes: Option<u64>,
    pub location: Option<String>,
}

pub fn list() -> Result<Vec<InstalledApp>, String> {
    imp::list()
}

/// Comprueba que la carpeta se pueda mover a la papelera sin tocar rutas
/// críticas de Windows ni la raíz de una unidad.
pub fn validate_removable(source: &Path) -> Result<PathBuf, String> {
    let metadata = std::fs::symlink_metadata(source)
        .map_err(|_| "La carpeta de instalación no existe o no se puede leer.".to_string())?;
    if metadata.file_type().is_symlink() || crate::core::inventory::is_link_like(source) {
        return Err(
            "La ubicación es un enlace o punto de unión; no se mueve por seguridad.".into(),
        );
    }
    if !metadata.is_dir() {
        return Err("La ubicación de instalación no es una carpeta.".into());
    }
    let canonical = std::fs::canonicalize(source)
        .map_err(|error| format!("No se pudo resolver la carpeta: {error}"))?;
    let target = crate::core::safe_ops::strip_verbatim(&canonical);
    validate_protected(&target)?;
    Ok(target)
}

/// Valida la carpeta de una aplicación y evita borrar carpetas compartidas o
/// que contengan/estén dentro de otra aplicación instalada.
pub fn removable_target(app: &InstalledApp, apps: &[InstalledApp]) -> Result<PathBuf, String> {
    let location = app.location.as_deref().ok_or_else(|| {
        "Windows no informa una carpeta de instalación para esta aplicación.".to_string()
    })?;
    let target = validate_removable(Path::new(location))?;
    let target_norm = normalize_for_compare(&target);
    for other in apps {
        if other.id == app.id {
            continue;
        }
        let Some(other_location) = other.location.as_deref() else {
            continue;
        };
        let other_path = std::fs::canonicalize(other_location)
            .map(|path| crate::core::safe_ops::strip_verbatim(&path))
            .unwrap_or_else(|_| PathBuf::from(other_location));
        let other_norm = normalize_for_compare(&other_path);
        if other_norm == target_norm {
            return Err(format!(
                "La carpeta también está registrada para «{}»; no se mueve una carpeta compartida.",
                other.name
            ));
        }
        if other_norm.starts_with(&format!("{target_norm}\\")) {
            return Err(format!(
                "La carpeta contiene otra aplicación instalada («{}»); no se mueve por seguridad.",
                other.name
            ));
        }
        if target_norm.starts_with(&format!("{other_norm}\\")) {
            return Err(format!(
                "La carpeta está dentro de otra aplicación instalada («{}»); no se mueve por seguridad.",
                other.name
            ));
        }
    }
    Ok(target)
}

/// Envía la carpeta de instalación a la Papelera de Windows usando la API del
/// shell. Requiere confirmación previa en la interfaz.
pub fn move_to_recycle_bin(source: &Path) -> Result<(), String> {
    let target = validate_removable(source)?;
    imp::recycle(&target)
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
        let protected_norm = normalize_for_compare(&protected);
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
        let protected_norm = normalize_for_compare(&protected);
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

fn protected_paths() -> (Vec<PathBuf>, Vec<PathBuf>) {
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
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::ptr;

    use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        REG_DWORD, REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
        RegQueryValueExW,
    };

    use super::{InstalledApp, canonical_or_self, expand_env};

    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_key(parent: HKEY, subkey: &str, flags: u32) -> Option<Key> {
        let name = wide(subkey);
        let mut handle: HKEY = ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(parent, name.as_ptr(), 0, flags, &mut handle) };
        (status == ERROR_SUCCESS).then_some(Key(handle))
    }

    fn query_string(key: &Key, name: &str) -> Option<String> {
        let value = wide(name);
        let mut kind = 0_u32;
        let mut size = 0_u32;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value.as_ptr(),
                ptr::null(),
                &mut kind,
                ptr::null_mut(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS
            || size == 0
            || (kind != REG_SZ && kind != REG_EXPAND_SZ)
            || size > 1024 * 1024
        {
            return None;
        }
        let mut buffer = vec![0_u8; size as usize];
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value.as_ptr(),
                ptr::null(),
                &mut kind,
                buffer.as_mut_ptr(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let (chunks, _) = buffer.as_chunks::<2>();
        let units: Vec<u16> = chunks
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let end = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else if kind == REG_EXPAND_SZ {
            Some(expand_env(trimmed))
        } else {
            Some(trimmed.to_string())
        }
    }

    fn query_dword(key: &Key, name: &str) -> Option<u32> {
        let value = wide(name);
        let mut kind = 0_u32;
        let mut data = [0_u8; 4];
        let mut size = data.len() as u32;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value.as_ptr(),
                ptr::null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut size,
            )
        };
        (status == ERROR_SUCCESS && kind == REG_DWORD && size == 4)
            .then(|| u32::from_le_bytes(data))
    }

    fn flag_enabled(key: &Key, name: &str) -> bool {
        query_dword(key, name) == Some(1)
            || query_string(key, name).is_some_and(|value| value.trim() == "1")
    }

    pub fn list() -> Result<Vec<InstalledApp>, String> {
        let views = [
            (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY, "HKLM64"),
            (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY, "HKLM32"),
            (HKEY_CURRENT_USER, KEY_READ | KEY_WOW64_64KEY, "HKCU64"),
            (HKEY_CURRENT_USER, KEY_READ | KEY_WOW64_32KEY, "HKCU32"),
        ];
        let mut apps = Vec::new();
        let mut seen = HashSet::new();
        let mut any_root = false;

        for (hive, flags, label) in views {
            let Some(root) = open_key(hive, UNINSTALL, flags) else {
                continue;
            };
            any_root = true;
            let mut index = 0_u32;
            loop {
                let mut name_buffer = [0_u16; 256];
                let mut length = name_buffer.len() as u32;
                let status = unsafe {
                    RegEnumKeyExW(
                        root.0,
                        index,
                        name_buffer.as_mut_ptr(),
                        &mut length,
                        ptr::null(),
                        ptr::null_mut(),
                        ptr::null_mut(),
                        ptr::null_mut(),
                    )
                };
                if status == ERROR_NO_MORE_ITEMS {
                    break;
                }
                index += 1;
                if status != ERROR_SUCCESS {
                    if index > 10_000 {
                        break;
                    }
                    continue;
                }
                let subkey = String::from_utf16_lossy(&name_buffer[..length as usize]);
                if let Some(app) = read_entry(&root, &subkey, label) {
                    let dedup = (
                        app.name.to_lowercase(),
                        app.version.clone().unwrap_or_default().to_lowercase(),
                        app.location.clone().unwrap_or_default().to_lowercase(),
                    );
                    if seen.insert(dedup) {
                        apps.push(app);
                    }
                }
            }
        }

        if !any_root {
            return Err(
                "No se pudo leer la lista de aplicaciones instaladas del registro de Windows."
                    .into(),
            );
        }
        apps.sort_by(|left, right| {
            right
                .estimated_bytes
                .unwrap_or(0)
                .cmp(&left.estimated_bytes.unwrap_or(0))
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        Ok(apps)
    }

    fn read_entry(root: &Key, subkey: &str, label: &str) -> Option<InstalledApp> {
        let key = open_key(root.0, subkey, KEY_READ)?;
        let name = query_string(&key, "DisplayName")?;
        if flag_enabled(&key, "SystemComponent") || flag_enabled(&key, "NoDisplay") {
            return None;
        }
        if query_string(&key, "ParentKeyName").is_some()
            || query_string(&key, "ReleaseType").is_some()
        {
            return None;
        }
        let uninstall = query_string(&key, "UninstallString");
        let quiet = query_string(&key, "QuietUninstallString");
        let install_location = query_string(&key, "InstallLocation");
        if install_location.is_none() && uninstall.is_none() && quiet.is_none() {
            return None;
        }
        let location = resolve_location(
            install_location.as_deref(),
            uninstall.as_deref(),
            quiet.as_deref(),
        );
        let estimated_bytes = query_dword(&key, "EstimatedSize")
            .filter(|kilobytes| *kilobytes > 0)
            .map(|kilobytes| u64::from(kilobytes).saturating_mul(1024));
        let version = query_string(&key, "DisplayVersion");
        let publisher = query_string(&key, "Publisher");
        Some(InstalledApp {
            id: format!("{label}\\{subkey}"),
            name,
            version,
            publisher,
            estimated_bytes,
            location,
        })
    }

    fn resolve_location(
        install_location: Option<&str>,
        uninstall: Option<&str>,
        quiet: Option<&str>,
    ) -> Option<String> {
        if let Some(location) = install_location {
            let cleaned = location.trim().trim_matches('"');
            if !cleaned.is_empty() {
                let path = PathBuf::from(expand_env(cleaned));
                if let Some(existing) = existing_dir(&path) {
                    return Some(existing);
                }
            }
        }
        for command in [uninstall, quiet].into_iter().flatten() {
            if let Some(dir) = location_from_command(command) {
                return Some(dir);
            }
        }
        None
    }

    fn existing_dir(path: &Path) -> Option<String> {
        if !path.is_dir() {
            return None;
        }
        let canonical = canonical_or_self(path);
        Some(canonical.to_string_lossy().into_owned())
    }

    pub(super) fn location_from_command(command: &str) -> Option<String> {
        let expanded = expand_env(command.trim());
        let program = program_from_command(&expanded)?;
        let program_path = Path::new(&program);
        let file_name = program_path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())?;
        if matches!(
            file_name.as_str(),
            "msiexec.exe" | "msiexec.com" | "rundll32.exe" | "cmd.exe" | "powershell.exe"
        ) {
            return None;
        }
        let dir = program_path.parent()?;
        let lower = dir.to_string_lossy().to_lowercase().replace('/', "\\");
        if lower.contains(r"\windows\installer")
            || lower.contains(r"\package cache")
            || lower.contains(r"\$recycle.bin")
            || lower.contains(r"\windows\system32")
            || lower.contains(r"\windows\syswow64")
        {
            return None;
        }
        existing_dir(dir)
    }

    fn program_from_command(command: &str) -> Option<String> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(rest) = trimmed.strip_prefix('"') {
            let end = rest.find('"')?;
            return Some(rest[..end].to_string());
        }
        let lower = trimmed.to_lowercase();
        for extension in [".exe", ".com", ".bat", ".cmd"] {
            if let Some(position) = lower.find(extension) {
                return Some(trimmed[..position + extension.len()].trim().to_string());
            }
        }
        trimmed.split_whitespace().next().map(ToString::to_string)
    }

    pub fn recycle(target: &Path) -> Result<(), String> {
        use std::os::windows::ffi::OsStrExt;

        use windows_sys::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
        };
        use windows_sys::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_WANTNUKEWARNING,
            SHFILEOPSTRUCTW, SHFileOperationW,
        };

        let mut source: Vec<u16> = target.as_os_str().encode_wide().collect();
        if source.contains(&0) {
            return Err("La ruta de la carpeta no es válida.".into());
        }
        source.push(0);
        source.push(0);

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
        if target.exists() {
            return Err(
                "Windows no movió la carpeta; puede estar en uso o requerir permisos de administrador."
                    .into(),
            );
        }
        Ok(())
    }

    fn recycle_error(code: i32) -> String {
        let detail = match code {
            0x71 => {
                "acceso denegado; probá cerrar la aplicación o ejecutar con permisos suficientes"
            }
            0x78 => "acceso denegado a la carpeta",
            0x79 => "la carpeta está en uso o no se encontró",
            0x7C => "ruta no válida",
            0x20 => "demasiados archivos abiertos",
            0x08 => "memoria insuficiente",
            _ => "error del shell de Windows",
        };
        format!("Windows no pudo mover la carpeta a la papelera ({detail}; código 0x{code:X}).")
    }
}

#[cfg(not(windows))]
mod imp {
    use super::InstalledApp;
    use std::path::Path;

    pub fn list() -> Result<Vec<InstalledApp>, String> {
        Ok(Vec::new())
    }

    pub fn recycle(_target: &Path) -> Result<(), String> {
        Err("Enviar carpetas a la papelera solo está disponible en Windows.".into())
    }
}

fn expand_env(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            if let Ok(value) = std::env::var(name) {
                out.push_str(&value);
            } else {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn expande_variables_de_entorno() {
        let expanded = expand_env(r"%SystemDrive%\Carpeta");
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "%SystemDrive%".into());
        assert_eq!(expanded, format!(r"{drive}\Carpeta"));
        assert_eq!(expand_env("sin % incompleto"), "sin % incompleto");
    }

    #[cfg(windows)]
    #[test]
    fn rechaza_rutas_protegidas_y_acepta_una_carpeta_de_aplicacion() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("MiApp");
        fs::create_dir_all(&app).unwrap();
        let validated = validate_removable(&app).unwrap();
        assert_eq!(validated.file_name().unwrap().to_string_lossy(), "MiApp");

        let missing = dir.path().join("no-existe");
        assert!(validate_removable(&missing).is_err());

        let file = dir.path().join("archivo.txt");
        fs::write(&file, "x").unwrap();
        assert!(validate_removable(&file).is_err());

        for var in ["WINDIR", "ProgramFiles", "USERPROFILE"] {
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
    }

    #[cfg(windows)]
    #[test]
    fn rechaza_carpetas_compartidas_o_anidadas_entre_aplicaciones() {
        let dir = tempfile::tempdir().unwrap();
        let vendor = dir.path().join("Vendor");
        let app_a = vendor.join("AppA");
        let app_b = vendor.join("AppB");
        fs::create_dir_all(&app_a).unwrap();
        fs::create_dir_all(&app_b).unwrap();

        let app = |id: &str, name: &str, location: &Path| InstalledApp {
            id: id.into(),
            name: name.into(),
            version: None,
            publisher: None,
            estimated_bytes: None,
            location: Some(location.to_string_lossy().into_owned()),
        };
        let vendor_app = app("vendor", "Vendor Suite", &vendor);
        let a = app("a", "App A", &app_a);
        let b = app("b", "App B", &app_b);
        let siblings = vec![a.clone(), b.clone()];

        assert!(removable_target(&a, &siblings).is_ok());
        let error = removable_target(&vendor_app, &siblings).unwrap_err();
        assert!(error.contains("contiene otra aplicación"), "{error}");

        let with_vendor = vec![vendor_app, a.clone(), b];
        let error = removable_target(&a, &with_vendor).unwrap_err();
        assert!(error.contains("dentro de otra aplicación"), "{error}");

        let shared = app("shared", "Compartida", &app_a);
        let error = removable_target(&shared, &[shared.clone(), a]).unwrap_err();
        assert!(error.contains("también está registrada"), "{error}");

        let no_location = InstalledApp {
            location: None,
            ..shared
        };
        assert!(removable_target(&no_location, &[]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn extrae_ubicacion_de_un_comando_de_desinstalacion() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Programa");
        fs::create_dir_all(&app).unwrap();
        let uninstaller = app.join("unins000.exe");
        fs::write(&uninstaller, "").unwrap();

        let command = format!("\"{}\" /SILENT", uninstaller.display());
        let found = location_from_command(&command).unwrap();
        assert!(found.to_lowercase().ends_with("programa"));

        assert!(location_from_command("MsiExec.exe /X{1234}").is_none());
        assert!(location_from_command("").is_none());
    }

    #[cfg(windows)]
    use super::imp::location_from_command;
}
