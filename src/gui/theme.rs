//! Paleta y estilo visual de la ventana nativa.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, Vec2,
};

pub const BG: Color32 = Color32::from_rgb(13, 17, 24);
pub const SIDEBAR: Color32 = Color32::from_rgb(10, 13, 19);
pub const CARD: Color32 = Color32::from_rgb(21, 27, 38);
pub const CARD_HOVER: Color32 = Color32::from_rgb(28, 36, 50);
pub const INPUT: Color32 = Color32::from_rgb(15, 20, 29);
pub const TRACK: Color32 = Color32::from_rgb(33, 43, 59);
pub const BORDER: Color32 = Color32::from_rgb(36, 46, 62);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(54, 68, 91);
pub const TEXT: Color32 = Color32::from_rgb(233, 239, 248);
pub const MUTED: Color32 = Color32::from_rgb(148, 162, 184);
pub const FAINT: Color32 = Color32::from_rgb(103, 117, 139);
pub const ACCENT: Color32 = Color32::from_rgb(88, 166, 255);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(24, 43, 68);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(8, 18, 32);
pub const GREEN: Color32 = Color32::from_rgb(78, 201, 150);
pub const AMBER: Color32 = Color32::from_rgb(240, 184, 88);
pub const RED: Color32 = Color32::from_rgb(244, 112, 112);
pub const PURPLE: Color32 = Color32::from_rgb(168, 139, 250);
pub const WARN_BG: Color32 = Color32::from_rgb(44, 36, 21);
pub const WARN_BORDER: Color32 = Color32::from_rgb(90, 70, 34);
pub const ERROR_BG: Color32 = Color32::from_rgb(48, 25, 30);
pub const ERROR_BORDER: Color32 = Color32::from_rgb(104, 48, 55);
pub const ACCENT_BG: Color32 = Color32::from_rgb(20, 35, 56);
pub const ACCENT_BORDER: Color32 = Color32::from_rgb(45, 78, 122);

const PALETTE: [Color32; 8] = [
    Color32::from_rgb(88, 166, 255),
    Color32::from_rgb(78, 201, 150),
    Color32::from_rgb(168, 139, 250),
    Color32::from_rgb(240, 184, 88),
    Color32::from_rgb(244, 130, 160),
    Color32::from_rgb(86, 204, 222),
    Color32::from_rgb(162, 200, 110),
    Color32::from_rgb(140, 152, 172),
];

pub fn palette(index: usize) -> Color32 {
    PALETTE[index % PALETTE.len()]
}

pub fn apply(ctx: &egui::Context) {
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(12.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.5, FontFamily::Monospace),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(24.0, FontFamily::Proportional),
    );
    style.spacing.item_spacing = Vec2::new(12.0, 10.0);
    style.spacing.button_padding = Vec2::new(14.0, 7.0);
    style.spacing.interact_size = Vec2::new(36.0, 32.0);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = CARD;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.extreme_bg_color = INPUT;
    visuals.text_edit_bg_color = Some(INPUT);
    visuals.faint_bg_color = CARD_HOVER;
    visuals.weak_text_color = Some(MUTED);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = AMBER;
    visuals.error_fg_color = RED;
    visuals.selection.bg_fill = Color32::from_rgb(42, 82, 132);
    visuals.selection.stroke = Stroke::new(1.0, TEXT);
    visuals.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(90),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(80),
    };

    let radius = CornerRadius::same(8);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = CARD;
    widgets.noninteractive.weak_bg_fill = CARD;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    widgets.noninteractive.corner_radius = CornerRadius::same(10);

    widgets.inactive.bg_fill = CARD_HOVER;
    widgets.inactive.weak_bg_fill = CARD_HOVER;
    widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    widgets.inactive.corner_radius = radius;
    widgets.inactive.expansion = 0.0;

    widgets.hovered.bg_fill = Color32::from_rgb(34, 45, 63);
    widgets.hovered.weak_bg_fill = Color32::from_rgb(34, 45, 63);
    widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    widgets.hovered.corner_radius = radius;
    widgets.hovered.expansion = 0.0;

    widgets.active.bg_fill = ACCENT_SOFT;
    widgets.active.weak_bg_fill = ACCENT_SOFT;
    widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
    widgets.active.corner_radius = radius;
    widgets.active.expansion = 0.0;

    widgets.open.bg_fill = CARD_HOVER;
    widgets.open.weak_bg_fill = CARD_HOVER;
    widgets.open.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    widgets.open.fg_stroke = Stroke::new(1.0, TEXT);
    widgets.open.corner_radius = radius;

    style.visuals = visuals;
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
    ctx.set_theme(egui::ThemePreference::Dark);
}
