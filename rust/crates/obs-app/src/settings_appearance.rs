//! Page « Apparence » des paramètres (`OBSBasicSettings_Appearance.cpp`) :
//! thème, style, taille de la police et densité, enregistrés dans
//! `[Appearance]` de `user.ini`.

use crate::settings::group;
use crate::theme::*;
use crate::themes::{Appearance, Applied, Theme};
use eframe::egui::{self, RichText, Stroke};
use obs_config::Config;

/// Boutons de densité : identifiant d'OBS (`QButtonGroup`) et libellé.
pub(crate) const DENSITIES: [(i64, &str); 4] =
    [(-2, "Classique"), (-3, "Compacte"), (-4, "Normale"), (-5, "Confortable")];

pub(crate) struct AppearanceForm {
    pub themes: Vec<Theme>,
    /// Apparence enregistrée (`savedTheme`), rétablie par « Annuler ».
    pub original: Appearance,
    pub now: Appearance,
    /// Thème affiché : ce qu'il prend de la taille de police et de la
    /// densité.
    pub applied: Option<Applied>,
    /// Thème choisi dans une liste : l'interface le prend aussitôt, comme
    /// OBS (`LoadAppearanceSettings(true)`).
    pub preview: bool,
    /// Thèmes proposés : identifiant, nom, palette (pour leur carte).
    cards: Vec<(String, String, Applied)>,
}

impl AppearanceForm {
    pub fn load(themes: Vec<Theme>, u: &Config) -> Self {
        let original = Appearance::load(&themes, u);
        let applied = crate::themes::apply(&themes, &original.theme);
        let cards = cards(&themes);
        Self { themes, now: original.clone(), original, applied, preview: false, cards }
    }

    pub fn any(&self) -> bool {
        self.now != self.original
    }

    /// Bouton de densité coché : celui de l'identifiant, « Normale » sinon
    /// (case cochée du formulaire d'OBS).
    pub fn checked_density(&self) -> i64 {
        if DENSITIES.iter().any(|(id, _)| *id == self.now.density) { self.now.density } else { -4 }
    }

    /// `SaveAppearanceSettings` : le thème seulement s'il a changé, la
    /// taille et la densité (le bouton coché) toujours.
    pub fn save(&self, u: &mut Config) {
        if self.now.theme != self.original.theme {
            u.set_string("Appearance", "ObsRsTheme", &self.now.theme);
            // OBS garde son thème : il ne connaît pas ceux du programme.
            if !self.now.theme.starts_with(crate::themes::OWN_PREFIX) {
                u.set_string("Appearance", "Theme", &self.now.theme);
            }
        }
        if self.now.accent != self.original.accent {
            u.set_string("Appearance", "ObsRsAccent", &self.now.accent);
        }
        u.set_int("Appearance", "FontScale", self.now.font_scale);
        u.set_int("Appearance", "Density", self.checked_density());
    }

    fn set_theme(&mut self, id: String) {
        if id != self.now.theme {
            self.now.theme = id;
            self.applied = crate::themes::apply(&self.themes, &self.now.theme);
            self.preview = true;
        }
    }
}

/// Thèmes à montrer : ceux du programme, puis ceux d'OBS et de la personne
/// par nom. Un thème de base qui a des styles n'est pas montré lui-même.
fn cards(themes: &[Theme]) -> Vec<(String, String, Applied)> {
    let own = |t: &Theme| t.id.starts_with(crate::themes::OWN_PREFIX);
    let rank = |t: &Theme| match t.id.as_str() {
        "obs-rs.Nuit" => 0,
        "obs-rs.Ardoise" => 1,
        "obs-rs.Noir" => 2,
        "obs-rs.Braise" => 3,
        _ if own(t) => 4,
        crate::themes::DEFAULT_THEME => 5,
        _ => 6,
    };
    let mut v: Vec<&Theme> = themes
        .iter()
        .filter(|t| t.visible && !t.high_contrast)
        .filter(|t| !t.base || !themes.iter().any(|x| !x.base && x.parent == t.id))
        .collect();
    v.sort_by_key(|t| (rank(t), t.name.to_lowercase()));
    v.into_iter()
        .filter_map(|t| {
            let name = if t.id == crate::themes::DEFAULT_THEME { "Yami (OBS)".to_owned() } else { t.name.clone() };
            Some((t.id.clone(), name, crate::themes::apply(themes, &t.id)?))
        })
        .collect()
}

/// Cartes des thèmes : une petite fenêtre du programme à leurs couleurs.
fn theme_cards(ui: &mut egui::Ui, f: &mut AppearanceForm) {
    let size = egui::vec2(132.0, 96.0);
    let mut pick = None;
    let accent = f.now.accent.clone();
    let columns = ((ui.available_width() + 10.0) / (size.x + 10.0)).floor().max(1.0) as usize;
    ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
    egui::Grid::new("themes").num_columns(columns).spacing([10.0, 10.0]).show(ui, |ui| {
        for (i, (id, name, a)) in f.cards.iter().enumerate() {
            if i > 0 && i % columns == 0 {
                ui.end_row();
            }
            let on = *id == f.now.theme;
            let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("Thème {name}")));
            let h = fade(ui.ctx(), r.id.with("survol"), r.hovered(), HOVER_TIME);
            let mut colors = a.colors.clone();
            if let Some(c) = crate::themes::accent_colors(&accent, a.dark) {
                crate::themes::set_accent(&mut colors, c);
            }
            let c = |v: &str| VARS.iter().position(|x| *x == v).map_or(BORDER(), |i| colors[i]);
            let p = ui.painter();
            let edge = if on { ACCENT() } else { mix(BORDER(), ACCENT(), h) };
            p.rect(
                rect,
                8.0,
                c("bg_window"),
                Stroke::new(if on { 2.0 } else { 1.0 + h }, edge),
                egui::StrokeKind::Inside,
            );
            let o = rect.min;
            let part =
                |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(o + egui::vec2(x, y), egui::vec2(w, h));
            p.rect_filled(part(8.0, 8.0, 10.0, 56.0), 3.0, c("bg_base"));
            p.rect_filled(part(10.0, 11.0, 6.0, 6.0), 2.0, c("primary_light"));
            for i in 0..3 {
                p.rect_filled(part(10.0, 21.0 + 8.0 * i as f32, 6.0, 4.0), 2.0, c("border_color"));
            }
            p.rect_filled(part(22.0, 8.0, 102.0, 34.0), 3.0, c("bg_preview"));
            p.rect_filled(part(22.0, 46.0, 49.0, 18.0), 3.0, c("bg_base"));
            p.rect_filled(part(26.0, 50.0, 24.0, 3.0), 1.5, c("text"));
            p.rect_filled(part(26.0, 57.0, 34.0, 3.0), 1.5, c("text_muted"));
            p.rect_filled(part(75.0, 46.0, 49.0, 18.0), 3.0, c("primary"));
            p.rect_filled(part(85.0, 53.0, 29.0, 4.0), 2.0, if a.dark { egui::Color32::WHITE } else { c("text") });
            let g = egui::translate::untranslated(|| p.layout_no_wrap(name.clone(), text_font(12.0), c("text")));
            p.galley(egui::pos2(rect.left() + 10.0, rect.bottom() - 13.0 - g.size().y / 2.0), g, c("text"));
            if on {
                let k = egui::pos2(rect.right() - 16.0, rect.bottom() - 14.0);
                p.circle_filled(k, 8.0, c("primary_light"));
                let font = egui::FontId::proportional(10.0);
                p.text(k, egui::Align2::CENTER_CENTER, egui_phosphor::regular::CHECK, font, c("text"));
            }
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                pick = Some(id.clone());
            }
        }
    });
    if let Some(id) = pick {
        f.set_theme(id);
    }
}

/// Pastilles des couleurs d'accent, précédées de celle du thème.
fn accent_row(ui: &mut egui::Ui, f: &mut AppearanceForm) {
    let dark = f.applied.as_ref().is_none_or(|a| a.dark);
    let own = VARS.iter().position(|x| *x == "primary_light").and_then(|i| f.applied.as_ref()?.colors.get(i).copied());
    let mut list = vec![("", "Celle du thème", own.unwrap_or_else(ACCENT))];
    for (id, name, _) in crate::themes::ACCENTS {
        if let Some(c) = crate::themes::accent_colors(id, dark) {
            list.push((id, name, c[1]));
        }
    }
    let mut pick = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (id, name, color) in list {
            let on = f.now.accent == id;
            let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("Couleur {name}")));
            let h = fade(ui.ctx(), r.id.with("survol"), r.hovered(), HOVER_TIME);
            let p = ui.painter();
            p.circle_filled(rect.center(), 10.0 + 2.0 * h, color);
            if on || h > 0.0 {
                let ring = if on { TITLE() } else { color.gamma_multiply(h) };
                p.circle_stroke(rect.center(), 14.0, Stroke::new(2.0, ring));
            }
            if id.is_empty() {
                let font = egui::FontId::proportional(12.0);
                let g = egui_phosphor::regular::PALETTE;
                p.text(rect.center(), egui::Align2::CENTER_CENTER, g, font, egui::Color32::WHITE);
            }
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(name).clicked() {
                pick = Some(id.to_owned());
            }
        }
    });
    if let Some(id) = pick
        && id != f.now.accent
    {
        f.now.accent = id;
        f.preview = true;
    }
}

fn label(ui: &mut egui::Ui, text: &str, changed: bool) {
    ui.label(RichText::new(text).color(if changed { WARNING() } else { PARAGRAPH() }));
}

pub(crate) fn appearance_page(ui: &mut egui::Ui, f: &mut AppearanceForm) {
    group(ui, "Thème", |ui| theme_cards(ui, f));
    ui.add_space(12.0);
    group(ui, "Général", |ui| {
        egui::Grid::new("apparence").num_columns(2).spacing([16.0, 10.0]).min_col_width(140.0).show(ui, |ui| {
            label(ui, "Couleur", f.now.accent != f.original.accent);
            accent_row(ui, f);
            ui.end_row();

            let uses_font = f.applied.as_ref().is_none_or(|a| a.uses_font_scale);
            let uses_density = f.applied.as_ref().is_none_or(|a| a.uses_density);

            label(ui, "Taille de la police", f.now.font_scale != f.original.font_scale);
            ui.add_enabled_ui(uses_font, |ui| {
                ui.horizontal(|ui| {
                    // `appearanceFontScale` : 8 à 12, graduations.
                    let mut v = f.now.font_scale.clamp(8, 12);
                    let r = ui.add(egui::Slider::new(&mut v, 8..=12).show_value(false).step_by(1.0));
                    r.widget_info(|| egui::WidgetInfo::slider(true, v as f64, "Taille de la police"));
                    if r.changed() {
                        f.now.font_scale = v;
                    }
                    ui.label(RichText::new(v.to_string()).color(PARAGRAPH()));
                });
            });
            ui.end_row();

            let original_density =
                if DENSITIES.iter().any(|(id, _)| *id == f.original.density) { f.original.density } else { -4 };
            label(ui, "Densité", f.checked_density() != original_density);
            ui.add_enabled_ui(uses_density, |ui| {
                ui.horizontal(|ui| {
                    let checked = f.checked_density();
                    for (id, name) in DENSITIES {
                        let on = checked == id;
                        let b = egui::Button::new(RichText::new(name).color(if on { TITLE() } else { PARAGRAPH() }))
                            .fill(if on { PRIMARY() } else { BUTTON_BG() })
                            .stroke(Stroke::new(1.0, if on { ACCENT() } else { BUTTON_BG() }))
                            .selected(on)
                            .min_size(egui::vec2(96.0, 0.0));
                        let r = ui.add(b);
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
                        if r.clicked() {
                            f.now.density = id;
                        }
                    }
                });
            });
            ui.end_row();

            // `updateAppearanceControls`.
            if !uses_font || !uses_density {
                ui.label("");
                ui.label(
                    RichText::new("Certaines options d'apparence ne sont pas disponibles pour ce style.")
                        .color(WARNING()),
                );
                ui.end_row();
            }
        });
    });
}
