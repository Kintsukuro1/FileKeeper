//! Configuración local. Todo se puede pisar con variables de entorno.

use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub downloads_root: PathBuf,
    pub destination_root: Option<PathBuf>,
    pub review_root: Option<PathBuf>,
    pub rules_path: PathBuf,
}

impl Settings {
    pub fn from_env() -> Self {
        let data_dir = env_path("FILEKEEPER_DATA_DIR", PathBuf::from("data"));
        let db_path = env_path("FILEKEEPER_DB_PATH", data_dir.join("filekeeper.db"));
        let downloads_root = env_path("FILEKEEPER_DOWNLOADS_ROOT", home_dir().join("Downloads"));
        let rules_path = env_path("FILEKEEPER_RULES_PATH", data_dir.join("rules.yaml"));

        Self {
            data_dir,
            db_path,
            downloads_root,
            destination_root: env_optional("FILEKEEPER_DESTINATION_ROOT"),
            review_root: env_optional("FILEKEEPER_REVIEW_ROOT"),
            rules_path,
        }
    }
}

fn env_path(name: &str, default: PathBuf) -> PathBuf {
    env::var_os(name).map(PathBuf::from).unwrap_or(default)
}

fn env_optional(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from)
}

fn home_dir() -> PathBuf {
    env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}
