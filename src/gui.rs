//! Ventana nativa de FileKeeper (eframe/egui). No usa navegador.
//!
//! El dashboard muestra el espacio por aplicación y por categoría, duplicados,
//! archivos más grandes y Docker. El escaneo corre en un job en segundo plano.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};
use serde_json::Value;

use crate::config::Settings;
use crate::jobs::Jobs;
use crate::modules::cleanup::{self, AppUsage, CleanupOptions, CleanupReport};
use crate::tray;

const MAX_FILES: u64 = 200_000;

pub fn run(settings: Settings) -> Result<(), String> {
    let downloads_root = settings.downloads_root.to_string_lossy().into_owned();
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 820.0])
            .with_min_inner_size([900.0, 560.0])
            .with_title("FileKeeper"),
        ..Default::default()
    };
    eframe::run_native(
        "FileKeeper",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(FileKeeperApp::new(downloads_root)))
        }),
    )
    .map_err(|error| error.to_string())
}

struct FileKeeperApp {
    downloads_root: String,
    root: String,
    include_duplicates: bool,
    include_docker: bool,
    jobs: Jobs,
    job_id: Option<String>,
    receiver: Option<Receiver<Result<CleanupReport, String>>>,
    report: Option<CleanupReport>,
    error: Option<String>,
    status: String,
    auto_started: bool,
}

impl FileKeeperApp {
    fn new(downloads_root: String) -> Self {
        Self {
            root: downloads_root.clone(),
            downloads_root,
            include_duplicates: true,
            include_docker: false,
            jobs: Jobs::new(),
            job_id: None,
            receiver: None,
            report: None,
            error: None,
            status: String::new(),
            auto_started: false,
        }
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        let root = PathBuf::from(self.root.trim());
        if !root.is_dir() {
            self.error = Some(format!("No existe la carpeta {}", root.display()));
            return;
        }
        let options = CleanupOptions {
            root,
            include_duplicates: self.include_duplicates,
            include_docker: self.include_docker,
            max_files: MAX_FILES,
        };
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let jobs = self.jobs.clone();
        let job_id = jobs.start("dashboard-scan", None, move |job| {
            let result = cleanup::scan(&job, &options);
            let _ = tx.send(result);
            repaint.request_repaint();
            Ok(Value::Null)
        });
        self.job_id = Some(job_id);
        self.receiver = Some(rx);
        self.error = None;
        self.status = "Iniciando escaneo…".into();
        self.auto_started = true;
    }

    fn cancel_scan(&mut self) {
        if let Some(id) = self.job_id.take() {
            self.jobs.cancel(&id);
        }
        self.receiver = None;
        self.status = "Escaneo cancelado.".into();
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        if !self.auto_started && Path::new(&self.root).is_dir() {
            self.start_scan(ctx);
        }
        if self.receiver.is_some() {
            let poll = self.receiver.as_ref().map(|receiver| receiver.try_recv());
            match poll {
                Some(Ok(Ok(report))) => {
                    self.status = format!(
                        "Listo: {} archivos, {} en {}.",
                        report.files,
                        fmt_bytes(report.bytes),
                        report.root
                    );
                    self.report = Some(report);
                    self.receiver = None;
                    self.job_id = None;
                }
                Some(Ok(Err(error))) => {
                    self.error = Some(error);
                    self.status = "El escaneo falló.".into();
                    self.receiver = None;
                    self.job_id = None;
                }
                Some(Err(TryRecvError::Disconnected)) => {
                    self.error = Some("El escaneo terminó sin resultado.".into());
                    self.receiver = None;
                    self.job_id = None;
                }
                Some(Err(TryRecvError::Empty)) => {
                    if let Some(id) = &self.job_id
                        && let Some(job) = self.jobs.get(id)
                    {
                        self.status = format!("{} · {} archivos…", job.phase, job.done);
                    }
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                None => {}
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading(RichText::new("FileKeeper").size(28.0).strong());
            ui.label(RichText::new("Dashboard de espacio, apps y duplicados").weak());
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Carpeta:");
            ui.add(egui::TextEdit::singleline(&mut self.root).desired_width(380.0));
            let scanning = self.job_id.is_some();
            if ui
                .add_enabled(!scanning, egui::Button::new("Escanear"))
                .clicked()
            {
                self.start_scan(&ctx);
            }
            if scanning && ui.button("Cancelar").clicked() {
                self.cancel_scan();
            }
            if ui.button("Descargas").clicked() {
                self.root = self.downloads_root.clone();
                self.start_scan(&ctx);
            }
            if let Ok(profile) = std::env::var("USERPROFILE")
                && ui.button("Perfil (apps)").clicked()
            {
                self.root = profile;
                self.start_scan(&ctx);
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA")
                && ui.button("AppData Local").clicked()
            {
                self.root = local;
                self.start_scan(&ctx);
            }
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.include_duplicates, "Buscar duplicados");
            ui.checkbox(&mut self.include_docker, "Incluir Docker");
            if !self.status.is_empty() {
                ui.label(RichText::new(&self.status).weak());
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(Color32::from_rgb(240, 100, 100), error);
        }
        ui.separator();
    }

    fn report_ui(&self, ui: &mut egui::Ui, report: &CleanupReport) {
        metrics(ui, report);
        ui.add_space(10.0);
        ui.heading("Consumo por aplicación");
        ui.label(
            RichText::new(
                "Cachés de apps y carpetas de desarrollo detectadas en la carpeta escaneada.",
            )
            .weak(),
        );
        if report.apps.is_empty() {
            ui.label("No se detectaron cachés de aplicaciones.");
        } else {
            usage_bars(ui, &report.apps, 14);
        }
        ui.add_space(12.0);
        ui.heading("Categorías de limpieza");
        if report.categories.is_empty() {
            ui.label("Sin categorías de limpieza en esta carpeta.");
        } else {
            for (index, category) in report.categories.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [210.0, 20.0],
                        egui::Label::new(RichText::new(category.name.replace('_', " ")).strong()),
                    )
                    .on_hover_text(&category.explanation);
                    let fraction = if report.bytes == 0 {
                        0.0
                    } else {
                        category.bytes as f32 / report.bytes as f32
                    };
                    ui.add(
                        egui::ProgressBar::new(fraction.clamp(0.0, 1.0))
                            .desired_width((ui.available_width() - 260.0).max(120.0))
                            .fill(palette(index))
                            .text(format!(
                                "{} · {} arch. · {}",
                                fmt_bytes(category.bytes),
                                category.files,
                                category.risk
                            )),
                    );
                });
            }
        }
        ui.add_space(12.0);
        docker_section(ui, report);
        ui.add_space(12.0);
        duplicates_section(ui, report);
        ui.add_space(12.0);
        top_files_section(ui, report);
        if !report.warnings.is_empty() {
            ui.add_space(12.0);
            ui.heading("Advertencias");
            for warning in &report.warnings {
                ui.label(format!("• {warning}"));
            }
        }
    }
}

impl eframe::App for FileKeeperApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if tray::take_focus_request() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if tray::take_quit_request() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.poll_scan(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            self.header(ui);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(report) = &self.report {
                        self.report_ui(ui, report);
                    } else if self.job_id.is_some() {
                        ui.label("Recorriendo la carpeta…");
                    } else {
                        ui.label(
                            "Elegí una carpeta y pulsá Escanear. «Perfil (apps)» muestra \
                             cachés de navegadores y herramientas de desarrollo.",
                        );
                    }
                });
        });
    }
}

fn metrics(ui: &mut egui::Ui, report: &CleanupReport) {
    let root_label = Path::new(&report.root)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("carpeta escaneada");
    let duplicates = if report.duplicates.len() == 1 {
        "1 grupo".to_string()
    } else {
        format!("{} grupos", report.duplicates.len())
    };
    ui.columns(4, |columns| {
        metric(
            &mut columns[0],
            "Archivos escaneados",
            &report.files.to_string(),
            root_label,
        );
        metric(
            &mut columns[1],
            "Espacio total",
            &fmt_bytes(report.bytes),
            &format!("{} categorías", report.categories.len()),
        );
        metric(
            &mut columns[2],
            "Duplicados",
            &duplicates,
            &format!("{} recuperables", fmt_bytes(report.duplicate_bytes)),
        );
        metric(
            &mut columns[3],
            "Apps detectadas",
            &report.apps.len().to_string(),
            "cachés y desarrollo",
        );
    });
}

fn metric(ui: &mut egui::Ui, title: &str, value: &str, detail: &str) {
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).weak().size(13.0));
        ui.label(RichText::new(value).strong().size(24.0));
        ui.label(RichText::new(detail).weak().size(12.0));
    });
}

fn usage_bars(ui: &mut egui::Ui, apps: &[AppUsage], limit: usize) {
    let max = apps.iter().map(|app| app.bytes).max().unwrap_or(0).max(1);
    for (index, app) in apps.iter().take(limit).enumerate() {
        ui.horizontal(|ui| {
            ui.add_sized(
                [190.0, 20.0],
                egui::Label::new(RichText::new(&app.name).strong()),
            );
            ui.add(
                egui::ProgressBar::new((app.bytes as f32 / max as f32).clamp(0.0, 1.0))
                    .desired_width((ui.available_width() - 170.0).max(120.0))
                    .fill(palette(index))
                    .text(format!(
                        "{} · {} archivo(s)",
                        fmt_bytes(app.bytes),
                        app.files
                    )),
            );
        });
    }
}

fn docker_section(ui: &mut egui::Ui, report: &CleanupReport) {
    let docker = &report.docker;
    if !docker.requested {
        return;
    }
    ui.heading("Docker (solo lectura)");
    if !docker.available {
        ui.colored_label(
            Color32::from_rgb(240, 180, 80),
            docker.error.as_deref().unwrap_or("Docker no disponible"),
        );
        return;
    }
    egui::Grid::new("docker_grid")
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            ui.strong("Tipo");
            ui.strong("Elementos");
            ui.strong("Tamaño");
            ui.strong("Recuperable");
            ui.end_row();
            for item in &docker.items {
                ui.label(&item.kind);
                ui.label(&item.total);
                ui.label(&item.size);
                ui.label(&item.reclaimable);
                ui.end_row();
            }
        });
    if let Some(warning) = &docker.warning {
        ui.colored_label(Color32::from_rgb(240, 180, 80), warning);
    }
}

fn duplicates_section(ui: &mut egui::Ui, report: &CleanupReport) {
    let groups = if report.duplicates.len() == 1 {
        "1 grupo".to_string()
    } else {
        format!("{} grupos", report.duplicates.len())
    };
    ui.heading(format!(
        "Duplicados · {groups} · {} recuperables",
        fmt_bytes(report.duplicate_bytes)
    ));
    if report.duplicates.is_empty() {
        ui.label("No se encontraron duplicados exactos.");
        return;
    }
    for (index, group) in report.duplicates.iter().enumerate() {
        let title = format!(
            "{} · {} · {} copia(s)",
            file_name(&group.keeper),
            fmt_bytes(group.size),
            group.copies.len()
        );
        egui::CollapsingHeader::new(title)
            .default_open(index < 3)
            .show(ui, |ui| {
                row_with_open(ui, "Original", &group.keeper);
                for copy in &group.copies {
                    row_with_open(ui, "Copia", copy);
                }
            });
    }
}

fn top_files_section(ui: &mut egui::Ui, report: &CleanupReport) {
    ui.heading("Archivos más grandes");
    if report.top_files.is_empty() {
        ui.label("No hay archivos para mostrar.");
        return;
    }
    for file in report.top_files.iter().take(12) {
        ui.horizontal(|ui| {
            ui.add_sized(
                [92.0, 20.0],
                egui::Label::new(RichText::new(fmt_bytes(file.size)).strong()),
            );
            if file.duplicate {
                ui.label(RichText::new("dup").color(Color32::from_rgb(240, 180, 80)));
            }
            ui.add(egui::Label::new(RichText::new(&file.path).monospace()).truncate());
            if ui.button("Abrir carpeta").clicked() {
                open_folder(&file.path);
            }
        });
    }
}

fn row_with_open(ui: &mut egui::Ui, label: &str, path: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).weak());
        ui.add(egui::Label::new(RichText::new(path).monospace()).truncate());
        if ui.button("Abrir carpeta").clicked() {
            open_folder(path);
        }
    });
}

fn open_folder(path: &str) {
    let target = Path::new(path);
    let folder = if target.is_dir() {
        target
    } else {
        target.parent().unwrap_or(target)
    };
    let _ = std::process::Command::new("explorer.exe")
        .arg(folder)
        .spawn();
}

fn file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

fn fmt_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit]).replace('.', ",")
    }
}

fn palette(index: usize) -> Color32 {
    const COLORS: [Color32; 8] = [
        Color32::from_rgb(86, 180, 233),
        Color32::from_rgb(228, 160, 70),
        Color32::from_rgb(120, 200, 120),
        Color32::from_rgb(200, 120, 220),
        Color32::from_rgb(240, 110, 110),
        Color32::from_rgb(100, 160, 240),
        Color32::from_rgb(220, 200, 90),
        Color32::from_rgb(160, 160, 170),
    ];
    COLORS[index % COLORS.len()]
}
