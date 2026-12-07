//! CLI de FileKeeper. En esta etapa solo `scan`, de solo lectura.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use filekeeper::core::inventory::{DEFAULT_SKIP_DIRS, scan};
use filekeeper::core::rules::{DEFAULT_RULES_PATH, classify, load_rules};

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
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    match cli.command {
        Command::Scan { path } => scan_report(&path),
    }
}

fn scan_report(root: &Path) -> Result<(), Box<dyn Error>> {
    let rules = load_rules(Path::new(DEFAULT_RULES_PATH))?;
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
    Ok(())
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
