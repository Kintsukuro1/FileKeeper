//! Widgets reutilizables de la ventana nativa.

use std::path::Path;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Label, Layout, Margin, Rect,
    Response, RichText, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};

use super::theme;

pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(18))
}

pub fn compact_card() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
}

pub fn callout(bg: Color32, border: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
}

pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(13.5)
                .strong()
                .color(theme::ACCENT_TEXT),
        )
        .fill(theme::ACCENT)
        .stroke(Stroke::new(1.0, theme::ACCENT))
        .corner_radius(CornerRadius::same(9))
        .min_size(vec2(0.0, 34.0)),
    )
}

pub fn secondary_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(13.0).color(theme::TEXT))
            .fill(theme::CARD_HOVER)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 34.0)),
    )
}

pub fn small_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.0).color(theme::TEXT))
            .fill(theme::CARD_HOVER)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(7)),
    )
}

pub fn danger_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(label)
                .size(13.0)
                .strong()
                .color(Color32::from_rgb(35, 8, 12)),
        )
        .fill(theme::RED)
        .stroke(Stroke::new(1.0, theme::RED))
        .corner_radius(CornerRadius::same(9))
        .min_size(vec2(0.0, 34.0)),
    )
}

pub fn link_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).color(theme::ACCENT))
            .frame_when_inactive(false),
    )
}

pub fn card_title(ui: &mut Ui, title: &str, action: Option<&str>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(16.5).strong().color(theme::TEXT));
        if let Some(action) = action {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                clicked = link_button(ui, action).clicked();
            });
        }
    });
    clicked
}

pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(theme::MUTED));
}

pub fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, theme::BORDER);
}

pub fn badge(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            26,
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(color));
        });
}

pub fn bar(ui: &mut Ui, fraction: f32, color: Color32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 7.0), Sense::hover());
    let radius = CornerRadius::same(4);
    ui.painter().rect_filled(rect, radius, theme::TRACK);
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.0 {
        let filled = (rect.width() * fraction).max(6.0_f32.min(rect.width()));
        let fill = Rect::from_min_size(rect.min, vec2(filled, rect.height()));
        ui.painter().rect_filled(fill, radius, color);
    }
}

/// Fila con etiqueta a la izquierda, valor a la derecha y una barra debajo.
pub fn bar_row(
    ui: &mut Ui,
    name: &str,
    value: &str,
    detail: Option<&str>,
    fraction: f32,
    color: Color32,
) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(13.0).strong().color(theme::TEXT));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    Label::new(RichText::new(name).size(13.5).strong().color(theme::TEXT))
                        .truncate(),
                );
                if let Some(detail) = detail {
                    ui.add(
                        Label::new(RichText::new(detail).size(11.5).color(theme::FAINT)).truncate(),
                    );
                }
            });
        });
    });
    ui.add_space(5.0);
    bar(ui, fraction, color);
}

pub fn metric_card(ui: &mut Ui, title: &str, value: &str, detail: &str, accent: Color32) {
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(86.0);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, accent);
            ui.label(RichText::new(title).size(12.0).color(theme::MUTED));
        });
        ui.add_space(8.0);
        ui.label(RichText::new(value).size(25.0).strong().color(theme::TEXT));
        ui.add_space(2.0);
        ui.label(RichText::new(detail).size(11.5).color(theme::FAINT));
    });
}

pub fn empty_state(ui: &mut Ui, title: &str, message: &str, action: Option<&str>) -> bool {
    let mut clicked = false;
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(4.0);
        ui.label(RichText::new(title).size(17.0).strong().color(theme::TEXT));
        ui.add_space(4.0);
        ui.label(RichText::new(message).size(13.0).color(theme::MUTED));
        if let Some(label) = action {
            ui.add_space(12.0);
            clicked = primary_button(ui, label).clicked();
        }
        ui.add_space(4.0);
    });
    clicked
}

pub fn path_row(ui: &mut Ui, tag: &str, tag_color: Color32, path: &str) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if small_button(ui, "Abrir carpeta").clicked() {
                open_folder(path);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                badge(ui, tag, tag_color);
                ui.add(
                    Label::new(
                        RichText::new(path)
                            .monospace()
                            .size(12.0)
                            .color(theme::MUTED),
                    )
                    .truncate(),
                )
                .on_hover_text(path);
            });
        });
    });
}

pub fn brand(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), theme::ACCENT);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "FK",
            FontId::proportional(13.5),
            theme::ACCENT_TEXT,
        );
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new("FileKeeper")
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT),
            );
            ui.label(
                RichText::new("Gestor de espacio")
                    .size(11.5)
                    .color(theme::MUTED),
            );
        });
    });
}

pub fn nav_item(ui: &mut Ui, label: &str, count: Option<&str>, active: bool) -> bool {
    let width = ui.available_width();
    let height = 40.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, CornerRadius::same(10), theme::ACCENT_SOFT);
        let bar = Rect::from_min_size(
            pos2(rect.left() + 1.0, rect.top() + 10.0),
            vec2(3.0, height - 20.0),
        );
        painter.rect_filled(bar, CornerRadius::same(2), theme::ACCENT);
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(10), theme::CARD);
    }
    let text_color = if active || hovered {
        theme::TEXT
    } else {
        theme::MUTED
    };
    painter.text(
        pos2(rect.left() + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        text_color,
    );
    if let Some(count) = count {
        let count_color = if active { theme::ACCENT } else { theme::MUTED };
        let galley =
            painter.layout_no_wrap(count.to_owned(), FontId::proportional(11.0), count_color);
        let badge_size = vec2(galley.size().x + 14.0, 20.0);
        let badge_rect = Rect::from_min_size(
            pos2(
                rect.right() - badge_size.x - 10.0,
                rect.center().y - badge_size.y / 2.0,
            ),
            badge_size,
        );
        painter.rect_filled(
            badge_rect,
            CornerRadius::same(10),
            if active {
                Color32::from_rgb(31, 54, 82)
            } else {
                theme::CARD
            },
        );
        painter.galley(
            pos2(
                badge_rect.left() + 7.0,
                badge_rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            count_color,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, active, label));
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub fn open_folder(path: &str) {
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

pub fn file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

pub fn folder_label(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return "Sin carpeta".to_string();
    }
    let name = Path::new(trimmed)
        .file_name()
        .and_then(|part| part.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed);
    let chars: Vec<char> = name.chars().collect();
    if chars.len() > 26 {
        let tail: String = chars[chars.len() - 23..].iter().collect();
        format!("…{tail}")
    } else {
        name.to_string()
    }
}
