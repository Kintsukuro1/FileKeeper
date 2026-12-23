//! Vistas de la ventana nativa: resumen, aplicaciones, duplicados, archivos,
//! Docker y configuración del escaneo.

use std::path::Path;

use eframe::egui::{self, Align, Color32, Label, Layout, RichText, Sense, Ui, vec2};

use super::theme;
use super::widgets::{
    self, badge, bar, bar_row, caption, card, card_title, empty_state, file_name, link_button,
    metric_card, path_row, primary_button, secondary_button,
};
use super::{View, fmt_bytes, fmt_count};
use crate::modules::cleanup::{CleanupReport, TopFile};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    StartScan,
    CancelScan,
    ScanWithDocker,
}

pub struct ScanState<'a> {
    pub root: &'a mut String,
    pub include_duplicates: &'a mut bool,
    pub include_docker: &'a mut bool,
    pub downloads_root: &'a str,
    pub scanning: bool,
    pub status: &'a str,
    pub has_report: bool,
    pub progress: Option<f32>,
}

pub fn overview(ui: &mut Ui, report: &CleanupReport, view: &mut View) {
    let root_label = widgets::folder_label(&report.root);
    let groups = report.duplicates.len();
    let groups_text = format!("{groups} {}", if groups == 1 { "grupo" } else { "grupos" });
    let categories = report.categories.len();
    let categories_text = format!(
        "{categories} {}",
        if categories == 1 {
            "categoría"
        } else {
            "categorías"
        }
    );

    ui.columns(4, |cols| {
        metric_card(
            &mut cols[0],
            "Espacio total",
            &fmt_bytes(report.bytes),
            &root_label,
            theme::ACCENT,
        );
        metric_card(
            &mut cols[1],
            "Archivos",
            &fmt_count(report.files),
            &categories_text,
            theme::PURPLE,
        );
        metric_card(
            &mut cols[2],
            "Duplicados",
            &groups_text,
            &format!("{} recuperables", fmt_bytes(report.duplicate_bytes)),
            theme::AMBER,
        );
        metric_card(
            &mut cols[3],
            "Apps detectadas",
            &report.apps.len().to_string(),
            "cachés y desarrollo",
            theme::GREEN,
        );
    });

    if !report.warnings.is_empty() {
        ui.add_space(14.0);
        widgets::callout(theme::WARN_BG, theme::WARN_BORDER).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Advertencias del escaneo")
                    .size(13.5)
                    .strong()
                    .color(theme::AMBER),
            );
            ui.add_space(4.0);
            for warning in report.warnings.iter().take(6) {
                ui.label(
                    RichText::new(format!("• {warning}"))
                        .size(12.5)
                        .color(theme::TEXT),
                );
            }
            if report.warnings.len() > 6 {
                ui.label(
                    RichText::new(format!("y {} advertencias más", report.warnings.len() - 6))
                        .size(12.0)
                        .color(theme::MUTED),
                );
            }
        });
    }

    ui.add_space(16.0);
    ui.columns(2, |cols| {
        apps_card(&mut cols[0], report, view, 6);
        categories_card(&mut cols[1], report, 6);
    });

    ui.add_space(16.0);
    ui.columns(2, |cols| {
        duplicates_preview(&mut cols[0], report, view);
        files_preview(&mut cols[1], report, view);
    });
}

fn apps_card(ui: &mut Ui, report: &CleanupReport, view: &mut View, limit: usize) {
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if card_title(ui, "Consumo por aplicación", Some("Ver todas")) {
            *view = View::Apps;
        }
        caption(ui, "Cachés de apps y carpetas de desarrollo detectadas.");
        ui.add_space(12.0);
        if report.apps.is_empty() {
            ui.label(
                RichText::new("No se detectaron cachés de aplicaciones en esta carpeta.")
                    .size(13.0)
                    .color(theme::MUTED),
            );
            return;
        }
        let max = report
            .apps
            .iter()
            .map(|app| app.bytes)
            .max()
            .unwrap_or(1)
            .max(1);
        for (index, app) in report.apps.iter().take(limit).enumerate() {
            if index > 0 {
                ui.add_space(11.0);
            }
            bar_row(
                ui,
                &app.name,
                &fmt_bytes(app.bytes),
                None,
                app.bytes as f32 / max as f32,
                theme::palette(index),
            );
        }
        if report.apps.len() > limit {
            ui.add_space(10.0);
            ui.label(
                RichText::new(format!("y {} aplicaciones más", report.apps.len() - limit))
                    .size(12.0)
                    .color(theme::FAINT),
            );
        }
    });
}

fn categories_card(ui: &mut Ui, report: &CleanupReport, limit: usize) {
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Categorías de limpieza", None);
        caption(ui, "Tipo de archivo y qué tan seguro es limpiarlo.");
        ui.add_space(12.0);
        if report.categories.is_empty() {
            ui.label(
                RichText::new("Sin categorías de limpieza en esta carpeta.")
                    .size(13.0)
                    .color(theme::MUTED),
            );
            return;
        }
        let max = report
            .categories
            .iter()
            .map(|category| category.bytes)
            .max()
            .unwrap_or(1)
            .max(1);
        for (index, category) in report.categories.iter().take(limit).enumerate() {
            if index > 0 {
                ui.add_space(12.0);
            }
            let (risk_color, risk_label) = risk_style(&category.risk);
            let row = ui.horizontal(|ui| {
                ui.label(
                    RichText::new(category_label(&category.name))
                        .size(13.5)
                        .strong()
                        .color(theme::TEXT),
                );
                badge(ui, risk_label, risk_color);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(fmt_bytes(category.bytes))
                            .size(13.0)
                            .strong()
                            .color(theme::TEXT),
                    );
                });
            });
            row.response.on_hover_text(format!(
                "{}\n{} archivos",
                category.explanation,
                fmt_count(category.files)
            ));
            ui.add_space(5.0);
            bar(
                ui,
                category.bytes as f32 / max as f32,
                theme::palette(index + 2),
            );
        }
    });
}

fn duplicates_preview(ui: &mut Ui, report: &CleanupReport, view: &mut View) {
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if card_title(ui, "Duplicados", Some("Ver todos")) {
            *view = View::Duplicates;
        }
        caption(
            ui,
            &format!(
                "{} recuperables en {}.",
                fmt_bytes(report.duplicate_bytes),
                groups_label(report.duplicates.len())
            ),
        );
        ui.add_space(12.0);
        if report.duplicates.is_empty() {
            ui.label(
                RichText::new("No se encontraron duplicados exactos.")
                    .size(13.0)
                    .color(theme::MUTED),
            );
            return;
        }
        let mut groups: Vec<_> = report.duplicates.iter().collect();
        groups.sort_by_key(|group| std::cmp::Reverse(group.size));
        for (index, group) in groups.iter().take(3).enumerate() {
            if index > 0 {
                ui.add_space(11.0);
            }
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(fmt_bytes(group.size))
                            .size(12.5)
                            .strong()
                            .color(theme::AMBER),
                    );
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(file_name(&group.keeper))
                                    .size(13.0)
                                    .strong()
                                    .color(theme::TEXT),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&group.keeper);
                    });
                });
            });
            ui.label(
                RichText::new(format!(
                    "{} · {} en total",
                    copies_label(group.copies.len()),
                    files_label(group.copies.len() + 1)
                ))
                .size(11.5)
                .color(theme::FAINT),
            );
        }
        if report.duplicates.len() > 3 {
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("y {} grupos más", report.duplicates.len() - 3))
                    .size(12.0)
                    .color(theme::FAINT),
            );
        }
    });
}

fn files_preview(ui: &mut Ui, report: &CleanupReport, view: &mut View) {
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if card_title(ui, "Archivos más grandes", Some("Ver todos")) {
            *view = View::Files;
        }
        caption(ui, "Los archivos que más espacio ocupan en el escaneo.");
        ui.add_space(12.0);
        if report.top_files.is_empty() {
            ui.label(
                RichText::new("No hay archivos para mostrar.")
                    .size(13.0)
                    .color(theme::MUTED),
            );
            return;
        }
        for (index, file) in report.top_files.iter().take(5).enumerate() {
            if index > 0 {
                ui.add_space(11.0);
            }
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(fmt_bytes(file.size))
                            .size(12.5)
                            .strong()
                            .color(theme::TEXT),
                    );
                    if file.duplicate {
                        badge(ui, "dup", theme::AMBER);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(file_name(&file.path))
                                    .size(13.0)
                                    .strong()
                                    .color(theme::TEXT),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&file.path);
                    });
                });
            });
        }
    });
}

pub fn apps(ui: &mut Ui, report: &CleanupReport, view: &mut View) {
    if report.apps.is_empty() {
        if empty_state(
            ui,
            "Sin aplicaciones detectadas",
            "La carpeta escaneada no tiene cachés de apps ni carpetas de desarrollo. Probá con el acceso rápido «Perfil (apps)» para encontrar navegadores y herramientas.",
            Some("Ir a Escaneo"),
        ) {
            *view = View::Scan;
        }
        return;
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

    ui.add_space(14.0);
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Consumo por aplicación", None);
        caption(
            ui,
            "La barra compara cada aplicación con la de mayor consumo del escaneo.",
        );
        ui.add_space(14.0);
        for (index, app) in report.apps.iter().enumerate() {
            if index > 0 {
                ui.add_space(14.0);
            }
            let share = if report.bytes == 0 {
                0.0
            } else {
                app.bytes as f64 / report.bytes as f64 * 100.0
            };
            let detail = format!(
                "{} archivos · {:.1} % del total",
                fmt_count(app.files),
                share
            );
            bar_row(
                ui,
                &app.name,
                &fmt_bytes(app.bytes),
                Some(&detail),
                app.bytes as f32 / max as f32,
                theme::palette(index),
            );
        }
    });
}

pub fn duplicates(ui: &mut Ui, report: &CleanupReport, view: &mut View) {
    if report.duplicates.is_empty() {
        if empty_state(
            ui,
            "Sin duplicados exactos",
            "No se encontraron archivos idénticos en este informe. Verificá que «Buscar duplicados exactos» esté activado y volvé a escanear.",
            Some("Ir a Escaneo"),
        ) {
            *view = View::Scan;
        }
        return;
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
}

pub fn files(ui: &mut Ui, report: &CleanupReport, view: &mut View) {
    if report.top_files.is_empty() {
        if empty_state(
            ui,
            "Sin archivos para mostrar",
            "El escaneo no encontró archivos en la carpeta seleccionada.",
            Some("Ir a Escaneo"),
        ) {
            *view = View::Scan;
        }
        return;
    }

    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        caption(
            ui,
            "Ordenados de mayor a menor tamaño. «Abrir carpeta» muestra el archivo en el Explorador.",
        );
        ui.add_space(12.0);
        for (index, file) in report.top_files.iter().enumerate() {
            if index > 0 {
                ui.add_space(12.0);
                widgets::divider(ui);
                ui.add_space(12.0);
            }
            file_row(ui, index, file);
        }
    });
}

fn file_row(ui: &mut Ui, index: usize, file: &TopFile) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::small_button(ui, "Abrir carpeta").clicked() {
                widgets::open_folder(&file.path);
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new(fmt_bytes(file.size))
                    .size(13.5)
                    .strong()
                    .color(theme::TEXT),
            );
            if file.duplicate {
                badge(ui, "dup", theme::AMBER);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add_sized(
                    [28.0, 20.0],
                    Label::new(
                        RichText::new(format!("{:02}", index + 1))
                            .monospace()
                            .size(11.5)
                            .color(theme::FAINT),
                    ),
                );
                ui.vertical(|ui| {
                    ui.add(
                        Label::new(
                            RichText::new(file_name(&file.path))
                                .size(13.5)
                                .strong()
                                .color(theme::TEXT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&file.path);
                    ui.add(
                        Label::new(
                            RichText::new(parent_dir(&file.path))
                                .monospace()
                                .size(11.0)
                                .color(theme::FAINT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&file.path);
                });
            });
        });
    });
}

pub fn docker(ui: &mut Ui, report: &CleanupReport, view: &mut View) -> Action {
    let docker = &report.docker;
    if !docker.requested {
        let mut action = Action::None;
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(4.0);
            ui.label(
                RichText::new("Docker no incluido en este escaneo")
                    .size(17.0)
                    .strong()
                    .color(theme::TEXT),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Activá «Incluir Docker (solo lectura)» y volvé a escanear para ver el uso de disco de contenedores, imágenes y cachés.",
                )
                .size(13.0)
                .color(theme::MUTED),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Activar Docker y escanear").clicked() {
                    action = Action::ScanWithDocker;
                }
                if link_button(ui, "Ir a Escaneo").clicked() {
                    *view = View::Scan;
                }
            });
            ui.add_space(4.0);
        });
        return action;
    }

    if !docker.available {
        let mut retry = false;
        widgets::callout(theme::WARN_BG, theme::WARN_BORDER).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Docker no está disponible")
                    .size(16.0)
                    .strong()
                    .color(theme::AMBER),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    docker
                        .error
                        .as_deref()
                        .unwrap_or("No se pudo consultar Docker."),
                )
                .size(13.0)
                .color(theme::TEXT),
            );
            ui.add_space(4.0);
            caption(ui, "El resto del informe se generó normalmente.");
            ui.add_space(10.0);
            retry = primary_button(ui, "Volver a escanear con Docker").clicked();
        });
        return if retry {
            Action::ScanWithDocker
        } else {
            Action::None
        };
    }

    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Uso de disco de Docker", None);
        caption(ui, "Consulta de solo lectura al comando docker system df.");
        ui.add_space(12.0);
        if docker.items.is_empty() {
            ui.label(
                RichText::new("Docker respondió pero no devolvió elementos.")
                    .size(13.0)
                    .color(theme::MUTED),
            );
        } else {
            egui::Grid::new("docker_table")
                .num_columns(4)
                .spacing([28.0, 10.0])
                .show(ui, |ui| {
                    for header in ["TIPO", "ELEMENTOS", "TAMAÑO", "RECUPERABLE"] {
                        ui.label(
                            RichText::new(header)
                                .size(10.5)
                                .strong()
                                .color(theme::FAINT),
                        );
                    }
                    ui.end_row();
                    for item in &docker.items {
                        ui.label(
                            RichText::new(&item.kind)
                                .size(13.0)
                                .strong()
                                .color(theme::TEXT),
                        );
                        ui.label(RichText::new(&item.total).size(13.0).color(theme::MUTED));
                        ui.label(
                            RichText::new(&item.size)
                                .size(13.0)
                                .strong()
                                .color(theme::TEXT),
                        );
                        ui.label(
                            RichText::new(&item.reclaimable)
                                .size(13.0)
                                .color(theme::AMBER),
                        );
                        ui.end_row();
                    }
                });
        }
    });

    if let Some(warning) = &docker.warning {
        ui.add_space(12.0);
        widgets::callout(theme::WARN_BG, theme::WARN_BORDER).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(warning).size(12.5).color(theme::TEXT));
        });
    }

    ui.add_space(12.0);
    widgets::callout(theme::ACCENT_BG, theme::ACCENT_BORDER).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Solo lectura")
                .size(13.0)
                .strong()
                .color(theme::ACCENT),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "FileKeeper consulta Docker, pero no elimina contenedores, imágenes, cachés ni volúmenes.",
            )
            .size(12.5)
            .color(theme::MUTED),
        );
    });
    Action::None
}

pub fn no_report(
    ui: &mut Ui,
    view: &mut View,
    scanning: bool,
    status: &str,
    progress: Option<f32>,
) {
    if scanning {
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(20.0).color(theme::ACCENT));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Escaneando la carpeta…")
                            .size(16.0)
                            .strong()
                            .color(theme::TEXT),
                    );
                    ui.label(RichText::new(status).size(12.5).color(theme::MUTED));
                    if let Some(progress) = progress {
                        ui.add_space(8.0);
                        bar(ui, progress, theme::ACCENT);
                    }
                });
            });
        });
    } else if empty_state(
        ui,
        "Todavía no hay un informe",
        "Elegí una carpeta y pulsá «Escanear» para ver el consumo por aplicación, duplicados y archivos más grandes.",
        Some("Ir a Escaneo"),
    ) {
        *view = View::Scan;
    }
}

pub fn scan(ui: &mut Ui, state: &mut ScanState<'_>, view: &mut View) -> Action {
    let mut action = Action::None;

    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Carpeta a analizar", None);
        caption(
            ui,
            "Escribí una ruta o usá un acceso rápido. El escaneo corre en segundo plano y no modifica archivos.",
        );
        ui.add_space(12.0);
        ui.add(
            egui::TextEdit::singleline(state.root)
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(12, 9))
                .hint_text("Ej.: C:\\Users\\tu-usuario\\Downloads"),
        );
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Accesos rápidos:").size(12.0).color(theme::FAINT));
            if secondary_button(ui, "Descargas").clicked() {
                *state.root = state.downloads_root.to_string();
                action = Action::StartScan;
            }
            if let Ok(profile) = std::env::var("USERPROFILE")
                && secondary_button(ui, "Perfil (apps)").clicked()
            {
                *state.root = profile;
                action = Action::StartScan;
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA")
                && secondary_button(ui, "AppData Local").clicked()
            {
                *state.root = local;
                action = Action::StartScan;
            }
        });
    });

    ui.add_space(14.0);

    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Opciones del informe", None);
        ui.add_space(10.0);
        ui.checkbox(
            state.include_duplicates,
            RichText::new("Buscar duplicados exactos")
                .size(13.5)
                .strong()
                .color(theme::TEXT),
        );
        caption(
            ui,
            "Agrupa archivos idénticos por contenido y calcula cuánto espacio se podría recuperar.",
        );
        ui.add_space(12.0);
        ui.checkbox(
            state.include_docker,
            RichText::new("Incluir Docker (solo lectura)")
                .size(13.5)
                .strong()
                .color(theme::TEXT),
        );
        caption(
            ui,
            "Consulta el uso de disco de Docker si está instalado. No elimina contenedores, imágenes ni volúmenes.",
        );
    });

    ui.add_space(14.0);

    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Estado del escaneo", None);
        ui.add_space(10.0);
        if state.scanning {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(18.0).color(theme::ACCENT));
                ui.label(RichText::new(state.status).size(13.0).color(theme::TEXT));
            });
            if let Some(progress) = state.progress {
                ui.add_space(10.0);
                bar(ui, progress, theme::ACCENT);
            }
        } else if state.has_report {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, theme::GREEN);
                ui.add(
                    Label::new(RichText::new(state.status).size(13.0).color(theme::TEXT)).wrap(),
                );
            });
        } else if !state.status.is_empty() {
            ui.label(RichText::new(state.status).size(13.0).color(theme::MUTED));
        } else {
            ui.label(
                RichText::new("Todavía no se ejecutó ningún escaneo en esta sesión.")
                    .size(13.0)
                    .color(theme::MUTED),
            );
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if state.scanning {
                if secondary_button(ui, "Cancelar escaneo").clicked() {
                    action = Action::CancelScan;
                }
            } else if primary_button(ui, "Escanear ahora").clicked() {
                action = Action::StartScan;
            }
            if state.has_report && !state.scanning && link_button(ui, "Ver resumen").clicked() {
                *view = View::Overview;
            }
        });
    });

    action
}

fn risk_style(risk: &str) -> (Color32, &'static str) {
    if risk == "seguro" {
        (theme::GREEN, "Seguro")
    } else {
        (theme::AMBER, "Cuidado")
    }
}

fn category_label(name: &str) -> String {
    match name {
        "temporales" => "Temporales".to_string(),
        "caches" => "Cachés de desarrollo".to_string(),
        "caches_navegador" => "Cachés de navegador".to_string(),
        other => {
            let mut chars: Vec<char> = other.replace('_', " ").chars().collect();
            if let Some(first) = chars.first_mut() {
                *first = (*first).to_ascii_uppercase();
            }
            chars.into_iter().collect()
        }
    }
}

fn groups_label(count: usize) -> String {
    if count == 1 {
        "1 grupo".to_string()
    } else {
        format!("{count} grupos")
    }
}

fn copies_label(count: usize) -> String {
    if count == 1 {
        "1 copia".to_string()
    } else {
        format!("{count} copias")
    }
}

fn files_label(count: usize) -> String {
    if count == 1 {
        "1 archivo".to_string()
    } else {
        format!("{count} archivos")
    }
}

fn parent_dir(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_default()
}
