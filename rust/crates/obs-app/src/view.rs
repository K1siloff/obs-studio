//! Menu « Afficher » d'OBS : barres d'outils des docks, barre d'outils
//! Sources, icônes de source, barre d'état, toujours au premier plan,
//! interface plein écran. Les cases sont rangées dans [BasicWindow] de
//! user.ini, comme OBS (`ShowListboxToolbars`…).

use crate::App;
use eframe::egui;
use obs_config::{Config, OpenType};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewOptions {
    pub toolbars: bool,
    pub context_bar: bool,
    pub source_icons: bool,
    pub status_bar: bool,
    pub always_on_top: bool,
    /// Scènes en grille (`gridMode`).
    pub grid: bool,
    /// Aperçu activé (`PreviewEnabled`, clic droit > Activer l'aperçu).
    pub preview: bool,
    /// Mode performance, comme Streamlabs (`ObsRsPerformanceMode`) : plus
    /// aucun aperçu (éditeur, mode studio, vertical, vue multiple dans les
    /// docks) ; les sorties et les projecteurs continuent.
    pub performance: bool,
}

impl Default for ViewOptions {
    /// `InitGlobalConfigDefaults`
    fn default() -> Self {
        Self {
            toolbars: true,
            context_bar: true,
            source_icons: true,
            status_bar: true,
            always_on_top: false,
            grid: false,
            preview: true,
            performance: false,
        }
    }
}

const SECTION: &str = "BasicWindow";
const KEYS: [&str; 8] = [
    "ShowListboxToolbars",
    "ShowContextToolbars",
    "ShowSourceIcons",
    "ShowStatusBar",
    "AlwaysOnTop",
    "gridMode",
    "PreviewEnabled",
    "ObsRsPerformanceMode",
];

impl ViewOptions {
    fn get(&self, i: usize) -> bool {
        [
            self.toolbars,
            self.context_bar,
            self.source_icons,
            self.status_bar,
            self.always_on_top,
            self.grid,
            self.preview,
            self.performance,
        ][i]
    }

    fn get_mut(&mut self, i: usize) -> &mut bool {
        match i {
            0 => &mut self.toolbars,
            1 => &mut self.context_bar,
            2 => &mut self.source_icons,
            3 => &mut self.status_bar,
            4 => &mut self.always_on_top,
            5 => &mut self.grid,
            6 => &mut self.preview,
            _ => &mut self.performance,
        }
    }

    pub fn from_config(c: &Config) -> Self {
        let mut v = Self::default();
        for (i, k) in KEYS.iter().enumerate() {
            if c.get_string(SECTION, k).is_some() {
                *v.get_mut(i) = c.get_bool(SECTION, k);
            }
        }
        v
    }

    pub fn read(dir: Option<&Path>) -> Self {
        dir.and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok())
            .map_or_else(Self::default, |c| Self::from_config(&c))
    }

    /// Écrit les cases qui diffèrent de `before`.
    pub fn save(&self, before: &Self, c: &mut Config) {
        for (i, k) in KEYS.iter().enumerate() {
            if self.get(i) != before.get(i) {
                c.set_bool(SECTION, k, self.get(i));
            }
        }
    }
}

pub(crate) fn window_level(on_top: bool) -> egui::WindowLevel {
    if on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal }
}

impl App {
    /// Le menu « Afficher » d'OBS.
    pub(crate) fn view_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(260.0);
        let full = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
        let mut f = full;
        if ui.add(egui::Checkbox::new(&mut f, "Interface plein écran")).on_hover_text("F11").changed() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(f));
        }
        ui.separator();
        let before = self.view;
        let mut v = self.view;
        ui.menu_button("Mode d'affichage des scènes", |ui| {
            ui.radio_value(&mut v.grid, false, "Liste");
            ui.radio_value(&mut v.grid, true, "Grille");
        });
        ui.checkbox(&mut v.toolbars, "Barres d'outils des Docks");
        ui.checkbox(&mut v.context_bar, "Barre d'outils Sources");
        ui.checkbox(&mut v.source_icons, "Icônes de source");
        ui.checkbox(&mut v.status_bar, "Barre d'état");
        ui.separator();
        ui.checkbox(&mut v.performance, "Mode performance")
            .on_hover_text("Coupe tous les aperçus pour soulager la carte graphique ; les sorties continuent");
        if ui.button("Tableau de bord").clicked() {
            self.page = crate::Page::Dashboard;
        }
        if ui.button("Statistiques").clicked() {
            self.page = crate::Page::Stats;
        }
        ui.separator();
        let mut cmd = None;
        crate::projector::projector_menu(ui, "Ouvrir la Vue Multiple", crate::projector::ProjKind::Multiview, &mut cmd);
        if let Some(c) = cmd {
            self.run(c);
        }
        ui.separator();
        ui.checkbox(&mut v.always_on_top, "Toujours au premier plan");
        if v != before {
            self.set_view(v);
        }
    }

    /// Applique et range les options d'affichage.
    pub(crate) fn set_view(&mut self, v: ViewOptions) {
        let before = self.view;
        self.view = v;
        if v.always_on_top != before.always_on_top {
            self.egui_ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(window_level(v.always_on_top)));
        }
        // OBS ouvert réécrirait user.ini en se fermant : le choix vaut pour
        // cette session seulement.
        if !self.can_manage() {
            return;
        }
        let Some(dir) = self.dir.clone() else { return };
        let res = Config::open(dir.join("user.ini"), OpenType::Always).and_then(|mut c| {
            v.save(&before, &mut c);
            c.save_safe("tmp", None)
        });
        if let Err(e) = res {
            self.notify(format!("user.ini non écrit : {e:?}"));
        }
    }

    /// F11 : interface plein écran (`actionFullscreenInterface`).
    pub(crate) fn view_shortcuts(&mut self, ctx: &egui::Context) {
        // Un champ de raccourci qui écoute garde F11 pour lui.
        if self.settings.as_ref().is_some_and(|s| s.hotkeys.listening.is_some()) {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F11)) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lu_et_ecrit_comme_obs() {
        let c = Config::parse("[BasicWindow]\nShowStatusBar=false\nAlwaysOnTop=true\n");
        let v = ViewOptions::from_config(&c);
        assert_eq!(v, ViewOptions { status_bar: false, always_on_top: true, ..ViewOptions::default() });
        let mut out = Config::parse("");
        let w = ViewOptions { source_icons: false, ..v };
        w.save(&v, &mut out);
        assert!(!out.get_bool(SECTION, "ShowSourceIcons"));
        assert_eq!(out.get_string(SECTION, "ShowStatusBar"), None);
    }
}
