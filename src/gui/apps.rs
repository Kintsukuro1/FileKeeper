//! Vista de aplicaciones detectadas en el escaneo: consumo, ubicaciones
//! encontradas y envío de esas carpetas a la Papelera de Windows.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Label, Layout, Margin, RichText, Role,
    Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};

use super::theme;
use super::widgets::{self, callout, caption, card, danger_button, empty_state, secondary_button};
use super::{View, fmt_bytes, fmt_count};
use crate::core::recycle_bin;
use crate::modules::cleanup::{AppUsage, CleanupReport};

struct DeleteOutcome {
    app_name: String,
    moved: usize,
    total: usize,
    errors: Vec<String>,
}

struct Feedback {
    ok: bool,
    text: String,
}

enum Removal {
    Ready(Vec<PathBuf>),
    NoLocations,
    Invalid(String),
}

#[derive(Default)]
pub struct AppsState {
    selected: Option<String>,
    confirm_delete: bool,
    feedback: Option<Feedback>,
    deleting: Option<String>,
    delete_rx: Option<Receiver<DeleteOutcome>>,
    rescan: bool,
}

impl AppsState {
    fn poll_delete(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.delete_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(outcome) => {
                self.delete_rx = None;
                self.deleting = None;
                self.confirm_delete = false;
                if outcome.errors.is_empty() {
                    self.rescan = true;
                    self.feedback = Some(Feedback {
                        ok: true,
                        text: format!(
                            "Se enviaron {} carpeta(s) de «{}» a la Papelera de Windows. Actualizando el informe…",
                            outcome.moved, outcome.app_name
                        ),
                    });
                } else {
                    let prefix = if outcome.moved > 0 {
                        format!(
                            "Se movieron {} de {} carpetas; ",
                            outcome.moved, outcome.total
                        )
                    } else {
                        "No se movió ninguna carpeta. ".to_string()
                    };
                    self.feedback = Some(Feedback {
                        ok: false,
                        text: format!("{prefix}{}", outcome.errors.join(" ")),
                    });
                }
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => {
                self.delete_rx = None;
                self.deleting = None;
                self.confirm_delete = false;
                self.feedback = Some(Feedback {
                    ok: false,
                    text: "La operación terminó sin respuesta del sistema.".into(),
                });
            }
        }
    }

    fn start_delete(&mut self, ctx: &egui::Context, app_name: String, targets: Vec<PathBuf>) {
        self.confirm_delete = false;
        self.feedback = None;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let thread_name = app_name.clone();
        let total = targets.len();
        let spawned = std::thread::Builder::new()
            .name("filekeeper-recycle".into())
            .spawn(move || {
                let mut moved = 0usize;
                let mut errors = Vec::new();
                for target in targets {
                    match recycle_bin::move_to_recycle_bin(&target) {
                        Ok(()) => moved += 1,
                        Err(error) => {
                            errors.push(format!("{}: {error}", target.display()));
                        }
                    }
                }
                let _ = tx.send(DeleteOutcome {
                    app_name: thread_name,
                    moved,
                    total,
                    errors,
                });
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.deleting = Some(app_name);
                self.delete_rx = Some(rx);
                self.feedback = None;
            }
            Err(error) => {
                self.feedback = Some(Feedback {
                    ok: false,
                    text: format!("No se pudo iniciar la operación: {error}"),
                });
            }
        }
    }

    pub fn view(&mut self, ui: &mut Ui, report: &CleanupReport, view: &mut View) -> bool {
        let ctx = ui.ctx().clone();
        self.poll_delete(&ctx);

        if report.apps.is_empty() {
            if empty_state(
                ui,
                "Sin aplicaciones detectadas",
                "La carpeta escaneada no tiene cachés de apps ni carpetas de desarrollo. Probá con el acceso rápido «Perfil (apps)» para encontrar navegadores y herramientas.",
                Some("Ir a Escaneo"),
            ) {
                *view = View::Scan;
            }
            return std::mem::take(&mut self.rescan);
        }

        if let Some(selected) = &self.selected
            && !report.apps.iter().any(|app| &app.name == selected)
        {
            self.selected = None;
            self.confirm_delete = false;
        }

        let total: u64 = report.apps.iter().map(|app| app.bytes).sum();
        let max = report
            .apps
            .iter()
            .map(|app| app.bytes)
            .max()
            .unwrap_or(1)
            .max(1);
        let top = &report.apps[0];

        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("TOTAL EN APLICACIONES")
                    .size(10.5)
                    .strong()
                    .color(theme::FAINT),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(fmt_bytes(total))
                    .size(26.0)
                    .strong()
                    .color(theme::TEXT),
            );
            ui.add_space(2.0);
            caption(
                ui,
                &format!(
                    "{} apps · mayor consumo: {} ({})",
                    report.apps.len(),
                    top.name,
                    fmt_bytes(top.bytes)
                ),
            );
        });

        if let Some(feedback) = &self.feedback {
            ui.add_space(12.0);
            let (bg, border, color, title) = if feedback.ok {
                (
                    Color32::from_rgb(19, 43, 35),
                    Color32::from_rgb(39, 98, 77),
                    theme::GREEN,
                    "Listo",
                )
            } else {
                (
                    theme::ERROR_BG,
                    theme::ERROR_BORDER,
                    theme::RED,
                    "No se pudo completar",
                )
            };
            callout(bg, border).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(title).size(12.5).strong().color(color));
                ui.add_space(2.0);
                ui.label(RichText::new(&feedback.text).size(12.5).color(theme::TEXT));
            });
        }

        let selected_id = self.selected.clone();
        let selected = selected_id
            .as_ref()
            .and_then(|name| report.apps.iter().find(|app| &app.name == name))
            .cloned();
        let removal = selected.as_ref().map(validate_locations);
        if self.confirm_delete && !matches!(removal, Some(Removal::Ready(_))) {
            self.confirm_delete = false;
        }
        let deleting_selected = selected
            .as_ref()
            .is_some_and(|app| self.deleting.as_deref() == Some(app.name.as_str()));
        let any_deleting = self.deleting.is_some();

        let mut clicked: Option<String> = None;
        let mut open_location: Option<String> = None;
        let mut start_confirm = false;
        let mut request_delete: Option<(String, Vec<PathBuf>)> = None;

        ui.add_space(14.0);
        ui.columns(2, |cols| {
            card().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                widgets::card_title(ui, "Consumo por aplicación", None);
                caption(
                    ui,
                    "Hacé clic en una aplicación detectada para ver sus carpetas y enviarlas a la papelera.",
                );
                ui.add_space(12.0);
                let max_height = 430.0_f32;
                egui::ScrollArea::vertical()
                    .id_salt("detected_apps_list")
                    .max_height(max_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (index, app) in report.apps.iter().enumerate() {
                            if index > 0 {
                                ui.add_space(6.0);
                            }
                            let selected_row = selected_id.as_deref() == Some(app.name.as_str());
                            if app_row(
                                ui,
                                app,
                                max,
                                report.bytes,
                                index,
                                selected_row,
                            ) {
                                clicked = Some(app.name.clone());
                            }
                        }
                    });
            });

            card().show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                let Some(app) = &selected else {
                    ui.label(
                        RichText::new("Seleccioná una aplicación")
                            .size(17.0)
                            .strong()
                            .color(theme::TEXT),
                    );
                    ui.add_space(4.0);
                    caption(
                        ui,
                        "Las apps y cachés detectadas salen del escaneo actual. Hacé clic en una para ver su espacio, las carpetas encontradas y la opción de enviarlas a la papelera.",
                    );
                    return;
                };

                ui.label(
                    RichText::new(&app.name)
                        .size(19.0)
                        .strong()
                        .color(theme::TEXT),
                );
                ui.add_space(3.0);
                let share = if report.bytes == 0 {
                    0.0
                } else {
                    app.bytes as f64 / report.bytes as f64 * 100.0
                };
                caption(
                    ui,
                    &format!(
                        "Detectada en el escaneo · {} · {} % del total",
                        files_phrase(app.files),
                        fmt_percent(share)
                    ),
                );

                ui.add_space(14.0);
                detail_label(ui, "ESPACIO DETECTADO");
                ui.label(
                    RichText::new(fmt_bytes(app.bytes))
                        .size(23.0)
                        .strong()
                        .color(theme::TEXT),
                );

                ui.add_space(14.0);
                detail_label(ui, "DÓNDE SE ENCUENTRA");
                if app.locations.is_empty() {
                    ui.label(
                        RichText::new(
                            "Sin carpeta propia: esta entrada agrupa archivos sueltos del escaneo.",
                        )
                        .size(13.0)
                        .color(theme::MUTED),
                    );
                    ui.add_space(4.0);
                    caption(
                        ui,
                        "Para archivos individuales usá las vistas Archivos o Duplicados.",
                    );
                } else {
                    for location in &app.locations {
                        egui::Frame::new()
                            .fill(theme::INPUT)
                            .stroke(Stroke::new(1.0, theme::BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    Label::new(
                                        RichText::new(&location.path)
                                            .monospace()
                                            .size(12.0)
                                            .color(theme::TEXT),
                                    )
                                    .wrap(),
                                );
                            });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            caption(
                                ui,
                                &format!(
                                    "{} · {}",
                                    files_phrase(location.files),
                                    fmt_bytes(location.bytes)
                                ),
                            );
                            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                                if widgets::small_button(ui, "Abrir carpeta").clicked() {
                                    open_location = Some(location.path.clone());
                                }
                            });
                        });
                        ui.add_space(8.0);
                    }
                }

                ui.add_space(10.0);
                if deleting_selected {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(18.0).color(theme::ACCENT));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Moviendo las carpetas a la papelera…")
                                .size(13.0)
                                .color(theme::TEXT),
                        );
                    });
                } else if app.name == "Temporales" {
                    ui.label(
                        RichText::new(
                            "Los archivos temporales se limpian desde la vista Temporales para borrar el contenido de %TEMP%.",
                        )
                        .size(12.0)
                        .color(theme::AMBER),
                    );
                    ui.add_space(8.0);
                    if secondary_button(ui, "Ir a Temporales").clicked() {
                        *view = View::Temp;
                    }
                } else {
                    let (enabled, reason) = match &removal {
                        Some(Removal::Ready(_)) => (true, None),
                        Some(Removal::NoLocations) => (
                            false,
                            Some(
                                "Esta entrada agrupa archivos sueltos del escaneo, no una caché de aplicación; no se envía como app.",
                            ),
                        ),
                        Some(Removal::Invalid(reason)) => (false, Some(reason.as_str())),
                        None => (false, Some("No hay una aplicación seleccionada.")),
                    };
                    if danger_button(ui, "Enviar a la papelera", enabled && !any_deleting).clicked()
                    {
                        start_confirm = true;
                    }
                    ui.add_space(6.0);
                    if let Some(reason) = reason {
                        ui.label(RichText::new(reason).size(12.0).color(theme::AMBER));
                    } else {
                        caption(
                            ui,
                            "Se pedirá confirmación antes de mover las carpetas detectadas.",
                        );
                    }
                }
            });
        });

        if let Some(name) = clicked
            && self.selected.as_deref() != Some(name.as_str())
        {
            self.selected = Some(name);
            self.confirm_delete = false;
        }
        if start_confirm {
            self.confirm_delete = true;
        }
        if let Some(location) = open_location {
            widgets::open_folder(&location);
        }
        if self.confirm_delete
            && !any_deleting
            && let (Some(app), Some(Removal::Ready(targets))) = (&selected, &removal)
        {
            let modal = egui::Modal::new(egui::Id::unique("detected_app_delete_modal"))
                .backdrop_color(Color32::from_black_alpha(170))
                .frame(
                    egui::Frame::new()
                        .fill(theme::CARD)
                        .stroke(Stroke::new(1.0, theme::ERROR_BORDER))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(20)),
                )
                .show(&ctx, |ui| {
                    ui.set_width(430.0);
                    ui.label(
                        RichText::new(format!(
                            "¿Enviar las carpetas detectadas de «{}» a la papelera?",
                            app.name
                        ))
                        .size(15.0)
                        .strong()
                        .color(theme::RED),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "Se moverán {} carpeta(s) ({} detectados) a la Papelera de Windows. Podés restaurarlas desde la Papelera. No se desinstala el programa ni se toca el registro; las apps pueden regenerar estas cachés.",
                            app.locations.len(),
                            fmt_bytes(app.bytes)
                        ))
                        .size(12.5)
                        .color(theme::TEXT),
                    );
                    ui.add_space(6.0);
                    caption(
                        ui,
                        "Cerrá la aplicación antes de mover sus cachés para evitar archivos en uso.",
                    );
                    ui.add_space(14.0);
                    let mut confirm = false;
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        if danger_button(ui, "Enviar a la papelera", true).clicked() {
                            confirm = true;
                        }
                        if secondary_button(ui, "Cancelar").clicked() {
                            cancel = true;
                        }
                    });
                    (confirm, cancel)
                });
            let (confirm, cancel) = modal.inner;
            if modal.should_close() || cancel {
                self.confirm_delete = false;
            }
            if confirm {
                self.confirm_delete = false;
                request_delete = Some((app.name.clone(), targets.clone()));
            }
        }
        if let Some((name, targets)) = request_delete {
            self.start_delete(&ctx, name, targets);
        }
        std::mem::take(&mut self.rescan)
    }
}

fn validate_locations(app: &AppUsage) -> Removal {
    if app.locations.is_empty() {
        return Removal::NoLocations;
    }
    let mut targets = Vec::new();
    for location in &app.locations {
        match recycle_bin::validate_removable(std::path::Path::new(&location.path)) {
            Ok(target) => targets.push(target),
            Err(error) => {
                return Removal::Invalid(format!("{}: {error}", location.path));
            }
        }
    }
    Removal::Ready(targets)
}

fn detail_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(10.5).strong().color(theme::FAINT));
    ui.add_space(4.0);
}

fn files_phrase(count: u64) -> String {
    if count == 1 {
        "1 archivo".to_string()
    } else {
        format!("{} archivos", fmt_count(count))
    }
}

fn fmt_percent(value: f64) -> String {
    format!("{value:.1}").replace('.', ",")
}

fn app_row(
    ui: &mut Ui,
    app: &AppUsage,
    max_bytes: u64,
    total_bytes: u64,
    index: usize,
    selected: bool,
) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 58.0), Sense::click());
    let hovered = response.hovered();
    let fill = if selected {
        theme::ACCENT_SOFT
    } else if hovered {
        theme::CARD_HOVER
    } else {
        theme::CARD
    };
    let border = if selected {
        theme::ACCENT
    } else if hovered {
        theme::BORDER_STRONG
    } else {
        theme::BORDER
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(9),
        fill,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let name = fit_name(&app.name, width - 100.0);
    painter.text(
        pos2(rect.left() + 12.0, rect.top() + 17.0),
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(13.0),
        theme::TEXT,
    );
    painter.text(
        pos2(rect.right() - 12.0, rect.top() + 17.0),
        Align2::RIGHT_CENTER,
        fmt_bytes(app.bytes),
        FontId::proportional(12.5),
        theme::TEXT,
    );
    let share = if total_bytes == 0 {
        0.0
    } else {
        app.bytes as f64 / total_bytes as f64 * 100.0
    };
    painter.text(
        pos2(rect.left() + 12.0, rect.top() + 35.0),
        Align2::LEFT_CENTER,
        format!(
            "{} · {} % del total",
            files_phrase(app.files),
            fmt_percent(share)
        ),
        FontId::proportional(11.0),
        theme::FAINT,
    );
    let track = egui::Rect::from_min_size(
        pos2(rect.left() + 12.0, rect.bottom() - 11.0),
        vec2((rect.width() - 24.0).max(10.0), 5.0),
    );
    painter.rect_filled(track, CornerRadius::same(3), theme::TRACK);
    let fraction = (app.bytes as f32 / max_bytes as f32).clamp(0.0, 1.0);
    if fraction > 0.0 {
        let filled = (track.width() * fraction).max(4.0_f32.min(track.width()));
        painter.rect_filled(
            egui::Rect::from_min_size(track.min, vec2(filled, track.height())),
            CornerRadius::same(3),
            theme::palette(index),
        );
    }
    response.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            true,
            selected,
            format!("{}, {}", app.name, fmt_bytes(app.bytes)),
        )
    });
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn fit_name(name: &str, available_width: f32) -> String {
    let max_chars = ((available_width.max(60.0)) / 7.2).floor() as usize;
    if name.chars().count() <= max_chars {
        return name.to_string();
    }
    let mut out: String = name.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
