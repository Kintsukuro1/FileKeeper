//! Watcher de la bandeja: polling con estabilidad, lock de instancia y
//! reintentos acotados. Reusa el mismo plan/apply que la CLI.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

use fs4::fs_std::FileExt;
use rusqlite::Connection;

use crate::config::Settings;
use crate::core::duplicates::HashCache;
use crate::core::inventory::{DEFAULT_SKIP_DIRS, FileEntry, ScanError, scan};
use crate::core::journal;
use crate::core::logging;
use crate::core::safe_ops::{
    MoveRequest, Plan, PlanItem, apply_plan, apply_plan_with_progress, plan_moves,
};
use crate::modules::downloads::organize::{OrganizeConfig, OrganizeError, plan_organize};

const MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone, Default)]
pub struct WatcherStatus {
    pub running: bool,
    pub paused: bool,
    pub started_at: Option<String>,
    pub last_tick: Option<String>,
    pub last_operation: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum WatcherError {
    #[error("Ya hay un watcher corriendo (lock en {0})")]
    AlreadyRunning(PathBuf),
    #[error("disco: {0}")]
    Io(#[from] io::Error),
    #[error("inventario: {0}")]
    Scan(#[from] ScanError),
    #[error("journal: {0}")]
    Journal(#[from] journal::JournalError),
    #[error("organize: {0}")]
    Organize(#[from] OrganizeError),
    #[error("safe_ops: {0}")]
    SafeOps(#[from] crate::core::safe_ops::SafeOpsError),
}

/// Detecta archivos cuyo tamaño no cambió durante `stable_after`.
pub struct StabilityTracker {
    stable_after: Duration,
    seen: HashMap<PathBuf, (u64, Instant)>,
}

impl StabilityTracker {
    pub fn new(stable_after: Duration) -> Self {
        Self {
            stable_after,
            seen: HashMap::new(),
        }
    }

    pub fn update(&mut self, entries: &[FileEntry], now: Instant) -> HashSet<PathBuf> {
        let present: HashSet<&PathBuf> = entries.iter().map(|entry| &entry.path).collect();
        self.seen.retain(|path, _| present.contains(path));

        let mut stable = HashSet::new();
        for entry in entries {
            let first_seen = match self.seen.get(&entry.path).copied() {
                Some((size, first_seen)) if size == entry.size => first_seen,
                _ => {
                    self.seen.insert(entry.path.clone(), (entry.size, now));
                    now
                }
            };
            if now.duration_since(first_seen) >= self.stable_after {
                stable.insert(entry.path.clone());
            }
        }
        stable
    }
}

pub fn run(
    settings: &Settings,
    config: Arc<RwLock<OrganizeConfig>>,
    once: bool,
    stable_seconds: u64,
    tick: Duration,
    status: Arc<Mutex<WatcherStatus>>,
) -> Result<(), WatcherError> {
    let lock_path = settings.data_dir.join("watcher.lock");
    fs::create_dir_all(&settings.data_dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)?;
    let acquired = {
        let mut acquired = false;
        for _ in 0..20 {
            if lock.try_lock_exclusive()? {
                acquired = true;
                break;
            }
            sleep(Duration::from_millis(50));
        }
        acquired
    };
    if !acquired {
        return Err(WatcherError::AlreadyRunning(lock_path));
    }
    let _lock = lock;
    {
        let mut current = status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        current.running = true;
        current.started_at = Some(journal::utc_now());
        current.error = None;
    }

    let mut conn = journal::open_journal(settings)?;
    let mut archive: Vec<FileEntry> = Vec::new();
    let mut last_roots: Option<(PathBuf, PathBuf)> = None;
    let mut cache = HashCache::new();
    let mut tracker = StabilityTracker::new(Duration::from_secs(stable_seconds));
    let mut attempts: HashMap<PathBuf, u32> = HashMap::new();
    let mut gave_up: HashSet<PathBuf> = HashSet::new();
    let mut seen_problems: HashSet<String> = HashSet::new();

    let initial = read_config(&config);
    println!("Watcher sobre {}", initial.watch_root.display());
    logging::append(
        &settings.data_dir,
        "info",
        &format!("watcher inicio root={}", initial.watch_root.display()),
    );
    if let Ok(initial_status) = status.lock() {
        write_heartbeat(settings, &initial.watch_root, &initial_status);
    }

    loop {
        let current_config = read_config(&config);
        let paused = paused_path(&settings.data_dir).exists();
        if let Ok(mut current) = status.lock() {
            current.paused = paused;
        }
        if paused {
            if let Ok(mut current) = status.lock() {
                current.last_tick = Some(journal::utc_now());
                write_heartbeat(settings, &current_config.watch_root, &current);
            }
            if once {
                break;
            }
            sleep(tick);
            continue;
        }
        let roots = (
            current_config.watch_root.clone(),
            current_config.destination_root.clone(),
        );
        if last_roots.as_ref() != Some(&roots) {
            archive = if current_config.destination_root.is_dir() {
                scan(&current_config.destination_root, DEFAULT_SKIP_DIRS)?
            } else {
                Vec::new()
            };
            cache.clear();
            last_roots = Some(roots);
        }

        let snapshot = plan_organize(
            &current_config.watch_root,
            &current_config,
            current_config.recursive,
            Some(&archive),
            Some(&mut cache),
        )?;

        for problem in &snapshot.plan.problems {
            let key = format!("{}:{}", problem.source.display(), problem.code);
            if seen_problems.insert(key) {
                println!(
                    "  problema: {} [{}]: {}",
                    problem.source.display(),
                    problem.code,
                    problem.message
                );
            }
        }

        let entries: Vec<FileEntry> = snapshot
            .decisions
            .iter()
            .filter(|decision| decision.entry.ok() && !gave_up.contains(&decision.entry.path))
            .map(|decision| decision.entry.clone())
            .collect();
        let stable = tracker.update(&entries, Instant::now());

        if snapshot.plan.problems.is_empty() {
            let items: Vec<PlanItem> = snapshot
                .plan
                .items
                .iter()
                .filter(|item| stable.contains(&item.source))
                .cloned()
                .collect();

            if !items.is_empty() {
                let plan = Plan {
                    items,
                    problems: Vec::new(),
                    allowed_roots: snapshot.plan.allowed_roots.clone(),
                    rules: snapshot.plan.rules.clone(),
                    review_root: snapshot.plan.review_root.clone(),
                };
                let result = apply_plan_with_progress(
                    &mut conn,
                    &plan,
                    "watch",
                    Some("watch"),
                    None,
                    None,
                    current_config.unpack_archives,
                )?;
                println!(
                    "Operación {}: {} movidos, {} fallidos",
                    result.operation_id, result.applied, result.failed
                );
                logging::append(
                    &settings.data_dir,
                    "info",
                    &format!(
                        "watcher operación={} movidos={} fallidos={}",
                        result.operation_id, result.applied, result.failed
                    ),
                );
                {
                    let mut current = status
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    current.last_operation = Some(result.operation_id);
                    write_heartbeat(settings, &current_config.watch_root, &current);
                }
                update_archive(&conn, &mut archive, &mut cache, &plan, result.operation_id)?;

                if !result.errors.is_empty() {
                    for (source, message) in &result.errors {
                        println!("  {}: {message}", source.display());
                        let count = attempts.entry(source.clone()).or_insert(0);
                        *count += 1;
                        if *count >= MAX_ATTEMPTS && !gave_up.contains(source) {
                            let moved = move_to_errors(&mut conn, &current_config, source)?;
                            gave_up.insert(source.clone());
                            if moved {
                                println!(
                                    "  {}: se dejó de reintentar y se movió a Revisar/Errores",
                                    source.display()
                                );
                            } else {
                                println!(
                                    "  {}: se dejó de reintentar; no se pudo mover a Errores",
                                    source.display()
                                );
                            }
                        }
                    }
                }

                for item in &plan.items {
                    if !result
                        .errors
                        .iter()
                        .any(|(source, _)| source == &item.source)
                    {
                        attempts.remove(&item.source);
                    }
                }
            }
        }

        {
            let mut current = status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            current.last_tick = Some(journal::utc_now());
            write_heartbeat(settings, &current_config.watch_root, &current);
        }

        if once {
            break;
        }
        sleep(tick);
    }

    let mut current = status
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    current.running = false;
    let root = read_config(&config).watch_root;
    write_heartbeat(settings, &root, &current);
    Ok(())
}

fn heartbeat_path(data_dir: &Path) -> PathBuf {
    data_dir.join("watcher.json")
}

pub fn paused_path(data_dir: &Path) -> PathBuf {
    data_dir.join("watcher.pause")
}

pub fn set_paused(data_dir: &Path, paused: bool) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = paused_path(data_dir);
    if paused {
        fs::write(path, b"paused\n")
    } else if path.exists() {
        fs::remove_file(path)
    } else {
        Ok(())
    }
}

pub fn read_heartbeat(data_dir: &Path) -> Option<serde_json::Value> {
    let path = heartbeat_path(data_dir);
    let metadata = fs::metadata(&path).ok()?;
    let age = metadata.modified().ok()?.elapsed().ok()?;
    if age > Duration::from_secs(10) {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_heartbeat(settings: &Settings, root: &Path, status: &WatcherStatus) {
    if fs::create_dir_all(&settings.data_dir).is_err() {
        return;
    }
    let Ok(text) = serde_json::to_string(&serde_json::json!({
        "running": status.running,
        "paused": status.paused,
        "started_at": status.started_at,
        "last_tick": status.last_tick,
        "last_operation": status.last_operation,
        "error": status.error,
        "root": root.to_string_lossy(),
    })) else {
        return;
    };
    let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&settings.data_dir) else {
        return;
    };
    let _ = std::io::Write::write_all(&mut tmp, text.as_bytes()).and_then(|_| {
        tmp.persist(heartbeat_path(&settings.data_dir))
            .map(|_| ())
            .map_err(|error| error.error)
    });
}

fn read_config(config: &Arc<RwLock<OrganizeConfig>>) -> OrganizeConfig {
    config
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
}

fn update_archive(
    conn: &Connection,
    archive: &mut Vec<FileEntry>,
    cache: &mut HashCache,
    plan: &Plan,
    operation_id: i64,
) -> Result<(), WatcherError> {
    let applied = journal::list_items(conn, operation_id, Some(journal::ITEM_APPLIED))?;
    let by_source: HashMap<&Path, &PlanItem> = plan
        .items
        .iter()
        .map(|item| (item.source.as_path(), item))
        .collect();

    for record in applied {
        let Some(destination) = record.destination.as_ref() else {
            continue;
        };
        let Some(source_item) = by_source.get(record.source.as_path()) else {
            continue;
        };
        archive.push(FileEntry {
            path: destination.clone(),
            size: source_item.size,
            mtime: source_item.mtime,
            error: None,
        });
        let digest = record.sha256.clone().or_else(|| source_item.sha256.clone());
        if let Some(digest) = digest {
            cache.insert(
                destination.clone(),
                (source_item.mtime, source_item.size, digest),
            );
        }
    }
    Ok(())
}

fn move_to_errors(
    conn: &mut Connection,
    config: &OrganizeConfig,
    source: &Path,
) -> Result<bool, WatcherError> {
    let name = source
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    let destination = config.review_root.join("Errores").join(name);
    let requests = [MoveRequest {
        source: source.to_path_buf(),
        destination,
        sha256: None,
    }];
    let plan = plan_moves(&requests, &config.allowed_roots(), false)?;
    if !plan.problems.is_empty() || plan.items.is_empty() {
        return Ok(false);
    }
    apply_plan(
        conn,
        &plan,
        "watch-errors",
        Some("watch: reintentos agotados"),
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn entry(path: &Path, size: u64) -> FileEntry {
        FileEntry {
            path: path.to_path_buf(),
            size,
            mtime: UNIX_EPOCH,
            error: None,
        }
    }

    #[test]
    fn espera_la_estabilidad_y_resetea_si_cambia_el_tamano() {
        let path = PathBuf::from("a.bin");
        let mut tracker = StabilityTracker::new(Duration::from_secs(3));
        let start = Instant::now();

        assert!(tracker.update(&[entry(&path, 10)], start).is_empty());
        assert!(
            tracker
                .update(&[entry(&path, 10)], start + Duration::from_secs(2))
                .is_empty()
        );
        assert!(
            tracker
                .update(&[entry(&path, 10)], start + Duration::from_secs(3))
                .contains(&path)
        );
        assert!(
            !tracker
                .update(&[entry(&path, 20)], start + Duration::from_secs(4))
                .contains(&path)
        );
    }

    #[test]
    fn estabilidad_cero_marca_en_el_primero() {
        let path = PathBuf::from("a.bin");
        let mut tracker = StabilityTracker::new(Duration::ZERO);

        let stable = tracker.update(&[entry(&path, 10)], Instant::now());

        assert!(stable.contains(&path));
    }

    #[test]
    fn el_lock_no_se_puede_tomar_dos_veces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("watcher.lock");
        let first = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        assert!(first.try_lock_exclusive().unwrap());

        let second = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();

        assert!(!second.try_lock_exclusive().unwrap());
    }
}
