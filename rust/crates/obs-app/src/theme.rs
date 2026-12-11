//! Thème Yami d'OBS (couleurs, police Open Sans), icônes Phosphor.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};
use std::cell::Cell;
use std::sync::Arc;

// Palette du thème courant. Valeurs de départ : Yami « Default »
// (frontend/data/themes/Yami.obt) ; `apply_palette` met celles du thème
// choisi (Paramètres > Apparence). Chaque couleur dit la variable d'OBS
// qu'elle reprend.
macro_rules! palette {
    ($($(#[$m:meta])* $name:ident = $var:literal, $r:literal, $g:literal, $b:literal;)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Clone, Copy)]
        enum Slot { $($name),* }
        /// Variable d'OBS de chaque couleur, dans l'ordre de `Slot`.
        pub(crate) const VARS: &[&str] = &[$($var),*];
        // Propre au fil de l'interface (les fenêtres détachées y tournent
        // aussi), comme « Réduire les animations ».
        thread_local! {
            static PALETTE: [Cell<Color32>; VARS.len()] = const { [$(Cell::new(Color32::from_rgb($r, $g, $b))),*] };
        }
        /// Palette de Yami (valeurs de départ).
        pub(crate) const YAMI: &[Color32] = &[$(Color32::from_rgb($r, $g, $b)),*];
        $(
            $(#[$m])*
            #[allow(non_snake_case)]
            #[inline]
            pub fn $name() -> Color32 {
                slot(Slot::$name)
            }
        )*
    };
}

palette! {
    /// Fond de l'aperçu (`--bg_preview`, grey8).
    WRAPPER = "bg_preview", 0x13, 0x14, 0x1a;
    /// Fond des blocs et des listes (`--bg_base`, grey6).
    SECTION = "bg_base", 0x27, 0x2a, 0x33;
    /// Fond de la fenêtre (`--bg_window`, grey7).
    BACKGROUND = "bg_window", 0x1d, 0x1f, 0x26;
    /// Bordures (`--border_color`, grey4).
    BORDER = "border_color", 0x3c, 0x40, 0x4d;
    /// Fond des boutons (`--button_bg`, grey4).
    BUTTON_BG = "button_bg", 0x3c, 0x40, 0x4d;
    /// Survol des boutons (`--button_bg_hover`, grey3).
    BUTTON = "button_bg_hover", 0x46, 0x4b, 0x59;
    /// Bouton enfoncé (`--button_bg_down`, grey7).
    BUTTON_DOWN = "button_bg_down", 0x1d, 0x1f, 0x26;
    /// Bordure d'un bouton survolé (`--button_border_hover`, grey1).
    BUTTON_BORDER_HOVER = "button_border_hover", 0x5b, 0x62, 0x73;
    /// Barre de titre des blocs (grey5).
    TITLE_BAR = "grey5", 0x32, 0x35, 0x40;
    /// Survol d'une ligne de liste (grey4).
    HOVER = "grey4", 0x3c, 0x40, 0x4d;
    /// Bordure des champs (`--input_border`, grey1).
    INPUT_BORDER = "input_border", 0x5b, 0x62, 0x73;
    /// Texte (`--text`, white1).
    TITLE = "text", 0xff, 0xff, 0xff;
    /// Texte courant (white2 ; `--text_light` des thèmes clairs).
    PARAGRAPH = "white2", 0xe1, 0xe1, 0xe1;
    /// Texte atténué (`--text_muted`, white5).
    ICON = "text_muted", 0x96, 0x96, 0x96;
    /// Couleur principale (`--primary`, blue3) : sélection, boutons actifs.
    PRIMARY = "primary", 0x28, 0x4c, 0xb8;
    /// `--primary_light` (blue2) : curseurs, repères.
    ACCENT = "primary_light", 0x47, 0x6b, 0xd7;
    /// `--primary_lighter` (blue1).
    ACCENT_LIGHT = "primary_lighter", 0x71, 0x8c, 0xdc;
    /// `--primary_darker` (blue5).
    BLUE5 = "primary_darker", 0x1a, 0x32, 0x78;
    BLUE6 = "blue6", 0x16, 0x2a, 0x64;
    WARNING = "red2", 0xe3, 0x3b, 0x57;
    INFO = "yellow2", 0xe5, 0xaf, 0x24;
    /// Vumètre : avant-plan vert, jaune, rouge (green2, yellow2, red2).
    METER_GREEN = "green2", 0x37, 0xd2, 0x47;
    METER_YELLOW = "yellow2", 0xe5, 0xaf, 0x24;
    METER_RED = "red2", 0xe3, 0x3b, 0x57;
    /// Vumètre : fonds (green5, yellow5, red5).
    METER_BG_GREEN = "green5", 0x17, 0x64, 0x1e;
    METER_BG_YELLOW = "yellow5", 0x6e, 0x52, 0x0d;
    METER_BG_RED = "red5", 0x7d, 0x12, 0x24;
}

thread_local! {
    static DARK: Cell<bool> = const { Cell::new(true) };
    /// Taille de la police (`[Appearance] FontScale`, 10 par défaut) et
    /// marge de la densité (`getPaddingForDensityId`, 4 pour « Normale »).
    static FONT_SCALE: Cell<f32> = const { Cell::new(10.0) };
    static PADDING: Cell<f32> = const { Cell::new(4.0) };
    /// `--border_radius` du thème.
    static RADIUS: Cell<u8> = const { Cell::new(4) };
}

fn slot(s: Slot) -> Color32 {
    PALETTE.with(|p| p[s as usize].get())
}

/// Vumètre : fonds vert, jaune, rouge.
#[allow(non_snake_case)]
pub fn METER_BG() -> [Color32; 3] {
    [METER_BG_GREEN(), METER_BG_YELLOW(), METER_BG_RED()]
}

/// Thème sombre (`dark` des méta-données du thème).
pub fn is_dark() -> bool {
    DARK.with(Cell::get)
}

/// Met une palette (dans l'ordre de `VARS`) ; `dark` choisit les visuels
/// d'egui de base.
pub(crate) fn apply_palette(colors: &[Color32], dark: bool, radius: f32) {
    RADIUS.with(|r| r.set(radius.round() as u8));
    PALETTE.with(|p| {
        for (slot, c) in p.iter().zip(colors) {
            slot.set(*c);
        }
    });
    DARK.with(|d| d.set(dark));
}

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
    // Icônes pleines (page ouverte de la barre latérale).
    egui_phosphor::add_font_bytes_as_family(&mut fonts, "plein", egui_phosphor::Variant::Fill.font_bytes());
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

/// Facteur de la taille de police (1 pour la taille 10 d'OBS).
pub fn font_factor() -> f32 {
    FONT_SCALE.with(Cell::get) / 10.0
}

/// Taille d'un texte (pas d'une icône) selon la taille de police choisie.
pub fn text_size(size: f32) -> f32 {
    size * font_factor()
}

/// Fond d'une ligne, d'une case ou d'une entrée survolée : le gris du thème
/// teinté de la couleur d'accent, pour que le survol se voie d'un coup d'œil.
#[allow(non_snake_case)]
pub fn HOVER_BG() -> Color32 {
    mix(HOVER(), ACCENT(), if is_dark() { 0.26 } else { 0.22 })
}

/// Liseré d'un élément survolé.
#[allow(non_snake_case)]
pub fn HOVER_EDGE() -> Color32 {
    mix(BORDER(), ACCENT(), 0.75)
}

/// Couleur d'un texte posé sur la couleur principale.
#[allow(non_snake_case)]
pub fn ON_PRIMARY() -> Color32 {
    if is_dark() { Color32::WHITE } else { TITLE() }
}

/// Police d'un texte dessiné à la main, à la taille de police choisie.
pub fn text_font(size: f32) -> FontId {
    FontId::proportional(text_size(size))
}

/// Taille de police et densité d'OBS, puis le style d'egui suit.
pub fn set_appearance(ctx: &egui::Context, font_scale: i64, padding: f64) {
    FONT_SCALE.with(|f| f.set(font_scale.clamp(1, 100) as f32));
    PADDING.with(|p| p.set(padding as f32));
    setup_style(ctx);
}

pub fn setup_style(ctx: &egui::Context) {
    let mut v = if is_dark() { egui::Visuals::dark() } else { egui::Visuals::light() };
    let radius = RADIUS.with(Cell::get);
    v.panel_fill = BACKGROUND();
    v.window_fill = BACKGROUND();
    v.extreme_bg_color = BACKGROUND();
    v.faint_bg_color = SECTION();
    v.override_text_color = Some(PARAGRAPH());
    v.selection.bg_fill = PRIMARY();
    v.selection.stroke = Stroke::new(1.0, ACCENT());
    v.hyperlink_color = ACCENT_LIGHT();
    v.window_stroke = Stroke::new(1.0, BORDER());
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER());
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, PARAGRAPH());
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(radius);
    }
    // Boutons : `--button_bg` au repos ; au survol, le fond prend la couleur
    // d'accent et un liseré franc ; à l'appui, la couleur principale.
    v.widgets.inactive.bg_fill = BUTTON_BG();
    v.widgets.inactive.weak_bg_fill = BUTTON_BG();
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, mix(BUTTON_BG(), INPUT_BORDER(), 0.35));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TITLE());
    let lit = mix(BUTTON(), ACCENT(), if is_dark() { 0.34 } else { 0.24 });
    v.widgets.hovered.bg_fill = lit;
    v.widgets.hovered.weak_bg_fill = lit;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT());
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TITLE());
    v.widgets.active.bg_fill = PRIMARY();
    v.widgets.active.weak_bg_fill = PRIMARY();
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_LIGHT());
    v.widgets.active.fg_stroke = Stroke::new(1.0, ON_PRIMARY());
    v.widgets.open.bg_fill = lit;
    v.widgets.open.weak_bg_fill = lit;
    v.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT());
    v.widgets.open.fg_stroke = Stroke::new(1.0, TITLE());
    // Le curseur d'un réglage colore sa piste jusqu'à la poignée.
    v.slider_trailing_fill = true;
    v.window_corner_radius = CornerRadius::same(radius);
    v.menu_corner_radius = CornerRadius::same(radius);
    ctx.set_visuals(v);
    let k = font_factor();
    // Densité : `--padding_base` (0,25 à 6 px) et `--spacing_base`
    // (2 + padding / 2) ; « Normale » (4) redonne les mesures d'origine.
    let pad = PADDING.with(Cell::get);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 2.0 + pad / 2.0);
        s.spacing.button_padding = egui::vec2(6.0 + pad, pad);
        s.spacing.interact_size.y = 18.0 + 2.0 * pad;
        // Les animations propres à egui (repli, défilement, survol des
        // widgets) un peu plus longues que par défaut, comme le reste.
        s.animation_time = if reduced_motion() { 0.0 } else { SELECT_TIME };
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0 * k));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0 * k));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.0 * k));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(18.0 * k));
        s.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(12.0 * k));
    });
}

/// Police des icônes pleines.
pub fn solid(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("plein".into()))
}

/// Police grasse des titres (Open Sans Bold).
pub fn medium(size: f32) -> FontId {
    FontId::new(text_size(size), FontFamily::Name("medium".into()))
}

/// Police du chat et de l'activité (Inter, comme Twitch).
pub fn chat_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("chat".into()))
}

pub fn chat_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("chat-gras".into()))
}

/// Couleurs du chat de Twitch, en thème sombre ou clair selon le thème :
/// fond, texte, texte secondaire, séparateurs.
#[allow(non_snake_case)]
pub fn CHAT_BG() -> Color32 {
    if is_dark() { Color32::from_rgb(0x18, 0x18, 0x1b) } else { Color32::WHITE }
}
#[allow(non_snake_case)]
pub fn CHAT_TEXT() -> Color32 {
    if is_dark() { Color32::from_rgb(0xef, 0xef, 0xf1) } else { Color32::from_rgb(0x0e, 0x0e, 0x10) }
}
#[allow(non_snake_case)]
pub fn CHAT_MUTED() -> Color32 {
    if is_dark() { Color32::from_rgb(0xad, 0xad, 0xb8) } else { Color32::from_rgb(0x53, 0x53, 0x5f) }
}
#[allow(non_snake_case)]
pub fn CHAT_LINE() -> Color32 {
    if is_dark() { Color32::from_rgb(0x2f, 0x2f, 0x35) } else { Color32::from_rgb(0xe6, 0xe6, 0xea) }
}
