//! Vista de duplicados exactos: grupos detectados y envío masivo de copias a
//! la Papelera conservando un original por grupo.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Ui};

use super::theme;
use super::widgets::{
    callout, caption, card, danger_button, empty_state, file_name, metric_card, path_row,
    secondary_button,
};
use super::{View, fmt_bytes, fmt_count};
use crate::core::recycle_bin;
use crate::core::safe_ops::strip_verbatim;
use crate::modules::cleanup::{CleanupReport, DuplicateReport};

struct DeleteOutcome {
    moved: usize,
    total: usize,
    errors: Vec<String>,
}

struct Feedback {
    ok: bool,
    text: String,
}

#[derive(Default)]
pub struct DuplicatesState {
    confirm_delete: bool,
    feedback: Option<Feedback>,
    deleting: bool,
    delete_rx: Option<Receiver<DeleteOutcome>>,
    rescan: bool,
}

impl DuplicatesState {
    fn poll_delete(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.delete_rx else {
            return;
        };
        match receiver.try_recv() {
            Ok(outcome) => {
                self.delete_rx = None;
                self.deleting = false;
                self.confirm_delete = false;
                if outcome.errors.is_empty() {
                    self.rescan = true;
                    self.feedback = Some(Feedback {
                        ok: true,
                        text: format!(
                            "Se enviaron {} copias a la Papelera de Windows. Se conserva un original de cada grupo; actualizando el informe…",
                            outcome.moved
                        ),
                    });
                } else {
                    if outcome.moved > 0 {
                        self.rescan = true;
                    }
                    let prefix = if outcome.moved > 0 {
                        format!(
                            "Se movieron {} de {} copias; ",
                            outcome.moved, outcome.total
                        )
                    } else {
                        "No se movió ninguna copia. ".to_string()
                    };
                    let detail = summarize_errors(&outcome.errors);
                    self.feedback = Some(Feedback {
                        ok: false,
                        text: format!("{prefix}{detail}"),
                    });
                }
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => {
                self.delete_rx = None;
                self.deleting = false;
                self.confirm_delete = false;
                self.feedback = Some(Feedback {
                    ok: false,
                    text: "La operación terminó sin respuesta del sistema.".into(),
                });
            }
        }
    }

    fn start_delete(&mut self, ctx: &egui::Context, groups: Vec<DuplicateReport>) {
        self.confirm_delete = false;
        self.feedback = None;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("filekeeper-recycle".into())
            .spawn(move || {
                let outcome = match collect_targets(&groups) {
                    Ok((targets, _bytes)) => move_all(targets),
                    Err(error) => DeleteOutcome {
                        moved: 0,
                        total: 0,
                        errors: vec![error],
                    },
                };
                let _ = tx.send(outcome);
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.deleting = true;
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

    pub fn view(&mut self, ui: &mut Ui, report: &CleanupReport, view: &mut View) -> bool {
        let ctx = ui.ctx().clone();
        self.poll_delete(&ctx);

        if report.duplicates.is_empty() {
            if empty_state(
                ui,
                "Sin duplicados exactos",
                "No se encontraron archivos idénticos en este informe. Verificá que «Buscar duplicados exactos» esté activado y volvé a escanear.",
                Some("Ir a Escaneo"),
            ) {
                *view = View::Scan;
            }
            return std::mem::take(&mut self.rescan);
        }

        let copies: usize = report
            .duplicates
            .iter()
            .map(|group| group.copies.len())
            .sum();
        ui.columns(3, |cols| {
            metric_card(
                &mut cols[0],
                "Espacio recuperable",
                &fmt_bytes(report.duplicate_bytes),
                "conservando una copia de cada grupo",
                theme::AMBER,
            );
            metric_card(
                &mut cols[1],
                "Grupos duplicados",
                &report.duplicates.len().to_string(),
                "archivos con contenido idéntico",
                theme::ACCENT,
            );
            metric_card(
                &mut cols[2],
                "Copias adicionales",
                &fmt_count(copies as u64),
                "podrían quedar solo como original",
                theme::PURPLE,
            );
        });

        if report.duplicates_incomplete {
            ui.add_space(16.0);
            callout(theme::WARN_BG, theme::WARN_BORDER).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("La búsqueda de duplicados quedó parcial")
                        .size(13.0)
                        .strong()
                        .color(theme::AMBER),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(
                        "Se alcanzó el límite de tiempo porque había muchísimos candidatos. Solo se listan los grupos encontrados; puede haber más copias sin analizar. Escaneá una carpeta más específica para un resultado completo.",
                    )
                    .size(12.5)
                    .color(theme::TEXT),
                );
            });
        }

        let target_count = copies;
        let target_bytes = report.duplicate_bytes;
        let deleting = self.deleting;

        ui.add_space(16.0);
        let mut start_confirm = false;
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Copias duplicadas")
                    .size(15.0)
                    .strong()
                    .color(theme::TEXT),
            );
            ui.add_space(3.0);
            caption(
                ui,
                "Envía todas las copias a la Papelera y conserva un original por grupo. Se identifican por contenido idéntico (SHA-256), no por nombre.",
            );
            ui.add_space(10.0);
            let enabled = target_count > 0 && !deleting;
            if danger_button(ui, "Enviar todas las copias a la papelera", enabled).clicked() {
                start_confirm = true;
            }
            ui.add_space(6.0);
            if deleting {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.0).color(theme::ACCENT));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Moviendo copias a la papelera…")
                            .size(12.5)
                            .color(theme::TEXT),
                    );
                });
            } else if target_count == 0 {
                ui.label(
                    RichText::new("No hay copias para enviar en este informe.")
                        .size(12.0)
                        .color(theme::MUTED),
                );
            } else {
                caption(
                    ui,
                    &format!(
                        "Listo para enviar {} copias ({}). Se pedirá confirmación.",
                        fmt_count(target_count as u64),
                        fmt_bytes(target_bytes)
                    ),
                );
            }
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

        ui.add_space(16.0);
        let limit = report.duplicates.len().min(50);
        let mut groups: Vec<_> = report.duplicates.iter().collect();
        groups.sort_by_key(|group| std::cmp::Reverse(group.size));
        for (index, group) in groups.iter().take(limit).enumerate() {
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                let title = format!(
                    "{}  ·  {}  ·  {}",
                    file_name(&group.keeper),
                    fmt_bytes(group.size),
                    copies_label(group.copies.len())
                );
                egui::CollapsingHeader::new(
                    RichText::new(title).size(14.0).strong().color(theme::TEXT),
                )
                .id_salt(("duplicate", index))
                .default_open(index == 0)
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    path_row(ui, "Original", theme::GREEN, &group.keeper);
                    ui.add_space(4.0);
                    for copy in &group.copies {
                        path_row(ui, "Copia", theme::AMBER, copy);
                        ui.add_space(4.0);
                    }
                });
            });
            ui.add_space(10.0);
        }
        if report.duplicates.len() > limit {
            caption(
                ui,
                &format!(
                    "Mostrando los primeros {} de {} grupos.",
                    limit,
                    report.duplicates.len()
                ),
            );
        }

        if start_confirm {
            self.confirm_delete = true;
        }
        if self.confirm_delete && !deleting && target_count > 0 {
            let modal = egui::Modal::new(egui::Id::unique("duplicate_copies_delete_modal"))
                .backdrop_color(Color32::from_black_alpha(170))
                .frame(
                    egui::Frame::new()
                        .fill(theme::CARD)
                        .stroke(Stroke::new(1.0, theme::ERROR_BORDER))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(20)),
                )
                .show(&ctx, |ui| {
                    ui.set_width(440.0);
                    ui.label(
                        RichText::new("¿Enviar todas las copias duplicadas a la papelera?")
                            .size(15.0)
                            .strong()
                            .color(theme::RED),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "Se moverán {} copias ({} recuperables) a la Papelera de Windows. Se conserva un original de cada grupo; podés restaurar las copias desde la Papelera si las necesitás.",
                            fmt_count(target_count as u64),
                            fmt_bytes(target_bytes)
                        ))
                        .size(12.5)
                        .color(theme::TEXT),
                    );
                    ui.add_space(14.0);
                    let mut confirm = false;
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        if danger_button(ui, "Enviar todas a la papelera", true).clicked() {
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
                self.start_delete(&ctx, report.duplicates.clone());
            }
        }

        std::mem::take(&mut self.rescan)
    }
}

fn summarize_errors(errors: &[String]) -> String {
    const LIMIT: usize = 4;
    if errors.len() <= LIMIT {
        return errors.join(" ");
    }
    format!(
        "{} … y {} errores más.",
        errors[..LIMIT].join(" "),
        errors.len() - LIMIT
    )
}

fn move_all(targets: Vec<PathBuf>) -> DeleteOutcome {
    const BATCH_SIZE: usize = 200;
    let total = targets.len();
    let mut moved = 0usize;
    let mut errors = Vec::new();
    let mut pending = targets.into_iter();
    loop {
        let chunk: Vec<PathBuf> = pending.by_ref().take(BATCH_SIZE).collect();
        if chunk.is_empty() {
            break;
        }
        match recycle_bin::move_validated_files_to_recycle_bin(&chunk) {
            Ok(()) => moved += chunk.len(),
            Err(_) => {
                for target in chunk {
                    if !target.exists() {
                        moved += 1;
                        continue;
                    }
                    match recycle_bin::move_validated_file_to_recycle_bin(&target) {
                        Ok(()) => moved += 1,
                        Err(error) => errors.push(format!("{}: {error}", target.display())),
                    }
                }
            }
        }
    }
    DeleteOutcome {
        moved,
        total,
        errors,
    }
}

fn collect_targets(groups: &[DuplicateReport]) -> Result<(Vec<PathBuf>, u64), String> {
    let mut keepers = HashSet::new();
    for group in groups {
        let path = Path::new(&group.keeper);
        let normalized = std::fs::canonicalize(path)
            .map(|canonical| strip_verbatim(&canonical))
            .unwrap_or_else(|_| path.to_path_buf());
        keepers.insert(normalize_key(&normalized));
    }

    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    let mut bytes = 0_u64;
    for group in groups {
        for copy in &group.copies {
            let target = recycle_bin::validate_removable_file(Path::new(copy))
                .map_err(|error| format!("{copy}: {error}"))?;
            let key = normalize_key(&target);
            if keepers.contains(&key) {
                continue;
            }
            if seen.insert(key) {
                targets.push(target);
                bytes = bytes.saturating_add(group.size);
            }
        }
    }
    Ok((targets, bytes))
}

fn normalize_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn copies_label(count: usize) -> String {
    if count == 1 {
        "1 copia".to_string()
    } else {
        format!("{count} copias")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use crate::modules::cleanup::DuplicateReport;

    #[test]
    fn collect_targets_excluye_keeper_y_duplicados_repetidos() {
        let dir = tempfile::tempdir().unwrap();
        let keeper = dir.path().join("original.bin");
        let copy = dir.path().join("copia.bin");
        let copy_two = dir.path().join("copia2.bin");
        fs::write(&keeper, vec![1_u8; 32]).unwrap();
        fs::write(&copy, vec![1_u8; 32]).unwrap();
        fs::write(&copy_two, vec![1_u8; 32]).unwrap();
        let group = DuplicateReport {
            keeper: keeper.to_string_lossy().into_owned(),
            copies: vec![
                copy.to_string_lossy().into_owned(),
                copy_two.to_string_lossy().into_owned(),
                copy.to_string_lossy().into_owned(),
                keeper.to_string_lossy().into_owned(),
            ],
            size: 32,
        };

        let (targets, bytes) = collect_targets(&[group]).unwrap();

        assert_eq!(targets.len(), 2);
        assert_eq!(bytes, 64);
        assert!(
            targets
                .iter()
                .all(|target| target.file_name().unwrap() != "original.bin")
        );
    }

    #[test]
    fn collect_targets_falla_si_falta_una_copia() {
        let dir = tempfile::tempdir().unwrap();
        let keeper = dir.path().join("original.bin");
        fs::write(&keeper, b"x").unwrap();
        let missing = dir.path().join("no-existe.bin");
        let group = DuplicateReport {
            keeper: keeper.to_string_lossy().into_owned(),
            copies: vec![missing.to_string_lossy().into_owned()],
            size: 1,
        };

        let error = collect_targets(&[group]).unwrap_err();
        assert!(error.contains("no-existe.bin"), "{error}");
    }
}
