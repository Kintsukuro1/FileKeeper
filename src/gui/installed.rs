//! Vista de aplicaciones instaladas en Windows y envío a la papelera.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Label, Margin, RichText, Role, Sense,
    Stroke, Ui, WidgetInfo, pos2, vec2,
};

use super::fmt_bytes;
use super::theme;
use super::widgets::{self, callout, caption, card, danger_button, secondary_button};
use crate::modules::installed_apps::{self, InstalledApp};

struct DeleteOutcome {
    app_id: String,
    app_name: String,
    result: Result<(), String>,
}

struct Feedback {
    ok: bool,
    text: String,
}

#[derive(Default)]
pub struct InstalledState {
    apps: Vec<InstalledApp>,
    loaded: bool,
    load_error: Option<String>,
    filter: String,
    selected_id: Option<String>,
    confirm_delete: bool,
    feedback: Option<Feedback>,
    deleting: Option<String>,
    delete_rx: Option<Receiver<DeleteOutcome>>,
}

impl InstalledState {
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn count(&self) -> usize {
        self.apps.len()
    }

    fn reload(&mut self) {
        match installed_apps::list() {
            Ok(apps) => {
                self.apps = apps;
                self.load_error = None;
            }
            Err(error) => {
                self.apps.clear();
                self.load_error = Some(error);
            }
        }
        self.loaded = true;
        if let Some(selected) = &self.selected_id
            && !self.apps.iter().any(|app| &app.id == selected)
        {
            self.selected_id = None;
            self.confirm_delete = false;
        }
    }

    fn poll_delete(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.delete_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(outcome) => {
                self.delete_rx = None;
                self.deleting = None;
                match outcome.result {
                    Ok(()) => {
                        self.apps.retain(|app| app.id != outcome.app_id);
                        self.selected_id = None;
                        self.confirm_delete = false;
                        self.feedback = Some(Feedback {
                            ok: true,
                            text: format!(
                                "«{}» se movió a la Papelera de Windows. Podés restaurarla desde la Papelera si la necesitás.",
                                outcome.app_name
                            ),
                        });
                    }
                    Err(error) => {
                        self.confirm_delete = false;
                        self.feedback = Some(Feedback {
                            ok: false,
                            text: error,
                        });
                    }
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

    fn start_delete(
        &mut self,
        ctx: &egui::Context,
        app_id: String,
        app_name: String,
        target: PathBuf,
    ) {
        self.confirm_delete = false;
        self.feedback = None;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let thread_app_id = app_id.clone();
        let thread_app_name = app_name.clone();
        let spawned = std::thread::Builder::new()
            .name("filekeeper-recycle".into())
            .spawn(move || {
                let result = installed_apps::move_to_recycle_bin(&target);
                let _ = tx.send(DeleteOutcome {
                    app_id: thread_app_id,
                    app_name: thread_app_name,
                    result,
                });
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.deleting = Some(app_id);
                self.delete_rx = Some(rx);
            }
            Err(error) => {
                self.feedback = Some(Feedback {
                    ok: false,
                    text: format!("No se pudo iniciar la operación: {error}"),
                });
            }
        }
    }

    pub fn view(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_delete(&ctx);
        if !self.loaded {
            self.reload();
        }

        let mut refresh = false;
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Buscar aplicación…")
                        .desired_width(320.0)
                        .margin(Margin::symmetric(12, 8)),
                );
                if secondary_button(ui, "Actualizar").clicked() {
                    refresh = true;
                }
            });
            ui.add_space(8.0);
            caption(
                ui,
                "Aplicaciones de escritorio registradas en Windows. El tamaño es el estimado del sistema; las apps de Microsoft Store no se listan.",
            );
        });
        if refresh && self.deleting.is_none() {
            self.reload();
            self.feedback = None;
        }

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

        ui.add_space(14.0);

        if let Some(error) = &self.load_error {
            callout(theme::ERROR_BG, theme::ERROR_BORDER).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("No se pudieron leer las aplicaciones instaladas")
                        .size(13.5)
                        .strong()
                        .color(theme::RED),
                );
                ui.add_space(2.0);
                ui.label(RichText::new(error).size(12.5).color(theme::TEXT));
            });
            return;
        }

        let query = self.filter.trim().to_lowercase();
        let filtered: Vec<InstalledApp> = self
            .apps
            .iter()
            .filter(|app| matches_filter(app, &query))
            .cloned()
            .collect();
        let total = self.apps.len();
        let with_location = self
            .apps
            .iter()
            .filter(|app| app.location.is_some())
            .count();
        let selected_id = self.selected_id.clone();
        let selected = selected_id
            .as_ref()
            .and_then(|id| self.apps.iter().find(|app| &app.id == id))
            .cloned();
        let removable = selected
            .as_ref()
            .map(|app| installed_apps::removable_target(app, &self.apps));
        let deleting_selected = selected
            .as_ref()
            .is_some_and(|app| self.deleting.as_deref() == Some(app.id.as_str()));
        let confirm_delete = self.confirm_delete;
        let any_deleting = self.deleting.is_some();

        let list_summary = if query.is_empty() {
            format!("{total} aplicaciones · {with_location} con ubicación")
        } else {
            format!("{} de {total} aplicaciones", filtered.len())
        };

        let mut clicked_id: Option<String> = None;
        let mut open_location: Option<String> = None;
        let mut start_confirm = false;
        let mut cancel_confirm = false;
        let mut request_delete: Option<(String, String, PathBuf)> = None;

        ui.columns(2, |cols| {
            card().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                widgets::card_title(ui, "Programas detectados", None);
                caption(ui, &list_summary);
                ui.add_space(10.0);
                if total == 0 {
                    ui.label(
                        RichText::new("No se encontraron aplicaciones instaladas.")
                            .size(13.0)
                            .color(theme::MUTED),
                    );
                } else if filtered.is_empty() {
                    ui.label(
                        RichText::new("Ninguna aplicación coincide con la búsqueda.")
                            .size(13.0)
                            .color(theme::MUTED),
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("installed_apps_list")
                        .max_height(420.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (index, app) in filtered.iter().enumerate() {
                                if index > 0 {
                                    ui.add_space(4.0);
                                }
                                let selected_row = selected_id.as_deref() == Some(app.id.as_str());
                                if list_row(ui, app, selected_row) {
                                    clicked_id = Some(app.id.clone());
                                }
                            }
                        });
                }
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
                        "Hacé clic en una aplicación de la lista para ver su nombre, espacio estimado, ubicación y la opción de enviarla a la papelera.",
                    );
                    return;
                };

                ui.label(
                    RichText::new(&app.name)
                        .size(19.0)
                        .strong()
                        .color(theme::TEXT),
                );
                let meta = detail_meta(app);
                if !meta.is_empty() {
                    ui.add_space(3.0);
                    caption(ui, &meta);
                }

                ui.add_space(14.0);
                detail_label(ui, "ESPACIO EN DISCO");
                match app.estimated_bytes {
                    Some(bytes) => {
                        ui.label(
                            RichText::new(fmt_bytes(bytes))
                                .size(23.0)
                                .strong()
                                .color(theme::TEXT),
                        );
                        ui.add_space(2.0);
                        caption(ui, "Tamaño estimado informado por Windows.");
                    }
                    None => {
                        ui.label(
                            RichText::new("Sin dato")
                                .size(18.0)
                                .strong()
                                .color(theme::MUTED),
                        );
                        ui.add_space(2.0);
                        caption(ui, "Windows no informó un tamaño estimado para esta aplicación.");
                    }
                }

                ui.add_space(14.0);
                detail_label(ui, "UBICACIÓN");
                match &app.location {
                    Some(location) => {
                        egui::Frame::new()
                            .fill(theme::INPUT)
                            .stroke(Stroke::new(1.0, theme::BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    Label::new(
                                        RichText::new(location)
                                            .monospace()
                                            .size(12.0)
                                            .color(theme::TEXT),
                                    )
                                    .wrap(),
                                );
                            });
                        ui.add_space(8.0);
                        if secondary_button(ui, "Abrir carpeta").clicked() {
                            open_location = Some(location.clone());
                        }
                    }
                    None => {
                        ui.label(
                            RichText::new("Windows no informa la carpeta de instalación.")
                                .size(13.0)
                                .color(theme::MUTED),
                        );
                    }
                }

                ui.add_space(16.0);
                if deleting_selected {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(18.0).color(theme::ACCENT));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Moviendo la carpeta a la papelera…")
                                .size(13.0)
                                .color(theme::TEXT),
                        );
                    });
                } else if confirm_delete && matches!(removable, Some(Ok(_))) {
                    callout(theme::ERROR_BG, theme::ERROR_BORDER).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(format!("¿Enviar «{}» a la papelera?", app.name))
                                .size(14.0)
                                .strong()
                                .color(theme::RED),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Se moverá la carpeta completa a la Papelera de Windows. Solo se puede recuperar desde la Papelera. No se ejecuta el desinstalador oficial ni se borran entradas del registro, servicios o datos en otras carpetas.",
                            )
                            .size(12.5)
                            .color(theme::TEXT),
                        );
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if danger_button(ui, "Enviar a la papelera", !any_deleting).clicked()
                                && let Some(Ok(target)) = &removable
                            {
                                request_delete =
                                    Some((app.id.clone(), app.name.clone(), target.clone()));
                            }
                            if secondary_button(ui, "Cancelar").clicked() {
                                cancel_confirm = true;
                            }
                        });
                    });
                } else {
                    let (enabled, reason) = match &removable {
                        Some(Ok(_)) => (true, None),
                        Some(Err(reason)) => (false, Some(reason.clone())),
                        None => (
                            false,
                            Some("Windows no informa una ubicación para esta aplicación.".into()),
                        ),
                    };
                    if danger_button(ui, "Enviar a la papelera", enabled && !any_deleting).clicked()
                    {
                        start_confirm = true;
                    }
                    ui.add_space(6.0);
                    if let Some(reason) = reason {
                        ui.label(RichText::new(reason).size(12.0).color(theme::AMBER));
                    } else {
                        caption(ui, "Se pedirá confirmación antes de mover la carpeta.");
                    }
                }
            });
        });

        if let Some(id) = clicked_id
            && self.selected_id.as_deref() != Some(id.as_str())
        {
            self.selected_id = Some(id);
            self.confirm_delete = false;
        }
        if start_confirm {
            self.confirm_delete = true;
        }
        if cancel_confirm {
            self.confirm_delete = false;
        }
        if let Some(location) = open_location {
            widgets::open_folder(&location);
        }
        if let Some((app_id, app_name, target)) = request_delete {
            self.start_delete(&ctx, app_id, app_name, target);
        }
    }
}

fn matches_filter(app: &InstalledApp, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    app.name.to_lowercase().contains(query)
        || app
            .publisher
            .as_deref()
            .is_some_and(|publisher| publisher.to_lowercase().contains(query))
        || app
            .location
            .as_deref()
            .is_some_and(|location| location.to_lowercase().contains(query))
}

fn detail_meta(app: &InstalledApp) -> String {
    let mut parts = Vec::new();
    if let Some(publisher) = &app.publisher {
        parts.push(publisher.clone());
    }
    if let Some(version) = &app.version {
        parts.push(format!("Versión {version}"));
    }
    parts.join(" · ")
}

fn detail_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(10.5).strong().color(theme::FAINT));
    ui.add_space(4.0);
}

fn list_row(ui: &mut Ui, app: &InstalledApp, selected: bool) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 42.0), Sense::click());
    let hovered = response.hovered();
    let fill = if selected {
        theme::ACCENT_SOFT
    } else if hovered {
        theme::CARD_HOVER
    } else {
        theme::CARD
    };
    let stroke_color = if selected {
        theme::ACCENT
    } else if hovered {
        theme::BORDER_STRONG
    } else {
        theme::BORDER
    };
    let size_text = match app.estimated_bytes {
        Some(bytes) => fmt_bytes(bytes),
        None => "Sin tamaño".to_string(),
    };
    let name_text = fit_name(&app.name, width);
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(9),
        fill,
        Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        name_text,
        FontId::proportional(13.0),
        theme::TEXT,
    );
    painter.text(
        pos2(rect.right() - 12.0, rect.center().y),
        Align2::RIGHT_CENTER,
        size_text,
        FontId::proportional(11.5),
        theme::MUTED,
    );
    response.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            true,
            selected,
            format!(
                "{}, {}",
                app.name,
                match app.estimated_bytes {
                    Some(bytes) => fmt_bytes(bytes),
                    None => "sin tamaño".to_string(),
                }
            ),
        )
    });
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn fit_name(name: &str, width: f32) -> String {
    let max_chars = (((width - 120.0).max(60.0)) / 7.2).floor() as usize;
    if name.chars().count() <= max_chars {
        return name.to_string();
    }
    let mut out: String = name.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
