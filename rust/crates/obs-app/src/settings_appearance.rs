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
}

impl AppearanceForm {
    pub fn load(themes: Vec<Theme>, u: &Config) -> Self {
        let original = Appearance::load(&themes, u);
        let applied = crate::themes::apply(&themes, &original.theme);
        Self { themes, now: original.clone(), original, applied, preview: false }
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
            u.set_string("Appearance", "Theme", &self.now.theme);
        }
        u.set_int("Appearance", "FontScale", self.now.font_scale);
        u.set_int("Appearance", "Density", self.checked_density());
    }

    fn theme(&self, id: &str) -> Option<&Theme> {
        self.themes.iter().find(|t| t.id == id)
    }

    /// Thème de base du thème choisi.
    fn base_id(&self) -> String {
        match self.theme(&self.now.theme) {
            Some(t) if !t.base => t.parent.clone(),
            _ => self.now.theme.clone(),
        }
    }

    /// `LoadThemeList` : styles du thème de base, triés par nom.
    fn variants(&self, base: &str) -> Vec<&Theme> {
        let mut v: Vec<&Theme> =
            self.themes.iter().filter(|t| t.visible && !t.high_contrast && !t.base && t.parent == base).collect();
        v.sort_by_key(|t| t.name.to_lowercase());
        v
    }

    /// `on_theme_activated` : le style déjà choisi s'il est de ce thème,
    /// sinon celui du même fichier que le thème de base, sinon le premier.
    fn pick_base(&mut self, base: &str) {
        let base_file = self.theme(base).map(|t| t.filename.clone());
        let variants = self.variants(base);
        let id = if variants.iter().any(|t| t.id == self.now.theme) {
            self.now.theme.clone()
        } else if let Some(t) = variants.iter().find(|t| Some(&t.filename) == base_file.as_ref()) {
            t.id.clone()
        } else if let Some(t) = variants.first() {
            t.id.clone()
        } else {
            base.to_owned()
        };
        self.set_theme(id);
    }

    fn set_theme(&mut self, id: String) {
        if id != self.now.theme {
            self.now.theme = id;
            self.applied = crate::themes::apply(&self.themes, &self.now.theme);
            self.preview = true;
        }
    }
}

fn label(ui: &mut egui::Ui, text: &str, changed: bool) {
    ui.label(RichText::new(text).color(if changed { WARNING() } else { PARAGRAPH() }));
}

pub(crate) fn appearance_page(ui: &mut egui::Ui, f: &mut AppearanceForm) {
    group(ui, "Général", |ui| {
        egui::Grid::new("apparence").num_columns(2).spacing([16.0, 10.0]).min_col_width(140.0).show(ui, |ui| {
            let base = f.base_id();
            let original_base = match f.theme(&f.original.theme) {
                Some(t) if !t.base => t.parent.clone(),
                _ => f.original.theme.clone(),
            };
            // Thèmes de base visibles (System ne l'est pas), plus celui en
            // cours s'il ne l'est pas (`InitAppearancePage`).
            let bases: Vec<(String, String)> = f
                .themes
                .iter()
                .filter(|t| t.base && (t.visible || t.id == base))
                .map(|t| (t.id.clone(), t.name.clone()))
                .collect();
            label(ui, "Thème", base != original_base);
            let shown = bases.iter().find(|(id, _)| *id == base).map_or(String::new(), |(_, n)| n.clone());
            let mut pick = None;
            let r = egui::ComboBox::from_id_salt("theme-de-base").selected_text(shown).width(260.0).show_ui(ui, |ui| {
                for (id, name) in &bases {
                    if ui.selectable_label(*id == base, name).clicked() && *id != base {
                        pick = Some(id.clone());
                    }
                }
            });
            r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Thème"));
            if let Some(id) = pick {
                f.pick_base(&id);
            }
            ui.end_row();

            let base = f.base_id();
            let variants: Vec<(String, String)> =
                f.variants(&base).into_iter().map(|t| (t.id.clone(), t.name.clone())).collect();
            label(ui, "Style", f.now.theme != f.original.theme);
            let current = variants.iter().find(|(id, _)| *id == f.now.theme).map(|(_, n)| n.clone());
            let mut pick = None;
            ui.add_enabled_ui(!variants.is_empty(), |ui| {
                let text = match &current {
                    Some(n) => RichText::new(n.clone()),
                    None => RichText::new("Aucun style disponible").color(ICON()),
                };
                let r =
                    egui::ComboBox::from_id_salt("style-de-theme").selected_text(text).width(260.0).show_ui(ui, |ui| {
                        for (id, name) in &variants {
                            if ui.selectable_label(*id == f.now.theme, name).clicked() && *id != f.now.theme {
                                pick = Some(id.clone());
                            }
                        }
                    });
                r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Style"));
            });
            if let Some(id) = pick {
                f.set_theme(id);
            }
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
