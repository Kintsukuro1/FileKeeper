//!Retención de cuarentena. Solo borra dentro de la carpeta de cuarentena.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::core::inventory::is_link_like;

#[derive(Debug, Clone, Serialize, Default)]
pub struct PurgeReport {
    pub files: u64,
    pub bytes: u64,
    pub batches: u64,
}

pub fn purge(root: &Path, days: u64) -> Result<PurgeReport, String> {
    if !root.exists() {
        return Ok(PurgeReport::default());
    }
    if !root.is_dir() {
        return Err("la cuarentena no es una carpeta".into());
    }
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(days.max(1) * 86_400))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut report = PurgeReport::default();
    let entries = fs::read_dir(root).map_err(|error| format!("{}: {error}", root.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || is_link_like(&path) {
            continue;
        }
        if purge_directory(&path, cutoff, &mut report)? {
            let _ = fs::remove_dir(&path);
            report.batches += 1;
        }
    }
    Ok(report)
}

fn purge_directory(
    directory: &Path,
    cutoff: SystemTime,
    report: &mut PurgeReport,
) -> Result<bool, String> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => return Err(format!("{}: {error}", directory.display())),
    };
    let mut empty = true;
    for entry in entries.flatten() {
        let path = entry.path();
        if is_link_like(&path) {
            empty = false;
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            empty = false;
            continue;
        };
        if file_type.is_dir() {
            if !purge_directory(&path, cutoff, report)? {
                empty = false;
            } else {
                let _ = fs::remove_dir(&path);
            }
            continue;
        }
        if !file_type.is_file() {
            empty = false;
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            empty = false;
            continue;
        };
        let old = metadata
            .modified()
            .map(|time| time < cutoff)
            .unwrap_or(false);
        if old {
            let size = metadata.len();
            if fs::remove_file(&path).is_ok() {
                report.files += 1;
                report.bytes = report.bytes.saturating_add(size);
            } else {
                empty = false;
            }
        } else {
            empty = false;
        }
    }
    Ok(empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn purga_solo_lo_viejo() {
        let dir = tempfile::tempdir().unwrap();
        let batch = dir.path().join("batch-1");
        fs::create_dir_all(&batch).unwrap();
        let old = batch.join("viejo.bin");
        let new = batch.join("nuevo.bin");
        fs::write(&old, vec![1_u8; 16]).unwrap();
        fs::write(&new, vec![2_u8; 8]).unwrap();
        let file = File::options().write(true).open(&old).unwrap();
        file.set_times(
            fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(40 * 86_400)),
        )
        .unwrap();

        let report = purge(dir.path(), 30).unwrap();

        assert_eq!(report.files, 1);
        assert_eq!(report.bytes, 16);
        assert!(!old.exists());
        assert!(new.exists());
    }

    #[test]
    fn sin_cuarentena_no_falla() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(purge(&dir.path().join("nope"), 30).unwrap().files, 0);
    }
}
