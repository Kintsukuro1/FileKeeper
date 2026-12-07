//! Reglas de la bandeja: qué destino le toca a cada archivo.
//!
//! Decide la política; mover, validar y registrar es de `safe_ops`. Nada de acá
//! toca el disco ni escribe en el journal.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::{Datelike, Utc};

use crate::config::{Policy, Settings};
use crate::core::duplicates::{DuplicateScan, HashCache, find_duplicates, find_duplicates_cached};
use crate::core::inventory::{DEFAULT_SKIP_DIRS, FileEntry, is_link_like, scan};
use crate::core::rules::{Flag, Rules, classify, load_rules};
use crate::core::safe_ops::{
    MoveRequest, Plan, SafeOpsError, is_within, plan_moves, strip_verbatim,
};

#[derive(Debug, thiserror::Error)]
pub enum OrganizeError {
    #[error("La ruta {0} ya está dentro de Clasificado o Revisar")]
    Managed(PathBuf),
    #[error("No se pudo leer {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("No existe la ruta: {0}")]
    NotFound(PathBuf),
    #[error("No es una carpeta: {0}")]
    NotADirectory(PathBuf),
    #[error(transparent)]
    SafeOps(#[from] SafeOpsError),
}

#[derive(Debug, Clone)]
pub struct OrganizeConfig {
    pub watch_root: PathBuf,
    pub destination_root: PathBuf,
    pub review_root: PathBuf,
    pub rules: Rules,
    pub rules_error: Option<String>,
    pub recursive: bool,
    pub stable_seconds: u64,
    pub duplicate_policy: Policy,
    pub suspicious_policy: Policy,
    pub unpack_archives: bool,
}

impl OrganizeConfig {
    pub fn from_settings(settings: &Settings, watch_root: Option<&Path>) -> Self {
        let root = match watch_root {
            Some(path) => absolute(path),
            None => absolute(&settings.downloads_root),
        };
        let root = strip_verbatim(&root);
        let destination_root = settings
            .destination_root
            .clone()
            .map(|path| strip_verbatim(&path))
            .unwrap_or_else(|| root.join("Clasificado"));
        let review_root = settings
            .review_root
            .clone()
            .map(|path| strip_verbatim(&path))
            .unwrap_or_else(|| root.join("Revisar"));
        let (rules, rules_error) = match load_rules(&settings.rules_path) {
            Ok(rules) => (rules, None),
            Err(error) => (Rules::default(), Some(error.to_string())),
        };
        Self {
            watch_root: root,
            destination_root,
            review_root,
            rules,
            rules_error,
            recursive: settings.recursive,
            stable_seconds: settings.stable_seconds,
            duplicate_policy: settings.duplicate_policy,
            suspicious_policy: settings.suspicious_policy,
            unpack_archives: settings.unpack_archives,
        }
    }

    pub fn allowed_roots(&self) -> Vec<PathBuf> {
        vec![
            self.watch_root.clone(),
            self.destination_root.clone(),
            self.review_root.clone(),
        ]
    }

    /// Destino normal para un archivo que el usuario aprobó desde `Revisar/`.
    pub fn accept_destination(&self, entry: &FileEntry) -> PathBuf {
        let classification = classify(&entry.path, &self.rules);
        let name = entry
            .path
            .file_name()
            .map(|name| name.to_os_string())
            .unwrap_or_default();
        self.destination_root
            .join(classification.category)
            .join(year(entry).to_string())
            .join(name)
    }
}

#[derive(Debug, Clone)]
pub struct Decision {
    pub entry: FileEntry,
    pub destination: PathBuf,
    pub category: String,
    pub flags: Vec<Flag>,
    pub reason: String,
    pub duplicate: bool,
    pub keep: bool,
    pub sha256: Option<String>,
}

impl Decision {
    pub fn suspicious(&self, rules: &Rules) -> bool {
        self.flags.iter().any(|flag| {
            rules
                .suspicious_flags
                .iter()
                .any(|name| name == flag.as_str())
        })
    }
}

#[derive(Debug, Clone)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct OrganizePlan {
    pub plan: Plan,
    pub decisions: Vec<Decision>,
    pub skipped: Vec<Skipped>,
    pub duplicates: DuplicateScan,
    pub folders_skipped: usize,
    pub recursive: bool,
}

pub fn decide(
    entry: &FileEntry,
    config: &OrganizeConfig,
    duplicate: bool,
    sha256: Option<String>,
) -> Decision {
    let name = entry
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();

    if let Some(error) = &entry.error {
        return Decision {
            entry: entry.clone(),
            destination: config.review_root.join("Errores").join(name),
            category: "error".into(),
            flags: Vec::new(),
            reason: format!("no se pudo leer: {error}"),
            duplicate,
            keep: false,
            sha256,
        };
    }

    let classification = classify(&entry.path, &config.rules);
    let suspicious = classification.flags.iter().any(|flag| {
        config
            .rules
            .suspicious_flags
            .iter()
            .any(|name| name == flag.as_str())
    });

    let keep = (suspicious && config.suspicious_policy == Policy::Keep)
        || (!suspicious && duplicate && config.duplicate_policy == Policy::Keep);
    let destination = if keep {
        entry.path.clone()
    } else if suspicious {
        config.review_root.join("Sospechosos").join(name)
    } else if duplicate {
        config.review_root.join("Duplicados").join(name)
    } else {
        config
            .destination_root
            .join(&classification.category)
            .join(year(entry).to_string())
            .join(name)
    };

    Decision {
        entry: entry.clone(),
        destination,
        category: classification.category,
        flags: classification.flags,
        reason: classification.reason,
        duplicate,
        keep,
        sha256,
    }
}

pub fn plan_organize(
    path: &Path,
    config: &OrganizeConfig,
    recursive: bool,
    archive: Option<&[FileEntry]>,
    hash_cache: Option<&mut HashCache>,
) -> Result<OrganizePlan, OrganizeError> {
    let origin = absolute(path);
    if is_within(
        &origin,
        &[config.destination_root.clone(), config.review_root.clone()],
    ) {
        return Err(OrganizeError::Managed(origin));
    }

    let (entries, skipped, folders_skipped) = collect(&origin, config, recursive)?;

    let owned_archive;
    let archive = match archive {
        Some(entries) => entries,
        None => {
            owned_archive = if config.destination_root.is_dir() {
                scan(&config.destination_root, DEFAULT_SKIP_DIRS).unwrap_or_default()
            } else {
                Vec::new()
            };
            owned_archive.as_slice()
        }
    };

    let duplicates = match hash_cache {
        Some(cache) => find_duplicates_cached(&entries, archive, cache),
        None => find_duplicates(&entries, archive),
    };
    let candidate_paths: HashSet<&Path> =
        entries.iter().map(|entry| entry.path.as_path()).collect();
    let duplicate_candidates: HashSet<PathBuf> = duplicates
        .duplicate_paths()
        .into_iter()
        .filter(|path| candidate_paths.contains(path.as_path()))
        .collect();

    let decisions: Vec<Decision> = entries
        .iter()
        .map(|entry| {
            decide(
                entry,
                config,
                duplicate_candidates.contains(&entry.path),
                duplicates.hashes.get(&entry.path).cloned(),
            )
        })
        .collect();

    let requests: Vec<MoveRequest> = decisions
        .iter()
        .filter(|decision| !decision.keep)
        .map(|decision| MoveRequest {
            source: decision.entry.path.clone(),
            destination: decision.destination.clone(),
            sha256: decision.sha256.clone(),
        })
        .collect();
    let plan = plan_moves(&requests, &config.allowed_roots(), false)?;

    Ok(OrganizePlan {
        plan: Plan {
            rules: Some(config.rules.clone()),
            review_root: Some(config.review_root.clone()),
            ..plan
        },
        decisions,
        skipped,
        duplicates,
        folders_skipped,
        recursive,
    })
}

pub fn collect(
    path: &Path,
    config: &OrganizeConfig,
    recursive: bool,
) -> Result<(Vec<FileEntry>, Vec<Skipped>, usize), OrganizeError> {
    let origin = absolute(path);
    if is_link_like(&origin) {
        return Ok((
            Vec::new(),
            vec![Skipped {
                path: origin,
                reason: "es un link, junction o reparse point".into(),
            }],
            0,
        ));
    }
    if origin.is_file() {
        if ignored(&origin, &config.rules) {
            return Ok((
                Vec::new(),
                vec![Skipped {
                    path: origin,
                    reason: "parece una descarga en curso".into(),
                }],
                0,
            ));
        }
        return Ok((vec![entry_for(&origin)], Vec::new(), 0));
    }
    if !origin.is_dir() {
        return Err(if origin.exists() {
            OrganizeError::NotADirectory(origin)
        } else {
            OrganizeError::NotFound(origin)
        });
    }

    if recursive {
        collect_recursive(&origin, config)
    } else {
        collect_top_level(&origin, config)
    }
}

fn collect_top_level(
    directory: &Path,
    config: &OrganizeConfig,
) -> Result<(Vec<FileEntry>, Vec<Skipped>, usize), OrganizeError> {
    let read_dir = fs::read_dir(directory).map_err(|source| OrganizeError::Io {
        path: directory.to_path_buf(),
        source,
    })?;
    let mut children: Vec<PathBuf> = read_dir.flatten().map(|item| item.path()).collect();
    children.sort_by_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
    });

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let mut folders_skipped = 0;
    for child in children {
        if managed(&child, config) {
            continue;
        }
        if is_link_like(&child) {
            skipped.push(Skipped {
                path: child,
                reason: "es un link, junction o reparse point".into(),
            });
            continue;
        }
        if child.is_dir() {
            folders_skipped += 1;
            continue;
        }
        if ignored(&child, &config.rules) {
            skipped.push(Skipped {
                path: child,
                reason: "parece una descarga en curso".into(),
            });
            continue;
        }
        entries.push(entry_for(&child));
    }
    Ok((entries, skipped, folders_skipped))
}

fn collect_recursive(
    directory: &Path,
    config: &OrganizeConfig,
) -> Result<(Vec<FileEntry>, Vec<Skipped>, usize), OrganizeError> {
    let scanned = scan(directory, DEFAULT_SKIP_DIRS).map_err(|error| match error {
        crate::core::inventory::ScanError::NotFound(path) => OrganizeError::NotFound(path),
        crate::core::inventory::ScanError::NotADirectory(path) => {
            OrganizeError::NotADirectory(path)
        }
    })?;

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    for entry in scanned {
        if managed(&entry.path, config) {
            continue;
        }
        if ignored(&entry.path, &config.rules) {
            skipped.push(Skipped {
                path: entry.path,
                reason: "parece una descarga en curso".into(),
            });
            continue;
        }
        entries.push(entry);
    }
    Ok((entries, skipped, 0))
}

fn managed(path: &Path, config: &OrganizeConfig) -> bool {
    is_within(
        path,
        &[config.destination_root.clone(), config.review_root.clone()],
    )
}

fn ignored(path: &Path, rules: &Rules) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    rules
        .ignored_suffixes
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

pub fn entry_for(path: &Path) -> FileEntry {
    match fs::metadata(path) {
        Ok(metadata) => FileEntry {
            path: path.to_path_buf(),
            size: metadata.len(),
            mtime: metadata.modified().unwrap_or(UNIX_EPOCH),
            error: None,
        },
        Err(error) => FileEntry {
            path: path.to_path_buf(),
            size: 0,
            mtime: UNIX_EPOCH,
            error: Some(error.to_string()),
        },
    }
}

fn year(entry: &FileEntry) -> i32 {
    let seconds = entry
        .mtime
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    chrono::DateTime::<Utc>::from_timestamp(seconds, 0)
        .map(|date| date.with_timezone(&chrono::Local).year())
        .unwrap_or(1970)
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Mapa copia -> keeper para mostrar "duplicado de ...".
pub fn keeper_map(duplicates: &DuplicateScan) -> HashMap<PathBuf, PathBuf> {
    let mut map = HashMap::new();
    for group in &duplicates.groups {
        for copy in &group.copies {
            map.insert(copy.clone(), group.keeper.clone());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn settings(dir: &Path) -> Settings {
        Settings {
            data_dir: dir.to_path_buf(),
            db_path: dir.join("fk.db"),
            downloads_root: dir.join("Descargas"),
            destination_root: None,
            review_root: None,
            rules_path: dir.join("rules.yaml"),
            recursive: false,
            stable_seconds: 3,
            duplicate_policy: Default::default(),
            suspicious_policy: Default::default(),
            unpack_archives: false,
            settings_path: dir.join("settings.json"),
        }
    }

    fn config(dir: &Path) -> OrganizeConfig {
        let downloads = dir.join("Descargas");
        fs::create_dir_all(&downloads).unwrap();
        OrganizeConfig::from_settings(&settings(dir), None)
    }

    fn set_mtime(path: &Path, seconds: u64) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_times(
            fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)),
        )
        .unwrap();
    }

    #[test]
    fn decide_clasifica_por_categoria_y_anio() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let pdf = config.watch_root.join("factura.pdf");
        fs::write(&pdf, "x").unwrap();
        // 2024-05-01 00:00 UTC
        set_mtime(&pdf, 1_714_521_600);

        let decision = decide(&entry_for(&pdf), &config, false, None);

        assert_eq!(
            decision.destination,
            config
                .destination_root
                .join("documentos")
                .join("2024")
                .join("factura.pdf")
        );
        assert_eq!(decision.category, "documentos");
        assert!(decision.flags.is_empty());
        assert!(!decision.duplicate);
    }

    #[test]
    fn decide_manda_doble_extension_a_sospechosos() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let trampa = config.watch_root.join("factura.pdf.exe");
        fs::write(&trampa, "x").unwrap();

        let decision = decide(&entry_for(&trampa), &config, false, None);

        assert_eq!(
            decision.destination,
            config
                .review_root
                .join("Sospechosos")
                .join("factura.pdf.exe")
        );
        assert!(decision.flags.contains(&Flag::DoubleExtension));
    }

    #[test]
    fn decide_no_manda_un_ejecutable_solo_a_sospechosos() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let installer = config.watch_root.join("setup.exe");
        fs::write(&installer, "x").unwrap();

        let decision = decide(&entry_for(&installer), &config, false, None);

        assert_eq!(
            decision.destination.parent().unwrap().parent().unwrap(),
            config.destination_root.join("ejecutables")
        );
        assert!(decision.flags.contains(&Flag::Executable));
    }

    #[test]
    fn decide_manda_un_documento_con_macros_a_sospechosos() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let macro_doc = config.watch_root.join("contrato.docm");
        fs::write(&macro_doc, "x").unwrap();

        let decision = decide(&entry_for(&macro_doc), &config, false, None);

        assert_eq!(
            decision.destination.parent().unwrap(),
            config.review_root.join("Sospechosos")
        );
        assert!(decision.flags.contains(&Flag::Macro));
    }

    #[test]
    fn decide_manda_un_error_de_lectura_a_revisar_errores() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let entry = FileEntry {
            path: config.watch_root.join("raro.bin"),
            size: 0,
            mtime: UNIX_EPOCH,
            error: Some("OSError: bloqueado".into()),
        };

        let decision = decide(&entry, &config, false, None);

        assert_eq!(
            decision.destination,
            config.review_root.join("Errores").join("raro.bin")
        );
        assert_eq!(decision.category, "error");
        assert!(decision.reason.contains("bloqueado"));
    }

    #[test]
    fn decide_manda_el_duplicado_a_revisar_duplicados() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let duplicate = config.watch_root.join("copia.txt");
        fs::write(&duplicate, "x").unwrap();

        let decision = decide(&entry_for(&duplicate), &config, true, Some("abc".into()));

        assert_eq!(
            decision.destination,
            config.review_root.join("Duplicados").join("copia.txt")
        );
        assert!(decision.duplicate);
        assert_eq!(decision.sha256.as_deref(), Some("abc"));
    }

    #[test]
    fn policy_keep_deja_el_duplicado_en_su_lugar() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config(dir.path());
        config.duplicate_policy = Policy::Keep;
        let duplicate = config.watch_root.join("copia.txt");
        fs::write(&duplicate, "x").unwrap();

        let decision = decide(&entry_for(&duplicate), &config, true, Some("abc".into()));

        assert!(decision.duplicate);
        assert!(decision.keep);
        assert_eq!(decision.destination, duplicate);
    }

    #[test]
    fn policy_keep_deja_el_sospechoso_en_su_lugar() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config(dir.path());
        config.suspicious_policy = Policy::Keep;
        let suspicious = config.watch_root.join("factura.pdf.exe");
        fs::write(&suspicious, "x").unwrap();

        let decision = decide(&entry_for(&suspicious), &config, false, None);

        assert!(decision.keep);
        assert_eq!(decision.destination, suspicious);
    }

    #[test]
    fn sospechoso_gana_sobre_duplicado() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let macro_doc = config.watch_root.join("contrato.docm");
        fs::write(&macro_doc, "x").unwrap();

        let decision = decide(&entry_for(&macro_doc), &config, true, Some("abc".into()));

        assert_eq!(
            decision.destination.parent().unwrap(),
            config.review_root.join("Sospechosos")
        );
        assert!(decision.duplicate);
    }

    #[test]
    fn collect_ignora_temporales() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        fs::write(config.watch_root.join("ok.txt"), "x").unwrap();
        fs::write(config.watch_root.join("pelicula.mp4.crdownload"), "x").unwrap();
        fs::write(config.watch_root.join("video.part"), "x").unwrap();

        let (entries, skipped, _) = collect(&config.watch_root, &config, false).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path.file_name().unwrap(), "ok.txt");
        assert_eq!(skipped.len(), 2);
    }

    #[test]
    fn collect_no_entra_en_subcarpetas_por_defecto() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        fs::write(config.watch_root.join("arriba.txt"), "x").unwrap();
        let sub = config.watch_root.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("adentro.txt"), "x").unwrap();

        let (entries, _, _) = collect(&config.watch_root, &config, false).unwrap();
        assert_eq!(entries.len(), 1);

        let (recursive, _, _) = collect(&config.watch_root, &config, true).unwrap();
        assert_eq!(recursive.len(), 2);
    }

    #[test]
    fn collect_no_toca_clasificado_ni_revisar() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        fs::write(config.watch_root.join("nuevo.txt"), "x").unwrap();
        let clasificado = config.destination_root.join("documentos").join("2024");
        fs::create_dir_all(&clasificado).unwrap();
        fs::write(clasificado.join("viejo.pdf"), "x").unwrap();
        let revisar = config.review_root.join("Sospechosos");
        fs::create_dir_all(&revisar).unwrap();
        fs::write(revisar.join("sospechoso.exe"), "x").unwrap();

        let (entries, _, _) = collect(&config.watch_root, &config, true).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path.file_name().unwrap(), "nuevo.txt");
    }

    #[test]
    fn plan_organize_no_toca_el_disco() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let pdf = config.watch_root.join("factura.pdf");
        fs::write(&pdf, "x").unwrap();

        let snapshot = plan_organize(&config.watch_root, &config, false, None, None).unwrap();

        assert!(snapshot.plan.ok());
        assert_eq!(snapshot.plan.items.len(), 1);
        assert_eq!(snapshot.decisions.len(), 1);
        assert!(snapshot.skipped.is_empty());
        assert!(!config.destination_root.exists());
    }

    #[test]
    fn plan_organize_rechaza_una_ruta_ya_clasificada() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let managed = config.destination_root.join("x.txt");
        fs::create_dir_all(managed.parent().unwrap()).unwrap();
        fs::write(&managed, "x").unwrap();

        let error = plan_organize(&managed, &config, false, None, None).unwrap_err();

        assert!(matches!(error, OrganizeError::Managed(_)));
    }

    #[test]
    fn plan_organize_marca_duplicados_contra_lo_clasificado() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let archived = config
            .destination_root
            .join("documentos")
            .join("2024")
            .join("factura.pdf");
        fs::create_dir_all(archived.parent().unwrap()).unwrap();
        fs::write(&archived, "pdf").unwrap();
        let candidate = config.watch_root.join("factura.pdf");
        fs::write(&candidate, "pdf").unwrap();

        let snapshot = plan_organize(&config.watch_root, &config, false, None, None).unwrap();

        let decision = &snapshot.decisions[0];
        assert!(decision.duplicate);
        assert_eq!(
            decision.destination,
            config.review_root.join("Duplicados").join("factura.pdf")
        );
    }
}
