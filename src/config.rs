//! Configuración local. Variables de entorno > `data/settings.json` > defaults.

use std::env;
use std::fs;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Qué hacer con un archivo dudoso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// Mover a `Revisar/`.
    #[default]
    Review,
    /// Dejarlo en la raíz sin moverlo.
    Keep,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SettingsFile {
    downloads_root: Option<PathBuf>,
    destination_root: Option<PathBuf>,
    review_root: Option<PathBuf>,
    recursive: Option<bool>,
    stable_seconds: Option<u64>,
    duplicate_policy: Option<Policy>,
    suspicious_policy: Option<Policy>,
    unpack_archives: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub downloads_root: PathBuf,
    pub destination_root: Option<PathBuf>,
    pub review_root: Option<PathBuf>,
    pub rules_path: PathBuf,
    pub recursive: bool,
    pub stable_seconds: u64,
    pub duplicate_policy: Policy,
    pub suspicious_policy: Policy,
    pub unpack_archives: bool,
    pub settings_path: PathBuf,
}

impl Settings {
    pub fn from_env() -> Self {
        let data_dir = env_path("FILEKEEPER_DATA_DIR", default_data_dir());
        let settings_path = data_dir.join("settings.json");
        let file = fs::read_to_string(&settings_path)
            .ok()
            .and_then(|text| serde_json::from_str::<SettingsFile>(&text).ok())
            .unwrap_or_default();

        let downloads_root = env::var_os("FILEKEEPER_DOWNLOADS_ROOT")
            .map(PathBuf::from)
            .or(file.downloads_root)
            .unwrap_or_else(|| home_dir().join("Downloads"));
        let destination_root =
            env_optional("FILEKEEPER_DESTINATION_ROOT").or(file.destination_root);
        let review_root = env_optional("FILEKEEPER_REVIEW_ROOT").or(file.review_root);
        let recursive = env_bool("FILEKEEPER_RECURSIVE")
            .or(file.recursive)
            .unwrap_or(false);
        let stable_seconds = env_u64("FILEKEEPER_STABLE_SECONDS")
            .or(file.stable_seconds)
            .unwrap_or(3)
            .clamp(1, 3600);
        let duplicate_policy = env_policy("FILEKEEPER_DUPLICATE_POLICY")
            .or(file.duplicate_policy)
            .unwrap_or_default();
        let suspicious_policy = env_policy("FILEKEEPER_SUSPICIOUS_POLICY")
            .or(file.suspicious_policy)
            .unwrap_or_default();
        let unpack_archives = env_bool("FILEKEEPER_UNPACK_ARCHIVES")
            .or(file.unpack_archives)
            .unwrap_or(false);
        let db_path = env_path("FILEKEEPER_DB_PATH", data_dir.join("filekeeper.db"));
        let rules_path = env_path("FILEKEEPER_RULES_PATH", data_dir.join("rules.yaml"));

        Self {
            data_dir,
            db_path,
            downloads_root,
            destination_root,
            review_root,
            rules_path,
            recursive,
            stable_seconds,
            duplicate_policy,
            suspicious_policy,
            unpack_archives,
            settings_path,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SettingsUpdate {
    pub downloads_root: PathBuf,
    pub destination_root: Option<PathBuf>,
    pub review_root: Option<PathBuf>,
    pub recursive: bool,
    pub stable_seconds: u64,
    pub duplicate_policy: Policy,
    pub suspicious_policy: Policy,
    pub unpack_archives: bool,
}

/// Persiste los campos editables; el resto se deriva al arrancar.
/// Escribe a un temporal y lo renombra para que otro proceso nunca lea JSON a
/// medio escribir.
pub fn write_settings_file(path: &Path, update: &SettingsUpdate) -> io::Result<()> {
    let file = SettingsFile {
        downloads_root: Some(update.downloads_root.clone()),
        destination_root: update.destination_root.clone(),
        review_root: update.review_root.clone(),
        recursive: Some(update.recursive),
        stable_seconds: Some(update.stable_seconds),
        duplicate_policy: Some(update.duplicate_policy),
        suspicious_policy: Some(update.suspicious_policy),
        unpack_archives: Some(update.unpack_archives),
    };
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let text = serde_json::to_string_pretty(&file).map_err(io::Error::other)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(format!("{text}\n").as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Un archivo ausente es válido (se usan env/defaults); uno ilegible o con JSON
/// roto no debe reemplazar la configuración viva del watcher.
pub fn settings_file_is_valid(path: &Path) -> bool {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<SettingsFile>(&text).is_ok(),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

fn env_path(name: &str, default: PathBuf) -> PathBuf {
    env::var_os(name).map(PathBuf::from).unwrap_or(default)
}

fn default_data_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(|path| PathBuf::from(path).join("FileKeeper"))
        .unwrap_or_else(|| PathBuf::from("data"))
}

fn env_optional(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from)
}

fn env_bool(name: &str) -> Option<bool> {
    let value = env::var(name).ok()?;
    match value.trim().to_lowercase().as_str() {
        "1" | "true" | "si" | "sí" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

fn env_u64(name: &str) -> Option<u64> {
    env::var(name).ok()?.trim().parse().ok()
}

fn env_policy(name: &str) -> Option<Policy> {
    match env::var(name).ok()?.trim().to_lowercase().as_str() {
        "review" | "revisar" => Some(Policy::Review),
        "keep" | "conservar" | "mantener" => Some(Policy::Keep),
        _ => None,
    }
}

fn home_dir() -> PathBuf {
    env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_invalidos_no_pisan_la_configuracion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        assert!(settings_file_is_valid(&path));
        fs::write(&path, "{\"downloads_root\": \"C:\\\\Descargas\"}\n").unwrap();
        assert!(settings_file_is_valid(&path));
        fs::write(&path, "{\"downloads_root\": ").unwrap();
        assert!(!settings_file_is_valid(&path));
    }

    #[test]
    fn escribe_todos_los_campos_editables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let update = SettingsUpdate {
            downloads_root: dir.path().join("Descargas"),
            destination_root: Some(dir.path().join("Destino")),
            review_root: Some(dir.path().join("Revisar")),
            recursive: true,
            stable_seconds: 7,
            duplicate_policy: Policy::Keep,
            suspicious_policy: Policy::Review,
            unpack_archives: true,
        };

        write_settings_file(&path, &update).unwrap();

        let saved: SettingsFile =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.downloads_root, Some(update.downloads_root));
        assert_eq!(saved.destination_root, update.destination_root);
        assert_eq!(saved.review_root, update.review_root);
        assert_eq!(saved.recursive, Some(true));
        assert_eq!(saved.stable_seconds, Some(7));
        assert_eq!(saved.duplicate_policy, Some(Policy::Keep));
        assert_eq!(saved.suspicious_policy, Some(Policy::Review));
        assert_eq!(saved.unpack_archives, Some(true));
    }
}
