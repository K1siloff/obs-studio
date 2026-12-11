//! Page Accessibilité d'OBS (`OBSBasicSettings_A11y.cpp`) : couleurs de
//! l'aperçu (sélection, rognage, survol) et des vumètres, préréglages
//! Par défaut / Daltoniens / Personnalisé, rangés dans [Accessibility] de
//! user.ini comme OBS. En plus, propre à ce logiciel : « Réduire les
//! animations », rangé dans `%APPDATA%\obs-rs-studio\interface.json`.

use crate::settings::group;
use crate::theme::*;
use eframe::egui::{self, Color32, RichText};
use obs_config::Config;

const SECTION: &str = "Accessibility";
/// `COLOR_PRESET_DEFAULT`, `COLOR_PRESET_COLOR_BLIND_1`, `COLOR_PRESET_CUSTOM`.
pub const PRESET_DEFAULT: i64 = 0;
pub const PRESET_COLOR_BLIND: i64 = 1;
pub const PRESET_CUSTOM: i64 = 99;

/// Clés et libellés, dans l'ordre de la page (`color1` à `color9`).
pub const KEYS: [&str; 9] = [
    "SelectRed",
    "SelectGreen",
    "SelectBlue",
    "MixerGreen",
    "MixerYellow",
    "MixerRed",
    "MixerGreenActive",
    "MixerYellowActive",
    "MixerRedActive",
];
pub const LABELS: [&str; 9] = [
    "Bordure de la source (sélection)",
    "Bordure de la source (rognage)",
    "Bordure de la source (survol)",
    "Bande de volume du mixeur (-60 à -20 dB)",
    "Bande de volume du mixeur (-20 à -9 dB)",
    "Bande de volume du mixeur (-9 à 0 dB)",
    "Bande de volume du mixeur (-60 à -20 dB) (active)",
    "Bande de volume du mixeur (-20 à -9 dB) (active)",
    "Bande de volume du mixeur (-9 à 0 dB) (active)",
];

/// `ResetDefaultColors` (entiers `0xAABBGGRR` de Qt, alpha nul).
pub const DEFAULTS: [i64; 9] =
    [0x0000FF, 0x00FF00, 0xFF7F00, 0x267f26, 0x267f7f, 0x26267f, 0x4cff4c, 0x4cffff, 0x4c4cff];
/// Préréglage « Daltoniens ».
pub const COLOR_BLIND: [i64; 9] =
    [0x3349F9, 0xFF56C9, 0xB09B44, 0x4A1A60, 0x1F2C97, 0x675B28, 0x742E94, 0x3349F9, 0xBEAC63];

/// `color_from_int` sans l'alpha (OBS dessine toujours opaque).
pub fn rgb(v: i64) -> Color32 {
    Color32::from_rgb((v & 0xff) as u8, ((v >> 8) & 0xff) as u8, ((v >> 16) & 0xff) as u8)
}

/// `color_to_int` d'une couleur opaque choisie ici (alpha 255 comme
/// `QColorDialog`).
pub fn to_int([r, g, b, a]: [u8; 4]) -> i64 {
    i64::from(r) | (i64::from(g) << 8) | (i64::from(b) << 16) | (i64::from(a) << 24)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct A11y {
    /// `OverrideColors` : la case du groupe.
    pub override_colors: bool,
    pub preset: i64,
    pub colors: [i64; 9],
    /// Couleurs personnalisées enregistrées (rendues en revenant à
    /// « Personnalisé »).
    pub custom: [i64; 9],
}

impl Default for A11y {
    fn default() -> Self {
        Self { override_colors: false, preset: PRESET_DEFAULT, colors: DEFAULTS, custom: DEFAULTS }
    }
}

impl A11y {
    /// `LoadA11ySettings`
    pub fn from_config(c: &Config) -> Self {
        let preset = if c.get_string(SECTION, "ColorPreset").is_some() { c.get_int(SECTION, "ColorPreset") } else { 0 };
        let custom = std::array::from_fn(|i| {
            if c.get_string(SECTION, KEYS[i]).is_some() { c.get_int(SECTION, KEYS[i]) } else { DEFAULTS[i] }
        });
        let mut a = Self { override_colors: c.get_bool(SECTION, "OverrideColors"), preset, colors: DEFAULTS, custom };
        a.colors = a.preset_colors();
        a
    }

    /// Les couleurs d'un préréglage (un numéro inconnu garde celles par
    /// défaut, comme OBS).
    pub fn preset_colors(&self) -> [i64; 9] {
        match self.preset {
            PRESET_COLOR_BLIND => COLOR_BLIND,
            PRESET_CUSTOM => self.custom,
            _ => DEFAULTS,
        }
    }

    /// `SaveA11ySettings` : tout le groupe.
    pub fn save(&self, c: &mut Config) {
        c.set_bool(SECTION, "OverrideColors", self.override_colors);
        c.set_int(SECTION, "ColorPreset", self.preset);
        for (k, v) in KEYS.iter().zip(self.colors) {
            c.set_int(SECTION, k, v);
        }
    }

    /// Couleurs que le logiciel utilise : celles d'OBS si la case est
    /// cochée, sinon celles du thème.
    pub fn effective(&self) -> Colors {
        if !self.override_colors {
            return Colors::theme();
        }
        let c = self.colors.map(rgb);
        Colors { selection: c[0], crop: c[1], hover: c[2], meter_bg: [c[3], c[4], c[5]], meter_fg: [c[6], c[7], c[8]] }
    }
}

/// Couleurs de l'aperçu et des vumètres en vigueur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub selection: Color32,
    pub crop: Color32,
    pub hover: Color32,
    pub meter_bg: [Color32; 3],
    pub meter_fg: [Color32; 3],
}

impl Colors {
    /// Le thème : sélection bleue de Yami, rognage vert d'OBS, survol en
    /// bleu atténué, vumètres de Yami.
    pub fn theme() -> Colors {
        Colors {
            selection: ACCENT(),
            crop: Color32::from_rgb(0, 255, 0),
            hover: ACCENT().linear_multiply(0.6),
            meter_bg: METER_BG(),
            meter_fg: [METER_GREEN(), METER_YELLOW(), METER_RED()],
        }
    }
}

// Propre au fil de l'interface (les fenêtres détachées y tournent aussi).
thread_local! {
    static CURRENT: std::cell::Cell<Option<Colors>> = const { std::cell::Cell::new(None) };
}

/// Les couleurs en vigueur (aperçu, vumètres, fenêtres détachées comprises).
pub fn colors() -> Colors {
    CURRENT.with(|c| c.get()).unwrap_or_else(Colors::theme)
}

pub fn set_colors(c: Colors) {
    CURRENT.with(|w| w.set(Some(c)));
}

/// Réglages propres au logiciel (`interface.json`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Interface {
    pub reduce_motion: bool,
    /// Entrées cachées de la barre latérale (un bit par [`crate::nav::Key`]).
    pub nav_hidden: u32,
}

impl Default for Interface {
    fn default() -> Self {
        Self { reduce_motion: false, nav_hidden: crate::nav::HIDDEN_BY_DEFAULT }
    }
}

fn interface_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join("obs-rs-studio").join("interface.json"))
}

impl Interface {
    pub fn load() -> Self {
        interface_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = interface_path().ok_or("APPDATA introuvable")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    }
}

/// Lit user.ini et `interface.json`, puis applique couleurs et animations.
pub(crate) fn startup(ctx: &egui::Context, dir: Option<&std::path::Path>, ephemeral: bool) -> Interface {
    let a = dir
        .and_then(|d| Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
        .map_or_else(A11y::default, |c| A11y::from_config(&c));
    set_colors(a.effective());
    let ui = if ephemeral { Interface::default() } else { Interface::load() };
    set_reduced_motion(ctx, ui.reduce_motion);
    ui
}

/// Le formulaire : valeurs affichées et valeurs lues.
#[derive(Clone, Debug, Default)]
pub(crate) struct A11yForm {
    pub now: A11y,
    pub original: A11y,
    pub ui: Interface,
    pub ui_original: Interface,
    /// Couleur en cours de choix (numéro et boîte).
    pub picking: Option<(usize, crate::item_color::Pick)>,
}

impl A11yForm {
    pub fn load(u: &Config, ui: Interface) -> Self {
        let a = A11y::from_config(u);
        Self { now: a, original: a, ui, ui_original: ui, picking: None }
    }

    pub fn any(&self) -> bool {
        self.colors_changed() || self.ui != self.ui_original
    }

    pub fn colors_changed(&self) -> bool {
        self.now != self.original
    }
}

const PRESETS: [(i64, &str); 3] =
    [(PRESET_DEFAULT, "Par défaut"), (PRESET_COLOR_BLIND, "Daltoniens"), (PRESET_CUSTOM, "Personnalisé")];

pub(crate) fn a11y_page(ui: &mut egui::Ui, f: &mut A11yForm) {
    let o = f.original;
    group(ui, "", |ui| {
        let color = if f.now.override_colors != o.override_colors { WARNING() } else { PARAGRAPH() };
        ui.checkbox(&mut f.now.override_colors, RichText::new("Utiliser des couleurs différentes").color(color));
        ui.add_space(6.0);
        ui.add_enabled_ui(f.now.override_colors, |ui| {
            egui::Grid::new("couleurs-accessibilite").num_columns(3).spacing([14.0, 8.0]).show(ui, |ui| {
                let color = if f.now.preset != o.preset { WARNING() } else { PARAGRAPH() };
                ui.label(RichText::new("Préréglage des couleurs").color(color));
                let shown = PRESETS.iter().find(|(p, _)| *p == f.now.preset).map_or("Par défaut", |(_, n)| n);
                let mut pick = None;
                let r = egui::ComboBox::from_id_salt("prereglage-couleurs").selected_text(shown).width(200.0).show_ui(
                    ui,
                    |ui| {
                        for (p, name) in PRESETS {
                            if ui.selectable_label(f.now.preset == p, name).clicked() {
                                pick = Some(p);
                            }
                        }
                    },
                );
                r.response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Préréglage des couleurs"));
                // `on_colorPreset_currentIndexChanged` : les couleurs du
                // préréglage (les personnalisées enregistrées pour le
                // dernier).
                if let Some(p) = pick {
                    f.now.preset = p;
                    f.now.colors = f.now.preset_colors();
                }
                ui.label("");
                ui.end_row();
                for (i, label) in LABELS.iter().enumerate() {
                    let changed = f.now.colors[i] != o.colors[i];
                    ui.label(RichText::new(*label).color(if changed { WARNING() } else { PARAGRAPH() }));
                    // `SetStyle` : le code de la couleur sur la couleur.
                    let c = rgb(f.now.colors[i]);
                    let text = format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
                    let ink = if c.intensity() > 0.5 { Color32::BLACK } else { Color32::WHITE };
                    let swatch = egui::Button::new(RichText::new(text).monospace().color(ink))
                        .fill(c)
                        .min_size(egui::vec2(110.0, 22.0))
                        .sense(egui::Sense::hover());
                    ui.add(swatch);
                    let b = ui.button("Sélectionner une couleur");
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Sélectionner : {label}"))
                    });
                    if b.clicked() {
                        let [r, g, bl, _] = c.to_array();
                        f.picking = Some((i, crate::item_color::Pick::new(*label, [r, g, bl, 255], false)));
                    }
                    ui.end_row();
                }
            });
        });
    });
    group(ui, "Animations", |ui| {
        let color = if f.ui.reduce_motion != f.ui_original.reduce_motion { WARNING() } else { PARAGRAPH() };
        ui.checkbox(&mut f.ui.reduce_motion, RichText::new("Réduire les animations").color(color));
        ui.label(
            RichText::new(
                "Fondus, glissés et transitions de l'interface deviennent instantanés. Réglage propre à ce logiciel, \
                 OBS ne l'a pas.",
            )
            .small()
            .color(ICON()),
        );
    });
    // La boîte de choix (`QColorDialog`) : OK passe en « Personnalisé ».
    if let Some((i, p)) = f.picking.as_mut()
        && let Some(ok) = p.modal(ui.ctx(), "couleur-accessibilite")
    {
        if ok {
            f.now.colors[*i] = to_int(p.rgba());
            f.now.custom = f.now.colors;
            f.now.preset = PRESET_CUSTOM;
        }
        f.picking = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prereglages_et_lecture_comme_obs() {
        let a = A11y::from_config(&Config::parse(""));
        assert_eq!(a, A11y::default());
        assert_eq!(a.effective(), Colors::theme());
        // Rouge par défaut : 0x0000FF se lit R=255.
        assert_eq!(rgb(DEFAULTS[0]), Color32::from_rgb(255, 0, 0));
        assert_eq!(rgb(DEFAULTS[2]), Color32::from_rgb(0, 127, 255));
        let c = Config::parse("[Accessibility]\nOverrideColors=true\nColorPreset=1\nSelectRed=255\n");
        let a = A11y::from_config(&c);
        assert_eq!(a.colors, COLOR_BLIND);
        assert_eq!(a.effective().selection, rgb(0x3349F9));
        // Personnalisé : les couleurs enregistrées, défaut pour les autres.
        let c = Config::parse("[Accessibility]\nOverrideColors=true\nColorPreset=99\nSelectRed=65280\n");
        let a = A11y::from_config(&c);
        assert_eq!(a.colors[0], 0x00ff00);
        assert_eq!(a.colors[1..], DEFAULTS[1..]);
        let mut out = Config::parse("");
        a.save(&mut out);
        assert_eq!(out.get_int(SECTION, "SelectRed"), 0x00ff00);
        assert_eq!(out.get_int(SECTION, "ColorPreset"), 99);
        assert!(out.get_bool(SECTION, "OverrideColors"));
        assert_eq!(to_int([0x33, 0x49, 0xf9, 255]), 0xFFF94933);
    }
}
