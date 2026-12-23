//! Ventana nativa de FileKeeper (eframe/egui). No usa navegador.
//!
//! La ventana se organiza en una barra lateral de navegación y vistas separadas:
//! resumen, aplicaciones detectadas, duplicados, archivos, Docker y escaneo.
//! El escaneo corre en un job en segundo plano.

mod apps;
mod duplicates;
mod temp;
mod theme;
mod views;
mod widgets;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Layout, Margin, RichText, Stroke, Ui, Vec2};
use serde_json::Value;

use crate::config::Settings;
use crate::jobs::Jobs;
use crate::modules::cleanup::{self, CleanupOptions, CleanupReport};
use crate::tray;

const MAX_FILES: u64 = 200_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Overview,
    Apps,
    Temp,
    Duplicates,
    Files,
    Docker,
    Scan,
}

impl View {
    const ALL: [View; 7] = [
        View::Overview,
        View::Apps,
        View::Temp,
        View::Duplicates,
        View::Files,
        View::Docker,
        View::Scan,
    ];

    fn label(self) -> &'static str {
        match self {
            View::Overview => "Resumen",
            View::Apps => "Aplicaciones",
            View::Temp => "Temporales",
            View::Duplicates => "Duplicados",
            View::Files => "Archivos",
            View::Docker => "Docker",
            View::Scan => "Escaneo",
        }
    }

    fn title(self) -> &'static str {
        match self {
            View::Overview => "Resumen",
            View::Apps => "Aplicaciones",
            View::Temp => "Archivos temporales",
            View::Duplicates => "Duplicados",
            View::Files => "Archivos más grandes",
            View::Docker => "Docker",
            View::Scan => "Escaneo",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            View::Overview => "Panorama del espacio en disco de la carpeta escaneada.",
            View::Apps => "Apps y cachés detectadas en la carpeta escaneada.",
            View::Temp => "%TEMP% y Temp de Windows: analizá y liberá espacio temporal.",
            View::Duplicates => "Archivos idénticos que podrían liberar espacio.",
            View::Files => "Los archivos que más pesan dentro del escaneo.",
            View::Docker => "Contenedores, imágenes y cachés de Docker en modo solo lectura.",
            View::Scan => "Elegí la carpeta y las opciones para generar un nuevo informe.",
        }
    }
}

pub fn run(settings: Settings) -> Result<(), String> {
    let downloads_root = settings.downloads_root.to_string_lossy().into_owned();
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 840.0])
            .with_min_inner_size([980.0, 600.0])
            .with_title("FileKeeper"),
        ..Default::default()
    };
    eframe::run_native(
        "FileKeeper",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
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
    view: View,
    apps_state: apps::AppsState,
    temp_state: temp::TempState,
    duplicates_state: duplicates::DuplicatesState,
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
            view: if std::env::var("FILEKEEPER_GUI_VIEW").as_deref() == Ok("temp") {
                View::Temp
            } else {
                View::Overview
            },
            apps_state: apps::AppsState::default(),
            temp_state: temp::TempState::default(),
            duplicates_state: duplicates::DuplicatesState::default(),
        }
    }

    fn scanning(&self) -> bool {
        self.job_id.is_some()
    }

    fn scan_fraction(&self) -> Option<f32> {
        let job = self.jobs.get(self.job_id.as_deref()?)?;
        let total = job.total?;
        (total > 0).then(|| (job.done as f32 / total as f32).clamp(0.0, 1.0))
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
                        fmt_count(report.files),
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
                        self.status = progress_text(&job.phase, job.done, job.total);
                    }
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                None => {}
            }
        }
    }

    fn view_count(&self, view: View) -> Option<String> {
        let report = self.report.as_ref()?;
        match view {
            View::Apps if !report.apps.is_empty() => Some(report.apps.len().to_string()),
            View::Duplicates if !report.duplicates.is_empty() => {
                Some(report.duplicates.len().to_string())
            }
            View::Files if !report.top_files.is_empty() => Some(report.top_files.len().to_string()),
            _ => None,
        }
    }

    fn scan_summary(&self) -> (Color32, String, String) {
        if self.error.is_some() {
            return (
                theme::RED,
                "Escaneo con error".into(),
                "Revisá el detalle en Escaneo.".into(),
            );
        }
        if self.scanning() {
            let detail = self
                .job_id
                .as_ref()
                .and_then(|id| self.jobs.get(id))
                .map(|job| progress_text(&job.phase, job.done, job.total))
                .unwrap_or_else(|| "Preparando el escaneo…".into());
            return (theme::ACCENT, "Escaneando…".into(), detail);
        }
        if let Some(report) = &self.report {
            return (
                theme::GREEN,
                "Informe listo".into(),
                format!(
                    "{} archivos · {}",
                    fmt_count(report.files),
                    fmt_bytes(report.bytes)
                ),
            );
        }
        (
            theme::FAINT,
            "Sin informe".into(),
            "Elegí una carpeta para empezar.".into(),
        )
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        widgets::brand(ui);
        ui.add_space(24.0);
        ui.label(
            RichText::new("VISTAS")
                .size(10.5)
                .strong()
                .color(theme::FAINT),
        );
        ui.add_space(8.0);
        for view in View::ALL {
            let count = self.view_count(view);
            let active = self.view == view;
            if widgets::nav_item(ui, view.label(), count.as_deref(), active) {
                self.view = view;
            }
            ui.add_space(3.0);
        }

        ui.with_layout(Layout::bottom_up(egui::Align::LEFT), |ui| {
            let width = ui.available_width();
            let scanning = self.scanning();
            let label = if scanning {
                "Cancelar escaneo"
            } else {
                "Escanear ahora"
            };
            let button = if scanning {
                egui::Button::new(RichText::new(label).size(13.5).strong().color(theme::TEXT))
                    .fill(theme::CARD_HOVER)
                    .stroke(Stroke::new(1.0, theme::BORDER_STRONG))
            } else {
                egui::Button::new(
                    RichText::new(label)
                        .size(13.5)
                        .strong()
                        .color(theme::ACCENT_TEXT),
                )
                .fill(theme::ACCENT)
                .stroke(Stroke::new(1.0, theme::ACCENT))
            }
            .corner_radius(CornerRadius::same(10))
            .min_size(Vec2::new(width, 38.0));
            if ui.add(button).clicked() {
                if scanning {
                    self.cancel_scan();
                } else {
                    self.start_scan(&ctx);
                }
            }
            ui.add_space(10.0);
            let (dot, title, detail) = self.scan_summary();
            widgets::compact_card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                // El pie usa layout bottom_up: se agrega primero lo que va abajo.
                ui.label(RichText::new(detail).size(11.5).color(theme::MUTED));
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, dot);
                    ui.label(RichText::new(title).size(12.5).strong().color(theme::TEXT));
                });
            });
        });
    }

    fn page_header(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(self.view.title())
                        .size(25.0)
                        .strong()
                        .color(theme::TEXT),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(self.view.subtitle())
                        .size(13.0)
                        .color(theme::MUTED),
                );
            });
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                let scanning = self.scanning();
                if scanning {
                    if widgets::secondary_button(ui, "Cancelar").clicked() {
                        self.cancel_scan();
                    }
                } else if widgets::primary_button(ui, "Escanear").clicked() {
                    self.start_scan(&ctx);
                }
                ui.add_space(4.0);
                let folder = widgets::folder_label(&self.root);
                let chip = egui::Button::new(
                    RichText::new(format!("Carpeta · {folder}"))
                        .size(12.5)
                        .color(theme::MUTED),
                )
                .fill(theme::CARD)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(CornerRadius::same(9))
                .min_size(Vec2::new(0.0, 34.0));
                if ui
                    .add(chip)
                    .on_hover_text(format!("{} · Cambiar carpeta", self.root))
                    .clicked()
                {
                    self.view = View::Scan;
                }
            });
        });
    }

    fn main_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.page_header(ui);
        ui.add_space(16.0);
        let scroll_id = self.view.label();
        egui::ScrollArea::vertical()
            .id_salt(scroll_id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = &self.error {
                    widgets::callout(theme::ERROR_BG, theme::ERROR_BORDER).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("No se pudo completar el escaneo")
                                .size(13.5)
                                .strong()
                                .color(theme::RED),
                        );
                        ui.add_space(2.0);
                        ui.label(RichText::new(error).size(12.5).color(theme::TEXT));
                    });
                    ui.add_space(14.0);
                }
                let action = self.view_body(ui);
                match action {
                    views::Action::StartScan => self.start_scan(&ctx),
                    views::Action::CancelScan => self.cancel_scan(),
                    views::Action::ScanWithDocker => {
                        self.include_docker = true;
                        self.start_scan(&ctx);
                    }
                    views::Action::None => {}
                }
                ui.add_space(24.0);
            });
    }

    fn view_body(&mut self, ui: &mut Ui) -> views::Action {
        match self.view {
            View::Apps => {
                if let Some(report) = self.report.as_ref() {
                    let rescan = self.apps_state.view(ui, report, &mut self.view);
                    if rescan {
                        if self.scanning() {
                            self.cancel_scan();
                        }
                        views::Action::StartScan
                    } else {
                        views::Action::None
                    }
                } else {
                    let scanning = self.scanning();
                    let progress = self.scan_fraction();
                    views::no_report(ui, &mut self.view, scanning, &self.status, progress);
                    views::Action::None
                }
            }
            View::Scan => {
                let scanning = self.scanning();
                let progress = self.scan_fraction();
                let has_report = self.report.is_some();
                let mut state = views::ScanState {
                    root: &mut self.root,
                    include_duplicates: &mut self.include_duplicates,
                    include_docker: &mut self.include_docker,
                    downloads_root: &self.downloads_root,
                    scanning,
                    status: &self.status,
                    has_report,
                    progress,
                };
                views::scan(ui, &mut state, &mut self.view)
            }
            View::Temp => {
                self.temp_state.view(ui);
                views::Action::None
            }
            View::Duplicates => {
                if let Some(report) = self.report.as_ref() {
                    let rescan = self.duplicates_state.view(ui, report, &mut self.view);
                    if rescan {
                        if self.scanning() {
                            self.cancel_scan();
                        }
                        views::Action::StartScan
                    } else {
                        views::Action::None
                    }
                } else {
                    let scanning = self.scanning();
                    let progress = self.scan_fraction();
                    views::no_report(ui, &mut self.view, scanning, &self.status, progress);
                    views::Action::None
                }
            }
            view => match self.report.as_ref() {
                Some(report) => match view {
                    View::Overview => {
                        views::overview(ui, report, &mut self.view);
                        views::Action::None
                    }
                    View::Files => {
                        views::files(ui, report, &mut self.view);
                        views::Action::None
                    }
                    View::Docker => views::docker(ui, report, &mut self.view),
                    View::Apps | View::Temp | View::Duplicates | View::Scan => unreachable!(),
                },
                None => {
                    let scanning = self.scanning();
                    let progress = self.scan_fraction();
                    views::no_report(ui, &mut self.view, scanning, &self.status, progress);
                    views::Action::None
                }
            },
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
        egui::Panel::left("sidebar")
            .exact_size(236.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::SIDEBAR)
                    .inner_margin(Margin::symmetric(16, 18)),
            )
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(Margin::same(26)),
            )
            .show(ui, |ui| self.main_panel(ui));
    }
}

fn progress_text(phase: &str, done: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => format!(
            "{} · {} de {} archivos…",
            phase,
            fmt_count(done.min(total)),
            fmt_count(total)
        ),
        _ => format!("{} · {} archivos…", phase, fmt_count(done)),
    }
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

fn fmt_count(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatea_miles_y_bytes() {
        assert_eq!(fmt_count(0), "0");
        assert_eq!(fmt_count(1234567), "1.234.567");
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(1536), "1,5 KB");
    }

    #[test]
    fn etiqueta_de_carpeta_legible() {
        assert_eq!(
            widgets::folder_label("C:\\Users\\Felipe\\Downloads"),
            "Downloads"
        );
        assert_eq!(widgets::folder_label("   "), "Sin carpeta");
        let long = format!("C:\\{}", "carpeta-muy-larga-".repeat(3));
        let label = widgets::folder_label(&long);
        assert!(label.starts_with('…'));
        assert!(label.chars().count() <= 24);
    }
}
