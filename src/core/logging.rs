//! Log local mínimo, sin contenido de archivos ni telemetría.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

const MAX_BYTES: u64 = 5 * 1024 * 1024;

pub fn append(data_dir: &Path, level: &str, message: &str) {
    let directory = data_dir.join("logs");
    if fs::create_dir_all(&directory).is_err() {
        return;
    }
    let path = directory.join("filekeeper.log");
    rotate_if_needed(&path);
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let _ = writeln!(
        file,
        "{} [{level}] {message}",
        chrono::Utc::now().to_rfc3339()
    );
}

fn rotate_if_needed(path: &Path) {
    let too_big = fs::metadata(path)
        .map(|metadata| metadata.len() >= MAX_BYTES)
        .unwrap_or(false);
    if !too_big {
        return;
    }
    let previous = path.with_extension("log.1");
    let _ = fs::remove_file(&previous);
    let _ = fs::rename(path, previous);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escribe_en_data_logs() {
        let dir = tempfile::tempdir().unwrap();
        append(dir.path(), "info", "hola");
        let text = fs::read_to_string(dir.path().join("logs").join("filekeeper.log")).unwrap();
        assert!(text.contains("[info] hola"));
    }
}
