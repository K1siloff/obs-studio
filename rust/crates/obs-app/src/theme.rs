//! Thème sombre : fonds bleu nuit, blocs plus sombres, accent turquoise,
//! polices de Windows (Segoe UI) et icônes Phosphor.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};
use std::path::PathBuf;
use std::sync::Arc;

pub const WRAPPER: Color32 = Color32::from_rgb(0x05, 0x0d, 0x12);
pub const SECTION: Color32 = Color32::from_rgb(0x09, 0x16, 0x1d);
pub const BACKGROUND: Color32 = Color32::from_rgb(0x17, 0x24, 0x2d);
pub const BORDER: Color32 = Color32::from_rgb(0x2b, 0x38, 0x3f);
pub const BUTTON: Color32 = Color32::from_rgb(0x4f, 0x5e, 0x65);
pub const HOVER: Color32 = Color32::from_rgb(0x12, 0x21, 0x2a);
pub const TITLE: Color32 = Color32::WHITE;
pub const PARAGRAPH: Color32 = Color32::from_rgb(0xbd, 0xc2, 0xc4);
pub const ICON: Color32 = Color32::from_rgb(0x91, 0x97, 0x9a);
pub const TEAL: Color32 = Color32::from_rgb(0x80, 0xf5, 0xd2);
pub const WARNING: Color32 = Color32::from_rgb(0xf8, 0x56, 0x40);
pub const INFO: Color32 = Color32::from_rgb(0xe3, 0x97, 0x3e);
pub const METER_GREEN: Color32 = Color32::from_rgb(49, 195, 162);
pub const METER_YELLOW: Color32 = Color32::from_rgb(255, 205, 71);
pub const METER_RED: Color32 = Color32::from_rgb(252, 62, 63);

pub fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let windows = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:/Windows"));
    let read = |name: &str| std::fs::read(windows.join("Fonts").join(name)).ok();
    if let Some(bytes) = read("segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    let mut medium = Vec::new();
    if let Some(bytes) = read("seguisb.ttf") {
        fonts.font_data.insert("segoe-sb".into(), Arc::new(FontData::from_owned(bytes)));
        medium.push("segoe-sb".to_owned());
    }
    medium.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name("medium".into()), medium);
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    if let Some(f) = fonts.families.get_mut(&FontFamily::Name("medium".into())) {
        f.push("phosphor".into());
    }
    ctx.set_fonts(fonts);
}

pub fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BACKGROUND;
    v.window_fill = SECTION;
    v.extreme_bg_color = SECTION;
    v.faint_bg_color = SECTION;
    v.override_text_color = Some(PARAGRAPH);
    v.selection.bg_fill = BORDER;
    v.selection.stroke = Stroke::new(1.0, TEAL);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, PARAGRAPH);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(4);
    }
    v.widgets.inactive.bg_fill = BORDER;
    v.widgets.inactive.weak_bg_fill = BORDER;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = BUTTON;
    v.widgets.hovered.weak_bg_fill = BUTTON;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = BUTTON;
    v.widgets.active.weak_bg_fill = BUTTON;
    v.widgets.open.weak_bg_fill = BORDER;
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = CornerRadius::same(4);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
    });
}

/// Police semi-grasse des titres.
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
