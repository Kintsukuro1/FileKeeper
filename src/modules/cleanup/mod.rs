//! Limpieza (idea 29): escaneo explicativo, sin borrar nada.
//!
//! Este módulo solo lee. El dry-run calcula espacio recuperable, duplicados y
//! riesgos; mover a cuarentena será otro módulo/operación.

pub mod docker;
pub mod quarantine;
pub mod temp;

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use chrono::Utc;
use serde::Serialize;

use crate::core::duplicates::{DuplicateLimits, find_duplicates_controlled};
use crate::core::inventory::{FileEntry, is_link_like};
use crate::core::safe_ops::is_within;
use crate::jobs::JobContext;

const TOP_FILES: usize = 50;
const DEFAULT_MAX_FILES: u64 = 200_000;
const DUPLICATE_TIME_BUDGET: Duration = Duration::from_secs(15);
/// El plazo de duplicados solo se aplica a búsquedas con muchísimos candidatos.
const DUPLICATE_TIME_BUDGET_MIN_CANDIDATES: usize = 25_000;
const DEV_CACHE_NAMES: &[&str] = &[
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    "target",
    ".gradle",
    ".next",
    ".nuxt",
];
const SYSTEM_DIRS: &[&str] = &[
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "$Recycle.Bin",
    "System Volume Information",
    "Recovery",
];

#[derive(Debug, Clone, Serialize)]
pub struct CleanupReport {
    pub root: String,
    pub files: u64,
    pub bytes: u64,
    pub apps: Vec<AppUsage>,
    pub categories: Vec<CategoryReport>,
    pub top_files: Vec<TopFile>,
    pub duplicates: Vec<DuplicateReport>,
    pub duplicate_bytes: u64,
    pub docker: docker::DockerReport,
    pub warnings: Vec<String>,
    pub started_at: String,
    pub finished_at: String,
    #[serde(default)]
    pub duplicates_incomplete: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppUsage {
    pub name: String,
    pub files: u64,
    pub bytes: u64,
    pub locations: Vec<AppLocation>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AppLocation {
    pub path: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryReport {
    pub name: String,
    pub files: u64,
    pub bytes: u64,
    pub risk: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopFile {
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub duplicate: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateReport {
    pub keeper: String,
    pub copies: Vec<String>,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct CleanupOptions {
    pub root: PathBuf,
    pub include_duplicates: bool,
    pub include_docker: bool,
    pub max_files: u64,
}

impl CleanupOptions {
    pub fn new(root: PathBuf, include_duplicates: bool) -> Self {
        Self {
            root,
            include_duplicates,
            include_docker: false,
            max_files: DEFAULT_MAX_FILES,
        }
    }
}

#[derive(Default)]
struct Accumulator {
    files: u64,
    bytes: u64,
    apps: HashMap<&'static str, AppAccumulator>,
    categories: HashMap<&'static str, CategoryAccumulator>,
    top: Vec<TopFile>,
    entries: Vec<FileEntry>,
    warnings: Vec<String>,
    skipped_links: u64,
    skipped_system: u64,
    limit_warned: bool,
}

#[derive(Default)]
struct CategoryAccumulator {
    files: u64,
    bytes: u64,
}

#[derive(Default)]
struct AppAccumulator {
    files: u64,
    bytes: u64,
    locations: Vec<AppLocation>,
}

pub fn scan(context: &JobContext, options: &CleanupOptions) -> Result<CleanupReport, String> {
    if !options.root.exists() {
        return Err(format!("No existe la raíz {}", options.root.display()));
    }
    if !options.root.is_dir() {
        return Err(format!(
            "La raíz {} no es una carpeta",
            options.root.display()
        ));
    }

    let started_at = Utc::now().to_rfc3339();
    let temp_roots = temp_roots();
    let system_roots = system_roots();
    let mut accumulator = Accumulator::default();
    context.set_phase("recorriendo");
    walk(
        context,
        &options.root,
        options.max_files,
        &temp_roots,
        &system_roots,
        &mut accumulator,
    )?;

    let mut categories: Vec<CategoryReport> = accumulator
        .categories
        .into_iter()
        .map(|(name, value)| {
            let (risk, explanation) = match name {
                "temporales" => (
                    "seguro",
                    "Archivos temporales; las aplicaciones los regeneran.",
                ),
                "caches" => (
                    "cuidado",
                    "Cachés de desarrollo; se regeneran, pero cuestan tiempo y datos.",
                ),
                "caches_navegador" => (
                    "cuidado",
                    "Caché de navegador; no borra contraseñas, pero puede cerrar sesiones y recargar sitios.",
                ),
                _ => ("cuidado", "Revisar antes de borrar."),
            };
            CategoryReport {
                name: name.to_string(),
                files: value.files,
                bytes: value.bytes,
                risk: risk.to_string(),
                explanation: explanation.to_string(),
            }
        })
        .collect();
    categories.sort_by_key(|category| std::cmp::Reverse(category.bytes));
    let mut apps: Vec<AppUsage> = accumulator
        .apps
        .into_iter()
        .map(|(name, value)| AppUsage {
            name: name.to_string(),
            files: value.files,
            bytes: value.bytes,
            locations: value.locations,
        })
        .collect();
    apps.sort_by_key(|app| std::cmp::Reverse(app.bytes));

    let mut top_files = accumulator.top;
    top_files.sort_by_key(|file| std::cmp::Reverse(file.size));
    top_files.truncate(TOP_FILES);

    let mut duplicates = Vec::new();
    let mut duplicate_bytes = 0_u64;
    let mut duplicates_incomplete = false;
    if options.include_duplicates && !accumulator.entries.is_empty() {
        context.set_phase("buscando duplicados");
        context.set_progress(0, None);
        let cancel = context.cancel_flag();
        let limits = DuplicateLimits {
            deadline: Some(Instant::now() + DUPLICATE_TIME_BUDGET),
            min_candidates_for_deadline: DUPLICATE_TIME_BUDGET_MIN_CANDIDATES,
        };
        let mut last_progress = Instant::now();
        let mut last_total: Option<usize> = None;
        let scan = find_duplicates_controlled(
            &accumulator.entries,
            &[],
            limits,
            Some(&cancel),
            |done, total| {
                if last_total != Some(total)
                    || done == 0
                    || done == total
                    || last_progress.elapsed() >= Duration::from_millis(100)
                {
                    context.set_progress(done as u64, Some(total as u64));
                    last_progress = Instant::now();
                    last_total = Some(total);
                }
            },
        );
        context.check_cancelled()?;
        if scan.incomplete {
            duplicates_incomplete = true;
            accumulator.warnings.push(format!(
                "Búsqueda de duplicados incompleta: había muchísimos candidatos y se alcanzó el límite de {} s; el resto del informe está completo",
                DUPLICATE_TIME_BUDGET.as_secs()
            ));
        }
        for warning in scan.warnings {
            accumulator
                .warnings
                .push(format!("{}: {}", warning.0.display(), warning.1));
        }
        let duplicate_paths: std::collections::HashSet<PathBuf> = scan
            .groups
            .iter()
            .flat_map(|group| group.files.iter().cloned())
            .collect();
        for file in &mut top_files {
            file.duplicate = duplicate_paths.contains(Path::new(&file.path));
        }
        for group in scan.groups {
            duplicate_bytes += group.size.saturating_mul(group.copies.len() as u64);
            duplicates.push(DuplicateReport {
                keeper: group.keeper.to_string_lossy().into_owned(),
                copies: group
                    .copies
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect(),
                size: group.size,
            });
        }
    }

    let mut warnings = accumulator.warnings;
    if accumulator.skipped_links > 0 {
        let text = if accumulator.skipped_links == 1 {
            "1 link, junction o placeholder de OneDrive omitido".to_string()
        } else {
            format!(
                "{} links, junctions o placeholders de OneDrive omitidos",
                accumulator.skipped_links
            )
        };
        warnings.push(text);
    }
    if accumulator.skipped_system > 0 {
        warnings.push(format!(
            "{} carpetas de sistema omitidas",
            accumulator.skipped_system
        ));
    }

    let docker = if options.include_docker {
        docker::inspect()
    } else {
        docker::DockerReport::default()
    };

    Ok(CleanupReport {
        root: options.root.to_string_lossy().into_owned(),
        files: accumulator.files,
        bytes: accumulator.bytes,
        apps,
        categories,
        top_files,
        duplicates,
        duplicate_bytes,
        docker,
        warnings,
        started_at,
        finished_at: Utc::now().to_rfc3339(),
        duplicates_incomplete,
    })
}

fn walk(
    context: &JobContext,
    directory: &Path,
    max_files: u64,
    temp_roots: &[PathBuf],
    system_roots: &[PathBuf],
    accumulator: &mut Accumulator,
) -> Result<(), String> {
    context.check_cancelled()?;
    if accumulator.files >= max_files {
        warn_limit(accumulator, max_files);
        return Ok(());
    }
    let read_dir = match fs::read_dir(directory) {
        Ok(read_dir) => read_dir,
        Err(error) => {
            accumulator.warnings.push(format!(
                "{}: no se pudo leer ({error})",
                directory.display()
            ));
            return Ok(());
        }
    };

    for item in read_dir {
        context.check_cancelled()?;
        if accumulator.files >= max_files {
            warn_limit(accumulator, max_files);
            return Ok(());
        }
        let item = match item {
            Ok(item) => item,
            Err(error) => {
                accumulator.warnings.push(format!(
                    "entrada ilegible en {}: {error}",
                    directory.display()
                ));
                continue;
            }
        };
        let path = item.path();
        if is_link_like(&path) {
            accumulator.skipped_links += 1;
            continue;
        }
        let file_type = match item.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                accumulator
                    .warnings
                    .push(format!("{}: {error}", path.display()));
                continue;
            }
        };
        if file_type.is_dir() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if SYSTEM_DIRS
                .iter()
                .any(|system| name.eq_ignore_ascii_case(system))
                || is_within(&path, system_roots)
            {
                accumulator.skipped_system += 1;
                continue;
            }
            if DEV_CACHE_NAMES
                .iter()
                .any(|cache| name.eq_ignore_ascii_case(cache))
            {
                let (files, bytes) = directory_size(context, &path, max_files, accumulator)?;
                add_category(accumulator, "caches", files, bytes);
                add_app_location(accumulator, dev_cache_app(name), &path, files, bytes);
                accumulator.files = accumulator.files.saturating_add(files);
                accumulator.bytes = accumulator.bytes.saturating_add(bytes);
                context.set_progress(accumulator.files, None);
                if accumulator.files >= max_files {
                    warn_limit(accumulator, max_files);
                    return Ok(());
                }
                continue;
            }
            if is_browser_cache(&path) {
                let (files, bytes) = directory_size(context, &path, max_files, accumulator)?;
                add_category(accumulator, "caches_navegador", files, bytes);
                add_app_location(accumulator, browser_cache_app(&path), &path, files, bytes);
                accumulator.files = accumulator.files.saturating_add(files);
                accumulator.bytes = accumulator.bytes.saturating_add(bytes);
                context.set_progress(accumulator.files, None);
                if accumulator.files >= max_files {
                    warn_limit(accumulator, max_files);
                    return Ok(());
                }
                continue;
            }
            walk(
                context,
                &path,
                max_files,
                temp_roots,
                system_roots,
                accumulator,
            )?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let metadata = match item.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                accumulator
                    .warnings
                    .push(format!("{}: {error}", path.display()));
                continue;
            }
        };
        accumulator.files += 1;
        accumulator.bytes = accumulator.bytes.saturating_add(metadata.len());
        if accumulator.files.is_multiple_of(100) {
            context.set_progress(accumulator.files, None);
        }
        accumulator.top.push(TopFile {
            path: path.to_string_lossy().into_owned(),
            size: metadata.len(),
            duplicate: false,
        });
        accumulator.entries.push(FileEntry {
            path: path.clone(),
            size: metadata.len(),
            mtime: metadata.modified().unwrap_or(UNIX_EPOCH),
            error: None,
        });
        if is_within(&path, temp_roots) {
            add_category(accumulator, "temporales", 1, metadata.len());
            add_app(accumulator, "Temporales", 1, metadata.len());
        } else {
            add_app(accumulator, "Otros archivos", 1, metadata.len());
        }
    }
    Ok(())
}

fn warn_limit(accumulator: &mut Accumulator, max_files: u64) {
    if !accumulator.limit_warned {
        accumulator.limit_warned = true;
        accumulator.warnings.push(format!(
            "límite de {max_files} archivos alcanzado; el reporte es parcial"
        ));
    }
}

fn directory_size(
    context: &JobContext,
    directory: &Path,
    max_files: u64,
    accumulator: &mut Accumulator,
) -> Result<(u64, u64), String> {
    let mut files = 0_u64;
    let mut bytes = 0_u64;
    let read_dir = match fs::read_dir(directory) {
        Ok(read_dir) => read_dir,
        Err(error) => {
            accumulator.warnings.push(format!(
                "{}: no se pudo leer ({error})",
                directory.display()
            ));
            return Ok((0, 0));
        }
    };
    for item in read_dir {
        context.check_cancelled()?;
        let Ok(item) = item else {
            continue;
        };
        let path = item.path();
        if is_link_like(&path) {
            accumulator.skipped_links += 1;
            continue;
        }
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let (nested_files, nested_bytes) =
                directory_size(context, &path, max_files, accumulator)?;
            files = files.saturating_add(nested_files);
            bytes = bytes.saturating_add(nested_bytes);
        } else if file_type.is_file()
            && let Ok(metadata) = item.metadata()
        {
            files += 1;
            bytes = bytes.saturating_add(metadata.len());
        }
        if files >= max_files {
            break;
        }
    }
    Ok((files, bytes))
}

fn add_category(accumulator: &mut Accumulator, name: &'static str, files: u64, bytes: u64) {
    let entry = accumulator.categories.entry(name).or_default();
    entry.files = entry.files.saturating_add(files);
    entry.bytes = entry.bytes.saturating_add(bytes);
}

fn add_app(accumulator: &mut Accumulator, name: &'static str, files: u64, bytes: u64) {
    let entry = accumulator.apps.entry(name).or_default();
    entry.files = entry.files.saturating_add(files);
    entry.bytes = entry.bytes.saturating_add(bytes);
}

fn add_app_location(
    accumulator: &mut Accumulator,
    name: &'static str,
    path: &Path,
    files: u64,
    bytes: u64,
) {
    let entry = accumulator.apps.entry(name).or_default();
    entry.files = entry.files.saturating_add(files);
    entry.bytes = entry.bytes.saturating_add(bytes);
    entry.locations.push(AppLocation {
        path: crate::core::safe_ops::strip_verbatim(path)
            .to_string_lossy()
            .into_owned(),
        files,
        bytes,
    });
}

fn dev_cache_app(name: &str) -> &'static str {
    if name.eq_ignore_ascii_case("node_modules") {
        "Node.js / npm"
    } else if name.eq_ignore_ascii_case("target") {
        "Rust / Cargo"
    } else if name.eq_ignore_ascii_case(".gradle") {
        "Gradle"
    } else if name.eq_ignore_ascii_case(".next") || name.eq_ignore_ascii_case(".nuxt") {
        "Next.js / Nuxt"
    } else {
        "Python"
    }
}

fn browser_cache_app(path: &Path) -> &'static str {
    let text = path.to_string_lossy().to_lowercase();
    if text.contains("\\google\\chrome\\") {
        "Google Chrome"
    } else if text.contains("\\microsoft\\edge\\") {
        "Microsoft Edge"
    } else {
        "Mozilla Firefox"
    }
}

fn is_browser_cache(path: &Path) -> bool {
    let text = path.to_string_lossy().to_lowercase();
    (text.contains("\\google\\chrome\\user data\\") && text.contains("\\cache"))
        || (text.contains("\\microsoft\\edge\\user data\\") && text.contains("\\cache"))
        || (text.contains("\\mozilla\\firefox\\profiles\\") && text.contains("\\cache"))
}

fn temp_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(value) = env::var("TEMP") {
        roots.push(PathBuf::from(value));
    }
    if let Ok(value) = env::var("TMP") {
        roots.push(PathBuf::from(value));
    }
    let local = env::temp_dir();
    if !roots.iter().any(|root| root == &local) {
        roots.push(local);
    }
    roots
}

fn system_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for name in [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ] {
        if let Ok(value) = env::var(name) {
            roots.push(PathBuf::from(value));
        }
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> JobContext {
        JobContext::new_for_tests()
    }

    #[test]
    fn dry_run_clasifica_temporales_caches_y_grandes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("perfil");
        let downloads = root.join("Descargas");
        let cache = root.join("proyecto").join("node_modules");
        fs::create_dir_all(&downloads).unwrap();
        fs::create_dir_all(&cache).unwrap();
        fs::write(downloads.join("foto.jpg"), vec![1_u8; 32]).unwrap();
        fs::write(cache.join("dependencia.js"), vec![1_u8; 64]).unwrap();
        fs::write(root.join("grande.bin"), vec![1_u8; 128]).unwrap();

        let report = scan(
            &context(),
            &CleanupOptions {
                root,
                include_duplicates: false,
                include_docker: false,
                max_files: 100,
            },
        )
        .unwrap();

        assert_eq!(report.files, 3);
        assert!(
            report
                .categories
                .iter()
                .any(|category| category.name == "caches")
        );
        assert_eq!(report.top_files[0].size, 128);
        assert!(report.duplicate_bytes == 0);
    }

    #[test]
    fn dry_run_no_modifica_archivos() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("a.txt");
        fs::write(&file, "contenido").unwrap();
        let before = fs::read(&file).unwrap();

        scan(&context(), &CleanupOptions::new(root, false)).unwrap();

        assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn dry_run_encuentra_duplicados_por_hash() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("original.txt"), "mismo").unwrap();
        fs::write(root.join("copia.txt"), "mismo").unwrap();

        let report = scan(
            &context(),
            &CleanupOptions {
                root,
                include_duplicates: true,
                include_docker: false,
                max_files: 100,
            },
        )
        .unwrap();

        assert_eq!(report.duplicates.len(), 1);
        assert_eq!(report.duplicate_bytes, 5);
        assert_eq!(report.duplicates[0].copies.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn omite_y_cuenta_junctions_y_placeholders() {
        use std::process::{Command, Stdio};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let target = dir.path().join("target");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("real.txt"), "x").unwrap();
        let link = root.join("OneDrive-placeholder");
        let created = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if !created {
            return;
        }

        let report = scan(
            &context(),
            &CleanupOptions {
                root,
                include_duplicates: false,
                include_docker: false,
                max_files: 100,
            },
        )
        .unwrap();

        assert_eq!(report.files, 0);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("placeholder de OneDrive"))
        );
    }

    #[test]
    fn agrupa_consumo_por_aplicacion() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("perfil");
        let chrome = root
            .join("AppData")
            .join("Local")
            .join("Google")
            .join("Chrome")
            .join("User Data")
            .join("Default")
            .join("Cache");
        let node_modules = root.join("proyecto").join("node_modules");
        fs::create_dir_all(&chrome).unwrap();
        fs::create_dir_all(&node_modules).unwrap();
        fs::write(chrome.join("blob.bin"), vec![1_u8; 32]).unwrap();
        fs::write(node_modules.join("dep.js"), vec![2_u8; 64]).unwrap();
        fs::write(root.join("suelto.bin"), vec![3_u8; 128]).unwrap();

        let report = scan(
            &context(),
            &CleanupOptions {
                root,
                include_duplicates: false,
                include_docker: false,
                max_files: 100,
            },
        )
        .unwrap();

        let app = |name: &str| {
            report
                .apps
                .iter()
                .find(|app| app.name == name)
                .unwrap_or_else(|| panic!("falta app {name}"))
        };
        assert_eq!(app("Google Chrome").bytes, 32);
        assert_eq!(app("Node.js / npm").bytes, 64);
        assert_eq!(app("Temporales").bytes, 128);
        let chrome = app("Google Chrome");
        assert_eq!(chrome.locations.len(), 1);
        assert_eq!(chrome.locations[0].bytes, 32);
        assert!(chrome.locations[0].path.ends_with("Cache"));
        let node = app("Node.js / npm");
        assert_eq!(node.locations.len(), 1);
        assert!(node.locations[0].path.ends_with("node_modules"));
        assert!(app("Temporales").locations.is_empty());
        assert!(
            report
                .apps
                .windows(2)
                .all(|pair| pair[0].bytes >= pair[1].bytes)
        );
    }

    #[test]
    fn reconoce_cache_de_navegador() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let cache = root
            .join("AppData")
            .join("Local")
            .join("Google")
            .join("Chrome")
            .join("User Data")
            .join("Default")
            .join("Cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("data.bin"), vec![1_u8; 32]).unwrap();

        let report = scan(&context(), &CleanupOptions::new(root, false)).unwrap();

        assert!(
            report
                .categories
                .iter()
                .any(|category| category.name == "caches_navegador")
        );
    }
}
