//! Vista de limpieza de archivos temporales (%TEMP% y Temp de Windows).

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Ui};

use super::theme;
use super::widgets::{callout, caption, card, danger_button, secondary_button};
use super::{fmt_bytes, fmt_count};
use crate::modules::cleanup::temp::{self, TempCleanResult, TempSummary};

#[derive(Clone, Copy)]
enum Tone {
    Success,
    Warning,
    Error,
}

struct Feedback {
    tone: Tone,
    text: String,
}

#[derive(Default)]
pub struct TempState {
    summary: Option<TempSummary>,
    analyzing: bool,
    analyze_rx: Option<Receiver<TempSummary>>,
    started: bool,
    confirm_delete: bool,
    deleting: bool,
    delete_rx: Option<Receiver<TempCleanResult>>,
    feedback: Option<Feedback>,
}

impl TempState {
    fn start_analysis(&mut self, ctx: &egui::Context) {
        if self.analyzing || self.deleting {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("filekeeper-temp-analyze".into())
            .spawn(move || {
                let summary = temp::analyze();
                let _ = tx.send(summary);
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.analyzing = true;
                self.analyze_rx = Some(rx);
            }
            Err(error) => {
                self.analyzing = false;
                self.feedback = Some(Feedback {
                    tone: Tone::Error,
                    text: format!("No se pudo iniciar el análisis: {error}"),
                });
            }
        }
    }

    fn start_delete(&mut self, ctx: &egui::Context) {
        if self.deleting || self.analyzing {
            return;
        }
        self.confirm_delete = false;
        self.feedback = None;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("filekeeper-temp-clean".into())
            .spawn(move || {
                let result = temp::clean();
                let _ = tx.send(result);
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.deleting = true;
                self.delete_rx = Some(rx);
            }
            Err(error) => {
                self.feedback = Some(Feedback {
                    tone: Tone::Error,
                    text: format!("No se pudo iniciar la limpieza: {error}"),
                });
            }
        }
    }

    fn poll_analysis(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.analyze_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(summary) => {
                self.analyze_rx = None;
                self.analyzing = false;
                self.summary = Some(summary);
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => {
                self.analyze_rx = None;
                self.analyzing = false;
                self.feedback = Some(Feedback {
                    tone: Tone::Error,
                    text: "El análisis de temporales terminó sin resultado.".into(),
                });
            }
        }
    }

    fn poll_delete(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.delete_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.delete_rx = None;
                self.deleting = false;
                self.confirm_delete = false;
                self.feedback = Some(feedback_for(&result));
                self.start_analysis(ctx);
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => {
                self.delete_rx = None;
                self.deleting = false;
                self.confirm_delete = false;
                self.feedback = Some(Feedback {
                    tone: Tone::Error,
                    text: "La limpieza terminó sin respuesta del sistema.".into(),
                });
            }
        }
    }

    pub fn view(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_analysis(&ctx);
        self.poll_delete(&ctx);
        if !self.started {
            self.started = true;
            self.start_analysis(&ctx);
        }

        let mut refresh = false;
        let mut start_confirm = false;
        let deleting = self.deleting;
        let analyzing = self.analyzing;
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Archivos temporales")
                    .size(16.0)
                    .strong()
                    .color(theme::TEXT),
            );
            ui.add_space(3.0);
            caption(
                ui,
                "Se revisan %TEMP%, %TMP% y la carpeta Temp de Windows. La limpieza borra definitivamente su contenido (no va a la Papelera) y omite archivos en uso o sin permisos.",
            );
            ui.add_space(14.0);

            match &self.summary {
                Some(summary) => {
                    ui.label(
                        RichText::new("TOTAL EN TEMPORALES")
                            .size(10.5)
                            .strong()
                            .color(theme::FAINT),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(fmt_bytes(summary.bytes))
                            .size(26.0)
                            .strong()
                            .color(theme::TEXT),
                    );
                    ui.add_space(2.0);
                    caption(
                        ui,
                        &format!(
                            "{} archivos en {} carpeta(s) temporal(es).",
                            fmt_count(summary.files),
                            summary.roots.len()
                        ),
                    );
                    ui.add_space(12.0);
                    if summary.roots.is_empty() {
                        ui.label(
                            RichText::new("No se encontraron carpetas temporales accesibles.")
                                .size(13.0)
                                .color(theme::MUTED),
                        );
                    } else {
                        for root in &summary.roots {
                            egui::Frame::new()
                                .fill(theme::INPUT)
                                .stroke(Stroke::new(1.0, theme::BORDER))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&root.path)
                                                .monospace()
                                                .size(12.0)
                                                .color(theme::TEXT),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(2.0);
                                    caption(
                                        ui,
                                        &format!(
                                            "{} · {}",
                                            files_phrase(root.files),
                                            fmt_bytes(root.bytes)
                                        ),
                                    );
                                });
                            ui.add_space(6.0);
                        }
                    }
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(18.0).color(theme::ACCENT));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Analizando carpetas temporales…")
                                .size(13.0)
                                .color(theme::TEXT),
                        );
                    });
                }
            }

            ui.add_space(14.0);
            let can_clean = self
                .summary
                .as_ref()
                .is_some_and(|summary| summary.files > 0)
                && !deleting
                && !analyzing;
            ui.horizontal(|ui| {
                if danger_button(ui, "Borrar archivos temporales", can_clean).clicked() {
                    start_confirm = true;
                }
                if secondary_button(ui, "Actualizar").clicked() {
                    refresh = true;
                }
            });
            if deleting {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.0).color(theme::ACCENT));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Borrando archivos temporales…")
                            .size(12.5)
                            .color(theme::TEXT),
                    );
                });
            } else if analyzing && self.summary.is_some() {
                ui.add_space(8.0);
                caption(ui, "Actualizando el análisis…");
            }
        });

        if refresh {
            self.start_analysis(&ctx);
        }
        if start_confirm {
            self.confirm_delete = true;
        }

        if let Some(feedback) = &self.feedback {
            ui.add_space(12.0);
            let (bg, border, color, title) = match feedback.tone {
                Tone::Success => (
                    Color32::from_rgb(19, 43, 35),
                    Color32::from_rgb(39, 98, 77),
                    theme::GREEN,
                    "Listo",
                ),
                Tone::Warning => (
                    theme::WARN_BG,
                    theme::WARN_BORDER,
                    theme::AMBER,
                    "Limpieza parcial",
                ),
                Tone::Error => (
                    theme::ERROR_BG,
                    theme::ERROR_BORDER,
                    theme::RED,
                    "No se pudo completar",
                ),
            };
            callout(bg, border).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(title).size(12.5).strong().color(color));
                ui.add_space(2.0);
                ui.label(RichText::new(&feedback.text).size(12.5).color(theme::TEXT));
            });
        }

        if self.confirm_delete && !deleting && !analyzing {
            if let Some(summary) = self.summary.as_ref()
                && summary.files > 0
            {
                let modal = egui::Modal::new(egui::Id::unique("temp_clean_confirm_modal"))
                    .backdrop_color(Color32::from_black_alpha(170))
                    .frame(
                        egui::Frame::new()
                            .fill(theme::CARD)
                            .stroke(Stroke::new(1.0, theme::ERROR_BORDER))
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::same(20)),
                    )
                    .show(&ctx, |ui| {
                        ui.set_width(450.0);
                        ui.label(
                            RichText::new("¿Borrar todos los archivos temporales?")
                                .size(15.0)
                                .strong()
                                .color(theme::RED),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "Se eliminarán definitivamente {} archivos ({}). No se envían a la Papelera y no se pueden recuperar desde allí. Las aplicaciones pueden regenerarlos; las carpetas raíz no se borran.",
                                fmt_count(summary.files),
                                fmt_bytes(summary.bytes)
                            ))
                            .size(12.5)
                            .color(theme::TEXT),
                        );
                        ui.add_space(6.0);
                        caption(
                            ui,
                            "Cerrá las aplicaciones abiertas antes de continuar. Los archivos en uso o sin permisos se omiten y se informan al terminar.",
                        );
                        ui.add_space(14.0);
                        let mut confirm = false;
                        let mut cancel = false;
                        ui.horizontal(|ui| {
                            if danger_button(ui, "Borrar definitivamente", true).clicked() {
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
                    self.start_delete(&ctx);
                }
            } else {
                self.confirm_delete = false;
            }
        }
    }
}

fn feedback_for(result: &TempCleanResult) -> Feedback {
    if result.skipped == 0 {
        Feedback {
            tone: Tone::Success,
            text: format!(
                "{}, {}.",
                deleted_phrase(result.deleted_files),
                freed_phrase(result.freed_bytes)
            ),
        }
    } else if result.deleted_files > 0 {
        Feedback {
            tone: Tone::Warning,
            text: format!(
                "{}, {}. {}.",
                deleted_phrase(result.deleted_files),
                freed_phrase(result.freed_bytes),
                skipped_phrase(result.skipped)
            ),
        }
    } else {
        Feedback {
            tone: Tone::Error,
            text: format!(
                "No se pudo borrar ningún archivo. {}.",
                skipped_phrase(result.skipped)
            ),
        }
    }
}

fn deleted_phrase(count: u64) -> String {
    if count == 1 {
        "Se borró 1 archivo".to_string()
    } else {
        format!("Se borraron {} archivos", fmt_count(count))
    }
}

fn freed_phrase(bytes: u64) -> String {
    if bytes == 1 {
        "se liberó 1 byte".to_string()
    } else {
        format!("se liberaron {}", fmt_bytes(bytes))
    }
}

fn skipped_phrase(count: u64) -> String {
    if count == 1 {
        "Se omitió 1 elemento en uso o sin permisos".to_string()
    } else {
        format!(
            "Se omitieron {} elementos en uso o sin permisos",
            fmt_count(count)
        )
    }
}

fn files_phrase(count: u64) -> String {
    if count == 1 {
        "1 archivo".to_string()
    } else {
        format!("{} archivos", fmt_count(count))
    }
}
