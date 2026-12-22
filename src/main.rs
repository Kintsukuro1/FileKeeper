//! CLI de FileKeeper: scan, organize (dry-run por defecto) y undo.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use clap::{Parser, Subcommand};
use filekeeper::config::{Settings, settings_file_is_valid};
use filekeeper::core::archive;
use filekeeper::core::inventory::{DEFAULT_SKIP_DIRS, FileEntry, scan};
use filekeeper::core::journal;
use filekeeper::core::rules::{Rules, classify, load_rules};
use filekeeper::core::safe_ops::{apply_plan_with_progress, undo_operation};
use filekeeper::modules::cleanup::quarantine;
use filekeeper::modules::downloads::organize::{
    OrganizeConfig, OrganizePlan, keeper_map, plan_organize,
};
use filekeeper::modules::downloads::watcher::{self, WatcherStatus};

#[derive(Parser)]
#[command(
    name = "filekeeper",
    version,
    about = "Ordena descargas locales. Nada se mueve sin confirmación."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Escanea una carpeta y resume por categoría.
    Scan { path: PathBuf },
    /// Clasifica archivos de Descargas. Dry-run por defecto.
    Organize {
        /// Archivo o carpeta. Por defecto, la raíz de descargas.
        path: Option<PathBuf>,
        /// Raíz vigilada. Default: la de configuración.
        #[arg(long)]
        root: Option<PathBuf>,
        /// Incluir subcarpetas.
        #[arg(long, conflicts_with = "no_recursive")]
        recursive: bool,
        /// Excluir subcarpetas aunque la configuración diga lo contrario.
        #[arg(long)]
        no_recursive: bool,
        /// No comparar contra lo ya clasificado.
        #[arg(long)]
        skip_destination: bool,
        /// Mover de verdad y registrar.
        #[arg(long)]
        apply: bool,
    },
    /// Deshace una operación registrada en el journal.
    Undo {
        operation_id: i64,
        /// La misma raíz vigilada que se usó al aplicar.
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Copia consistente de la base SQLite.
    Backup {
        /// Archivo de salida. Default: data/backups/filekeeper-<fecha>.db
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Restaura la base desde un backup. Requiere --confirm.
    Restore {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        confirm: bool,
    },
    /// Extrae un ZIP, 7z o RAR validando zip-slip, enlaces y límites.
    Unpack {
        archive: PathBuf,
        /// Carpeta de salida. Default: nombre del archivo sin extensión.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Borra definitivamente archivos de cuarentena más viejos que N días.
    QuarantinePurge {
        #[arg(long, default_value_t = 30)]
        days: u64,
        /// Obligatorio para confirmar el borrado definitivo.
        #[arg(long)]
        confirm: bool,
    },
    /// Sirve la API local y la UI.
    Serve {
        #[arg(long, default_value_t = 8765)]
        port: u16,
    },
    /// Arranca la API y el watcher en un solo proceso (modo normal).
    Start {
        #[arg(long, default_value_t = 8765)]
        port: u16,
        /// Muestra el icono de bandeja de Windows.
        #[arg(long)]
        tray: bool,
        /// No abrir la ventana de la UI al iniciar.
        #[arg(long)]
        no_open: bool,
    },
    /// Observa Descargas y aplica el plan cuando el archivo se estabiliza.
    Watch {
        /// Una sola pasada (útil para probar).
        #[arg(long)]
        once: bool,
        /// Segundos que el tamaño debe quedarse quieto (default: settings).
        #[arg(long)]
        stable_seconds: Option<u64>,
        /// Segundos entre pasadas.
        #[arg(long, default_value_t = 2)]
        tick_seconds: u64,
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<u8, Box<dyn Error>> {
    match cli.command {
        Command::Scan { path } => scan_report(&path),
        Command::Organize {
            path,
            root,
            recursive,
            no_recursive,
            skip_destination,
            apply,
        } => organize(path, root, recursive, no_recursive, skip_destination, apply),
        Command::Undo { operation_id, root } => undo(operation_id, root),
        Command::Backup { output } => backup(output),
        Command::Restore { from, confirm } => restore(from, confirm),
        Command::Unpack { archive, output } => unpack(archive, output),
        Command::QuarantinePurge { days, confirm } => quarantine_purge(days, confirm),
        Command::Serve { port } => serve(port),
        Command::Start {
            port,
            tray,
            no_open,
        } => start(port, tray, no_open),
        Command::Watch {
            once,
            stable_seconds,
            tick_seconds,
            root,
        } => watch(once, stable_seconds, tick_seconds, root),
    }
}

fn scan_report(root: &Path) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    let rules = match load_rules(&settings.rules_path) {
        Ok(rules) => rules,
        Err(error) => {
            eprintln!("Aviso: {error}; se usan las reglas por defecto");
            Rules::default()
        }
    };
    let entries = scan(root, DEFAULT_SKIP_DIRS)?;

    let mut totals: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut total_files = 0_u64;
    let mut total_bytes = 0_u64;
    let mut errors = 0_u64;

    for entry in &entries {
        if entry.error.is_some() {
            errors += 1;
            continue;
        }
        let classification = classify(&entry.path, &rules);
        let slot = totals.entry(classification.category).or_insert((0, 0));
        slot.0 += 1;
        slot.1 += entry.size;
        total_files += 1;
        total_bytes += entry.size;
    }

    println!("{total_files} archivos, {}", format_bytes(total_bytes));
    let mut rows: Vec<(String, (u64, u64))> = totals.into_iter().collect();
    rows.sort_by_key(|(_, (_, bytes))| std::cmp::Reverse(*bytes));
    for (category, (files, bytes)) in rows {
        println!(
            "  {category:12} {files:8} archivos  {:>10}",
            format_bytes(bytes)
        );
    }
    if errors > 0 {
        println!("  {errors} archivos no se pudieron leer");
    }
    Ok(0)
}

fn organize(
    path: Option<PathBuf>,
    root: Option<PathBuf>,
    recursive: bool,
    no_recursive: bool,
    skip_destination: bool,
    apply: bool,
) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    let config = OrganizeConfig::from_settings(&settings, root.as_deref());
    if let Some(error) = &config.rules_error {
        eprintln!("Aviso: reglas inválidas, se usan los defaults: {error}");
    }
    let recursive = if no_recursive {
        false
    } else if recursive {
        true
    } else {
        config.recursive
    };
    let origin = path.unwrap_or_else(|| config.watch_root.clone());

    let empty: Vec<FileEntry> = Vec::new();
    let archive = if skip_destination {
        Some(empty.as_slice())
    } else {
        None
    };
    let snapshot = plan_organize(&origin, &config, recursive, archive, None)?;
    print_plan(&snapshot, &config, &origin);

    if !snapshot.plan.ok() {
        println!("El plan tiene problemas: no se aplica.");
        return Ok(1);
    }
    if snapshot.plan.items.is_empty() {
        println!("No hay archivos para organizar.");
        return Ok(0);
    }
    if !apply {
        println!("Dry-run: no se movió nada. Usá --apply para ejecutar.");
        return Ok(0);
    }

    let mut conn = journal::open_journal(&settings)?;
    let note = format!("organize {}", config.watch_root.display());
    let result = apply_plan_with_progress(
        &mut conn,
        &snapshot.plan,
        "organize",
        Some(&note),
        None,
        None,
        config.unpack_archives,
    )?;

    println!(
        "Operación {}: {} movidos, {} fallidos",
        result.operation_id, result.applied, result.failed
    );
    for (source, message) in &result.errors {
        println!("  {}: {message}", source.display());
    }
    if result.pending_delete > 0 {
        println!(
            "  {} con borrado pendiente: la copia está verificada y el origen sigue ahí",
            result.pending_delete
        );
    }
    println!("Deshacer: filekeeper undo {}", result.operation_id);
    Ok(if result.failed == 0 && result.pending_delete == 0 {
        0
    } else {
        1
    })
}

fn undo(operation_id: i64, root: Option<PathBuf>) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    let config = OrganizeConfig::from_settings(&settings, root.as_deref());
    let conn = journal::open_journal(&settings)?;

    match undo_operation(&conn, operation_id, &config.allowed_roots()) {
        Ok(result) => {
            println!(
                "Operación {}: {} deshechos, {} fallidos",
                result.operation_id, result.undone, result.failed
            );
            for (source, message) in &result.errors {
                println!("  {}: {message}", source.display());
            }
            Ok(if result.failed == 0 { 0 } else { 1 })
        }
        Err(error) => {
            println!("{error}");
            Ok(1)
        }
    }
}

fn backup(output: Option<PathBuf>) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    let conn = journal::open_journal(&settings)?;
    let destination = output.unwrap_or_else(|| {
        settings.data_dir.join("backups").join(format!(
            "filekeeper-{}.db",
            chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
        ))
    });
    journal::backup(&conn, &destination)?;
    println!("Backup en {}", destination.display());
    Ok(0)
}

fn quarantine_purge(days: u64, confirm: bool) -> Result<u8, Box<dyn Error>> {
    if !confirm {
        eprintln!("Negado: agregá --confirm para borrar definitivamente la cuarentena.");
        return Ok(1);
    }
    let settings = Settings::from_env();
    let report = quarantine::purge(&settings.data_dir.join("quarantine"), days)
        .map_err(std::io::Error::other)?;
    println!(
        "Cuarentena: {} archivos, {}, {} lotes eliminados",
        report.files,
        format_bytes(report.bytes),
        report.batches
    );
    Ok(0)
}

fn unpack(archive_path: PathBuf, output: Option<PathBuf>) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    if !settings.unpack_archives {
        eprintln!(
            "La extracción de archivos está desactivada. Activá unpack_archives o \
             FILEKEEPER_UNPACK_ARCHIVES=1."
        );
        return Ok(1);
    }
    let output = output.unwrap_or_else(|| archive_path.with_extension(""));
    let report = archive::extract_archive(&archive_path, &output)?;
    println!(
        "Extraído en {}: {} archivos, {}",
        report.output.display(),
        report.files,
        format_bytes(report.bytes)
    );
    Ok(0)
}

fn restore(from: PathBuf, confirm: bool) -> Result<u8, Box<dyn Error>> {
    if !confirm {
        eprintln!("Negado: agregá --confirm para restaurar un backup.");
        return Ok(1);
    }
    if !from.is_file() {
        return Err(format!("No existe el backup {}", from.display()).into());
    }
    let settings = Settings::from_env();
    if settings.db_path.exists() {
        let conn = journal::open_journal(&settings)?;
        let safety = settings.data_dir.join("backups").join(format!(
            "pre-restore-{}.db",
            chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
        ));
        journal::backup(&conn, &safety)?;
        drop(conn);
        println!("Backup de seguridad: {}", safety.display());
    }
    for suffix in ["", "-wal", "-shm"] {
        let path = PathBuf::from(format!("{}{suffix}", settings.db_path.display()));
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
    }
    std::fs::copy(&from, &settings.db_path)?;
    let conn = journal::open_journal(&settings)?;
    drop(conn);
    println!("Base restaurada desde {}", from.display());
    Ok(0)
}

fn serve(port: u16) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(filekeeper::api::serve(settings, port))?;
    Ok(0)
}

fn start(port: u16, tray: bool, no_open: bool) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    let open_ui = !no_open && std::env::var_os("FILEKEEPER_NO_OPEN").is_none();
    if !open_ui {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        runtime.block_on(filekeeper::api::serve_with_watcher_ui(
            settings, port, tray, false,
        ))?;
        return Ok(0);
    }

    // La API y el watcher siguen disponibles en segundo plano; la ventana
    // nativa corre en el hilo principal y el proceso termina al cerrarla.
    let server_settings = settings.clone();
    std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                eprintln!("No se pudo iniciar la API: {error}");
                return;
            }
        };
        if let Err(error) = runtime.block_on(filekeeper::api::serve_with_watcher_ui(
            server_settings,
            port,
            false,
            false,
        )) {
            eprintln!("API: {error}");
        }
    });
    if tray {
        let shutdown = Arc::new(AtomicBool::new(false));
        if let Err(error) = filekeeper::tray::spawn(port, settings.data_dir.clone(), shutdown) {
            eprintln!("Tray no disponible: {error}");
        }
    }
    filekeeper::gui::run(settings)?;
    Ok(0)
}

fn watch(
    once: bool,
    stable_seconds: Option<u64>,
    tick_seconds: u64,
    root: Option<PathBuf>,
) -> Result<u8, Box<dyn Error>> {
    let settings = Settings::from_env();
    let config = OrganizeConfig::from_settings(&settings, root.as_deref());
    if let Some(error) = &config.rules_error {
        eprintln!("Aviso: reglas inválidas, se usan los defaults: {error}");
    }
    let stable_seconds = stable_seconds.unwrap_or(config.stable_seconds);
    let config = Arc::new(RwLock::new(config));
    if !once {
        spawn_settings_reload(settings.clone(), config.clone(), root);
    }
    let status = Arc::new(Mutex::new(WatcherStatus::default()));
    watcher::run(
        &settings,
        config,
        once,
        stable_seconds,
        Duration::from_secs(tick_seconds.max(1)),
        status,
    )?;
    Ok(0)
}

/// `watch` corre en otro proceso que la API: relee `settings.json` cuando la UI
/// lo cambia. `start` no lo necesita porque comparte el RwLock.
fn spawn_settings_reload(
    settings: Settings,
    config: Arc<RwLock<OrganizeConfig>>,
    root: Option<PathBuf>,
) {
    std::thread::spawn(move || {
        let mut last = std::fs::read_to_string(&settings.settings_path).ok();
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let current = std::fs::read_to_string(&settings.settings_path).ok();
            if current.is_none() || current == last {
                continue;
            }
            if !settings_file_is_valid(&settings.settings_path) {
                continue;
            }
            last = current;
            let fresh = Settings::from_env();
            let next = OrganizeConfig::from_settings(&fresh, root.as_deref());
            *config
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
        }
    });
}

fn print_plan(snapshot: &OrganizePlan, config: &OrganizeConfig, origin: &Path) {
    let plan = &snapshot.plan;
    println!("Plan para {}", origin.display());
    println!(
        "  {} archivos, {}",
        plan.items.len(),
        format_bytes(plan.total_bytes())
    );
    if snapshot.folders_skipped > 0 {
        println!(
            "  {} carpetas no se procesan; usá --recursive o activá \"Incluir subcarpetas\".",
            snapshot.folders_skipped
        );
    }
    if snapshot.duplicates.hashed > 0 {
        println!(
            "  {} archivos hasheados, {} grupos de duplicados",
            snapshot.duplicates.hashed,
            snapshot.duplicates.groups.len()
        );
    }
    if plan.copied_bytes() > 0 {
        println!(
            "  {} se copiarán y verificarán (destino en otro volumen)",
            format_bytes(plan.copied_bytes())
        );
    }

    let keepers = keeper_map(&snapshot.duplicates);
    for item in &plan.items {
        let decision = snapshot
            .decisions
            .iter()
            .find(|decision| decision.entry.path == item.source);
        let mut notes: Vec<String> = Vec::new();
        if decision.is_some_and(|decision| decision.category == "error")
            && let Some(decision) = decision
        {
            notes.push(decision.reason.clone());
        }
        if let Some(keeper) = keepers.get(&item.source) {
            notes.push(format!(
                "duplicado de {}",
                relative(keeper, &config.watch_root)
            ));
        }
        if decision.is_some_and(|decision| decision.category != "error")
            && let Some(decision) = decision
            && !decision.flags.is_empty()
        {
            let names: Vec<&str> = decision.flags.iter().map(|flag| flag.as_str()).collect();
            notes.push(names.join(", "));
        }
        notes.extend(item.warnings.iter().cloned());
        let suffix = if notes.is_empty() {
            String::new()
        } else {
            format!("  [{}]", notes.join("; "))
        };
        let name = item
            .source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        println!(
            "  {name}  ->  {}{suffix}",
            relative(&item.destination, &config.watch_root)
        );
    }

    if !snapshot.duplicates.warnings.is_empty() {
        println!("  {} avisos del hash:", snapshot.duplicates.warnings.len());
        for (path, message) in snapshot.duplicates.warnings.iter().take(10) {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            println!("    {name}: {message}");
        }
    }

    if !snapshot.skipped.is_empty() {
        println!("  {} omitidos:", snapshot.skipped.len());
        for skipped in snapshot.skipped.iter().take(10) {
            let name = skipped
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            println!("    {name}: {}", skipped.reason);
        }
        if snapshot.skipped.len() > 10 {
            println!("    ... y {} más", snapshot.skipped.len() - 10);
        }
    }

    for problem in &plan.problems {
        println!(
            "  problema: {} [{}]: {}",
            problem.source.display(),
            problem.code,
            problem.message
        );
    }
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

fn format_bytes(value: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut size = value as f64;
    for unit in UNITS {
        if size < 1024.0 || unit == "TiB" {
            return format!("{size:.1} {unit}");
        }
        size /= 1024.0;
    }
    format!("{value} B")
}
