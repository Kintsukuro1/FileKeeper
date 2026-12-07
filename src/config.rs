//! Configuración local. Variables de entorno > `data/settings.json` > defaults.

use std::env;
use std::fs;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SettingsFile {
    downloads_root: Option<PathBuf>,
    recursive: Option<bool>,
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
    pub settings_path: PathBuf,
}

impl Settings {
    pub fn from_env() -> Self {
        let data_dir = env_path("FILEKEEPER_DATA_DIR", PathBuf::from("data"));
        let settings_path = data_dir.join("settings.json");
        let file = fs::read_to_string(&settings_path)
            .ok()
            .and_then(|text| serde_json::from_str::<SettingsFile>(&text).ok())
            .unwrap_or_default();

        let downloads_root = env::var_os("FILEKEEPER_DOWNLOADS_ROOT")
            .map(PathBuf::from)
            .or(file.downloads_root)
            .unwrap_or_else(|| home_dir().join("Downloads"));
        let recursive = env_bool("FILEKEEPER_RECURSIVE")
            .or(file.recursive)
            .unwrap_or(false);
        let db_path = env_path("FILEKEEPER_DB_PATH", data_dir.join("filekeeper.db"));
        let rules_path = env_path("FILEKEEPER_RULES_PATH", data_dir.join("rules.yaml"));

        Self {
            data_dir,
            db_path,
            downloads_root,
            destination_root: env_optional("FILEKEEPER_DESTINATION_ROOT"),
            review_root: env_optional("FILEKEEPER_REVIEW_ROOT"),
            rules_path,
            recursive,
            settings_path,
        }
    }
}

/// Persiste la raíz y el modo recursivo; el resto se deriva al arrancar.
/// Escribe a un temporal y lo renombra para que otro proceso nunca lea JSON a
/// medio escribir.
pub fn write_settings_file(path: &Path, downloads_root: &Path, recursive: bool) -> io::Result<()> {
    let file = SettingsFile {
        downloads_root: Some(downloads_root.to_path_buf()),
        recursive: Some(recursive),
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
}
