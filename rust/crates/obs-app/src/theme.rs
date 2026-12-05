//! Thème Yami d'OBS (couleurs, police Open Sans), icônes Phosphor.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};
use std::sync::Arc;

// Palette du thème Yami d'OBS (frontend/data/themes/Yami.obt).
/// Fond de l'aperçu (`--bg_preview`, grey8).
pub const WRAPPER: Color32 = Color32::from_rgb(0x13, 0x14, 0x1a);
/// Fond des blocs et des listes (`--bg_base`, grey6).
pub const SECTION: Color32 = Color32::from_rgb(0x27, 0x2a, 0x33);
/// Fond de la fenêtre (`--bg_window`, grey7).
pub const BACKGROUND: Color32 = Color32::from_rgb(0x1d, 0x1f, 0x26);
/// Bordures et boutons (`--border_color`, `--button_bg`, grey4).
pub const BORDER: Color32 = Color32::from_rgb(0x3c, 0x40, 0x4d);
/// Survol des boutons (`--button_bg_hover`, grey3).
pub const BUTTON: Color32 = Color32::from_rgb(0x46, 0x4b, 0x59);
/// Barre de titre des blocs (grey5).
pub const TITLE_BAR: Color32 = Color32::from_rgb(0x32, 0x35, 0x40);
/// Survol d'une ligne de liste (grey4).
pub const HOVER: Color32 = Color32::from_rgb(0x3c, 0x40, 0x4d);
/// Bordure des champs (grey1).
pub const INPUT_BORDER: Color32 = Color32::from_rgb(0x5b, 0x62, 0x73);
pub const TITLE: Color32 = Color32::WHITE;
pub const PARAGRAPH: Color32 = Color32::from_rgb(0xe1, 0xe1, 0xe1);
/// Texte atténué (`--text_muted`, white5).
pub const ICON: Color32 = Color32::from_rgb(0x96, 0x96, 0x96);
/// Bleu d'OBS (`--primary`, blue3) : sélection, boutons actifs.
pub const PRIMARY: Color32 = Color32::from_rgb(0x28, 0x4c, 0xb8);
/// Bleu clair (`--primary_light`, blue2) : curseurs, repères.
pub const ACCENT: Color32 = Color32::from_rgb(0x47, 0x6b, 0xd7);
/// Bleu le plus clair (blue1).
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(0x71, 0x8c, 0xdc);
pub const BLUE5: Color32 = Color32::from_rgb(0x1a, 0x32, 0x78);
pub const BLUE6: Color32 = Color32::from_rgb(0x16, 0x2a, 0x64);
pub const WARNING: Color32 = Color32::from_rgb(0xe3, 0x3b, 0x57);
pub const INFO: Color32 = Color32::from_rgb(0xe5, 0xaf, 0x24);
/// Vumètre : avant-plan vert, jaune, rouge (green2, yellow2, red2).
pub const METER_GREEN: Color32 = Color32::from_rgb(0x37, 0xd2, 0x47);
pub const METER_YELLOW: Color32 = Color32::from_rgb(0xe5, 0xaf, 0x24);
pub const METER_RED: Color32 = Color32::from_rgb(0xe3, 0x3b, 0x57);
/// Vumètre : fonds (green5, yellow5, red5).
pub const METER_BG: [Color32; 3] =
    [Color32::from_rgb(0x17, 0x64, 0x1e), Color32::from_rgb(0x6e, 0x52, 0x0d), Color32::from_rgb(0x7d, 0x12, 0x24)];

/// Open Sans, la police d'OBS (`frontend/forms/fonts`, licence OFL).
pub fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let regular = include_bytes!("../../../../frontend/forms/fonts/OpenSans-Regular.ttf");
    let bold = include_bytes!("../../../../frontend/forms/fonts/OpenSans-Bold.ttf");
    fonts.font_data.insert("open-sans".into(), Arc::new(FontData::from_static(regular)));
    fonts.font_data.insert("open-sans-bold".into(), Arc::new(FontData::from_static(bold)));
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "open-sans".into());
    let mut medium = vec!["open-sans-bold".to_owned()];
    medium.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name("medium".into()), medium);
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    if let Some(f) = fonts.families.get_mut(&FontFamily::Name("medium".into())) {
        f.push("phosphor".into());
    }
    // Inter, la police du chat de Twitch (licence OFL, `fonts/`), pour le
    // chat et l'activité ; les autres polices servent de repli (emojis,
    // icônes).
    let inter = include_bytes!("../fonts/Inter-Regular.ttf");
    let inter_bold = include_bytes!("../fonts/Inter-Bold.ttf");
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(inter)));
    fonts.font_data.insert("inter-bold".into(), Arc::new(FontData::from_static(inter_bold)));
    let rest = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (name, first) in [("chat", "inter"), ("chat-gras", "inter-bold")] {
        let mut list = vec![first.to_owned()];
        list.extend(rest.iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), list);
    }
    ctx.set_fonts(fonts);
}

/// Durées du motion design (secondes) : survols vifs, sélections et
/// apparitions un peu plus lentes. Jamais plus de 0,25 s, pour qu'aucune
/// animation ne retarde une action.
pub const HOVER_TIME: f32 = 0.12;
pub const SELECT_TIME: f32 = 0.18;
pub const APPEAR_TIME: f32 = 0.22;

// « Réduire les animations » (Paramètres > Accessibilité) : toutes les
// durées tombent à zéro, celles d'egui comprises. Propre au fil de
// l'interface (les fenêtres détachées y tournent aussi).
thread_local! {
    static REDUCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn reduced_motion() -> bool {
    REDUCED.with(|r| r.get())
}

pub fn set_reduced_motion(ctx: &egui::Context, on: bool) {
    REDUCED.with(|r| r.set(on));
    ctx.global_style_mut(|s| s.animation_time = if on { 0.0 } else { SELECT_TIME });
}

/// Une durée d'animation, nulle quand les animations sont réduites.
pub fn motion_time(secs: f32) -> f32 {
    if reduced_motion() { 0.0 } else { secs }
}

/// Progression d'une apparition commencée il y a `elapsed` secondes
/// (sortie cubique sur `APPEAR_TIME`) ; tout de suite 1 si les animations
/// sont réduites.
pub fn appear(elapsed: f32) -> f32 {
    if reduced_motion() { 1.0 } else { ease_out(elapsed / APPEAR_TIME) }
}

/// Valeur animée de 0 à 1 (ou de 1 à 0) avec une sortie en douceur
/// (cubique), à partir d'un état vrai / faux.
pub fn fade(ctx: &egui::Context, id: egui::Id, on: bool, secs: f32) -> f32 {
    let t = ctx.animate_bool_with_time(id, on, motion_time(secs));
    ease_out(t)
}

/// Sortie en douceur (cubique) : rapide au début, posée à la fin.
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Mélange de deux couleurs (`t` = 0 : `a`, 1 : `b`).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

pub fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BACKGROUND;
    v.window_fill = BACKGROUND;
    v.extreme_bg_color = BACKGROUND;
    v.faint_bg_color = SECTION;
    v.override_text_color = Some(PARAGRAPH);
    v.selection.bg_fill = PRIMARY;
    v.selection.stroke = Stroke::new(1.0, ACCENT_LIGHT);
    v.hyperlink_color = ACCENT_LIGHT;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, PARAGRAPH);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(4);
    }
    // Boutons d'OBS : grey4, survol grey3 bordé de grey1, appui grey7.
    v.widgets.inactive.bg_fill = BORDER;
    v.widgets.inactive.weak_bg_fill = BORDER;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TITLE);
    v.widgets.hovered.bg_fill = BUTTON;
    v.widgets.hovered.weak_bg_fill = BUTTON;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, INPUT_BORDER);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TITLE);
    v.widgets.active.bg_fill = BACKGROUND;
    v.widgets.active.weak_bg_fill = BACKGROUND;
    v.widgets.active.bg_stroke = Stroke::new(1.0, INPUT_BORDER);
    v.widgets.open.weak_bg_fill = BUTTON;
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = CornerRadius::same(4);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 26.0;
        // Les animations propres à egui (repli, défilement, survol des
        // widgets) un peu plus longues que par défaut, comme le reste.
        s.animation_time = SELECT_TIME;
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.0));
    });
}

/// Police grasse des titres (Open Sans Bold).
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

/// Police du chat et de l'activité (Inter, comme Twitch).
pub fn chat_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("chat".into()))
}

pub fn chat_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("chat-gras".into()))
}

/// Couleurs du chat de Twitch en thème sombre : fond, texte, texte
/// secondaire, séparateurs.
pub const CHAT_BG: Color32 = Color32::from_rgb(0x18, 0x18, 0x1b);
pub const CHAT_TEXT: Color32 = Color32::from_rgb(0xef, 0xef, 0xf1);
pub const CHAT_MUTED: Color32 = Color32::from_rgb(0xad, 0xad, 0xb8);
pub const CHAT_LINE: Color32 = Color32::from_rgb(0x2f, 0x2f, 0x35);
