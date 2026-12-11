//! Commutateur de scène automatique (`auto-scene-switcher.cpp` des outils
//! d'OBS) : selon le titre de la fenêtre active, une scène est choisie.
//!
//! Comme OBS : titre identique d'abord, puis expression régulière qui couvre
//! tout le titre (`regex_match`) ; sinon, si coché, la scène « Passer à : ».
//! Vérification toutes les `interval` ms (300 par défaut, 50 à 20 000), et
//! seulement quand le titre a changé ; les fenêtres de ce programme
//! comptent comme un titre vide. Réglages rangés dans la collection, sous
//! `modules` > `auto-scene-switcher` (`scene`, `window_title`,
//! `non_matching_scene`, `switch_if_not_matching`, `interval`, `active`),
//! les mêmes qu'OBS lit et écrit. Les scènes sont suivies par leur
//! identifiant : renommées, elles restent liées ; supprimées, leurs
//! règles disparaissent à l'enregistrement (`Prune`).

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_data::{Data, DataArray};
use std::time::{Duration, Instant};

pub const DEFAULT_INTERVAL: i64 = 300;
pub const MODULE: &str = "auto-scene-switcher";

/// Une règle : scène (identifiant) et titre ou expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Switch {
    pub scene: String,
    pub window: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub switches: Vec<Switch>,
    /// Identifiant de la scène « Passer à : », vide sinon.
    pub non_matching: String,
    pub switch_if_not: bool,
    pub interval: i64,
    pub active: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            switches: Vec::new(),
            non_matching: String::new(),
            switch_if_not: false,
            interval: DEFAULT_INTERVAL,
            active: false,
        }
    }
}

/// `regex_match` : l'expression couvre tout le titre.
pub fn full_regex(pat: &str) -> Option<regex::Regex> {
    regex::Regex::new(&format!("^(?:{pat})$")).ok()
}

impl Settings {
    /// `SaveSceneSwitcher` (lecture) ; `uuid_of` : nom de scène vers
    /// identifiant.
    pub fn load(modules: Option<&Data>, uuid_of: impl Fn(&str) -> Option<String>) -> Self {
        let Some(obj) = modules.and_then(|m| m.get_obj(MODULE)) else { return Self::default() };
        let switches = obj
            .get_array("switches")
            .map(|a| {
                a.iter()
                    .filter_map(|d| {
                        Some(Switch {
                            scene: uuid_of(d.get_string("scene"))?,
                            window: d.get_string("window_title").to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let interval = if obj.has_user_value("interval") { obj.get_int("interval") } else { DEFAULT_INTERVAL };
        Self {
            switches,
            non_matching: uuid_of(obj.get_string("non_matching_scene")).unwrap_or_default(),
            switch_if_not: obj.get_bool("switch_if_not_matching"),
            interval,
            active: obj.get_bool("active"),
        }
    }

    /// `SaveSceneSwitcher` (écriture), après `Prune` ; `name_of` :
    /// identifiant vers nom actuel.
    pub fn to_data(&self, name_of: impl Fn(&str) -> Option<String>) -> Data {
        let mut obj = Data::new();
        let mut a = DataArray::new();
        for s in &self.switches {
            if let Some(n) = name_of(&s.scene) {
                let mut d = Data::new();
                d.set_string("scene", &n);
                d.set_string("window_title", &s.window);
                a.push(d);
            }
        }
        let non = name_of(&self.non_matching);
        obj.set_int("interval", self.interval);
        obj.set_string("non_matching_scene", non.as_deref().unwrap_or(""));
        obj.set_bool("switch_if_not_matching", self.switch_if_not && non.is_some());
        obj.set_bool("active", self.active);
        obj.set_array("switches", a);
        obj
    }

    /// `SwitcherData::Thread` : scène voulue pour ce titre.
    pub fn decide(&self, title: &str) -> Option<&str> {
        if let Some(s) = self.switches.iter().find(|s| s.window == title) {
            return Some(&s.scene);
        }
        if let Some(s) = self.switches.iter().find(|s| full_regex(&s.window).is_some_and(|re| re.is_match(title))) {
            return Some(&s.scene);
        }
        (self.switch_if_not && !self.non_matching.is_empty()).then_some(self.non_matching.as_str())
    }
}

/// État du commutateur dans l'application.
#[derive(Debug, Default)]
pub struct Switcher {
    pub settings: Settings,
    last_title: Option<String>,
    next: Option<Instant>,
}

/// Le dialogue (`SceneSwitcher`).
#[derive(Clone, Debug, Default)]
pub struct Dialog {
    pub window: String,
    /// Identifiant de la scène choisie.
    pub scene: String,
    pub selected: Option<usize>,
    pub windows: Vec<String>,
    pub invalid_regex: bool,
}

/// `MakeSwitchName`
pub fn switch_name(scene: &str, window: &str) -> String {
    format!("[{scene}]: {window}")
}

impl App {
    fn scene_uuid(&self, name: &str) -> Option<String> {
        self.loaded.as_ref().ok()?.scene(name).map(|(s, _)| s.uuid.clone())
    }

    fn scene_name(&self, uuid: &str) -> Option<String> {
        let l = self.loaded.as_ref().ok()?;
        l.scenes.iter().find(|(s, _)| s.uuid == uuid).map(|(s, _)| s.name.clone())
    }

    /// Chargement de la collection (`OBS_FRONTEND_EVENT_SCENE_COLLECTION…`).
    pub(crate) fn load_scene_switcher(&mut self) {
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned());
        let settings = Settings::load(modules.as_ref(), |n| self.scene_uuid(n));
        self.switcher = Switcher { settings, last_title: None, next: None };
    }

    /// `obs_frontend_save` : réglages rangés dans la collection.
    pub(crate) fn save_scene_switcher(&mut self) {
        let data = self.switcher.settings.to_data(|u| self.scene_name(u));
        // `Prune`
        let exists: Vec<String> =
            self.loaded.as_ref().map(|l| l.scenes.iter().map(|(s, _)| s.uuid.clone()).collect()).unwrap_or_default();
        let s = &mut self.switcher.settings;
        s.switches.retain(|x| exists.contains(&x.scene));
        if !exists.contains(&s.non_matching) {
            s.non_matching.clear();
            s.switch_if_not = false;
        }
        if let Some(d) = self.doc.as_mut() {
            d.set_module(MODULE, data);
        }
    }

    /// À chaque image : la fenêtre active est regardée toutes les
    /// `interval` ms tant que le commutateur est actif.
    pub(crate) fn scene_switcher_tick(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.switcher.settings.active || self.test {
            return;
        }
        let every = Duration::from_millis(self.switcher.settings.interval.clamp(50, 20000) as u64);
        if self.switcher.next.is_some_and(|t| now < t) {
            ctx.request_repaint_after(self.switcher.next.unwrap_or(now) - now);
            return;
        }
        self.switcher.next = Some(now + every);
        ctx.request_repaint_after(every);
        let title = obs_platform::system::foreground_title();
        self.apply_window_title(&title);
    }

    /// Un titre de fenêtre active : la scène voulue est choisie s'il a
    /// changé depuis la dernière vérification.
    pub(crate) fn apply_window_title(&mut self, title: &str) {
        if self.switcher.last_title.as_deref() == Some(title) {
            return;
        }
        self.switcher.last_title = Some(title.to_owned());
        let Some(uuid) = self.switcher.settings.decide(title).map(str::to_owned) else { return };
        // `obs_frontend_set_current_scene` : l'aperçu en mode studio, le
        // programme sinon.
        if let Some(name) = self.scene_name(&uuid)
            && name != self.scene
        {
            log::info!("Automatic scene switcher: switched to scene '{name}'");
            self.pick_scene(name);
        }
    }

    pub(crate) fn open_scene_switcher(&mut self) {
        let first = self.loaded.as_ref().ok().and_then(|l| l.order.first().cloned()).unwrap_or_default();
        let scene = self.scene_uuid(&first).unwrap_or_default();
        self.switcher_dialog = Some(Dialog {
            scene,
            windows: if self.test { Vec::new() } else { obs_platform::system::top_window_titles() },
            ..Default::default()
        });
    }

    /// Fenêtre « Commutateur de scène automatique ».
    pub(crate) fn scene_switcher_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.switcher_dialog.take() else { return };
        let scenes: Vec<(String, String)> = self
            .loaded
            .as_ref()
            .map(|l| l.order.iter().filter_map(|n| l.scene(n).map(|(s, _)| (s.uuid.clone(), n.clone()))).collect())
            .unwrap_or_default();
        let name = |u: &str| scenes.iter().find(|(id, _)| id == u).map_or(String::new(), |(_, n)| n.clone());
        let mut open = true;
        let mut close = false;
        let mut s = self.switcher.settings.clone();
        crate::fenetre::Window::new("Commutateur de scène automatique")
            .open(&mut open)
            .collapsible(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for (i, sw) in s.switches.iter().enumerate() {
                        let r = ui.selectable_label(dlg.selected == Some(i), switch_name(&name(&sw.scene), &sw.window));
                        if r.clicked() {
                            // `on_switches_currentRowChanged`
                            dlg.selected = Some(i);
                            dlg.window = sw.window.clone();
                            dlg.scene = sw.scene.clone();
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let w = ui.add(egui::TextEdit::singleline(&mut dlg.window).desired_width(240.0).hint_text("Titre de la fenêtre"));
                    w.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Fenêtre"));
                    egui::ComboBox::from_id_salt("asw-fenetres").selected_text(icon::CARET_DOWN).width(28.0).show_ui(ui, |ui| {
                        for t in &dlg.windows {
                            if ui.selectable_label(dlg.window == *t, t).clicked() {
                                dlg.window = t.clone();
                            }
                        }
                    });
                    egui::ComboBox::from_id_salt("asw-scene").selected_text(name(&dlg.scene)).width(140.0).show_ui(ui, |ui| {
                        for (u, n) in &scenes {
                            ui.selectable_value(&mut dlg.scene, u.clone(), n);
                        }
                    });
                    if ui.button(icon::PLUS).on_hover_text("Ajouter").clicked() && !dlg.window.is_empty() {
                        // `on_add_clicked` : même fenêtre, règle mise à jour.
                        match s.switches.iter_mut().find(|x| x.window == dlg.window) {
                            Some(x) => x.scene = dlg.scene.clone(),
                            None if full_regex(&dlg.window).is_none() => dlg.invalid_regex = true,
                            None => s.switches.push(Switch { scene: dlg.scene.clone(), window: dlg.window.clone() }),
                        }
                    }
                    if ui.button(icon::MINUS).on_hover_text("Retirer").clicked()
                        && let Some(i) = dlg.selected.take()
                        && i < s.switches.len()
                    {
                        s.switches.remove(i);
                    }
                });
                if dlg.invalid_regex {
                    ui.label(
                        RichText::new(format!(
                            "{}  Expression régulière invalide : l'expression régulière que vous avez saisie est invalide.",
                            icon::WARNING
                        ))
                        .color(WARNING()),
                    );
                }
                ui.add_space(6.0);
                ui.label("Lorsqu'aucune fenêtre ne correspond :");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut s.switch_if_not, false, "Ne pas changer");
                    if ui.radio_value(&mut s.switch_if_not, true, "Passer à :").clicked() && s.non_matching.is_empty() {
                        s.non_matching = scenes.first().map(|(u, _)| u.clone()).unwrap_or_default();
                    }
                    egui::ComboBox::from_id_salt("asw-sinon").selected_text(name(&s.non_matching)).width(140.0).show_ui(ui, |ui| {
                        for (u, n) in &scenes {
                            ui.selectable_value(&mut s.non_matching, u.clone(), n);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Vérifier le titre de la fenêtre active toutes les :");
                    let r = ui.add(egui::DragValue::new(&mut s.interval).range(50..=20000).suffix(" ms"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Intervalle de vérification"));
                });
                ui.horizontal(|ui| {
                    ui.label("Le commutateur de scène est :");
                    let (state, color) = if s.active { ("Actif", METER_GREEN()) } else { ("Inactif", ICON()) };
                    ui.label(RichText::new(state).color(color).strong());
                    if ui.button(if s.active { "Arrêter" } else { "Démarrer" }).clicked() {
                        s.active = !s.active;
                    }
                });
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Fermer").clicked() {
                        close = true;
                    }
                });
            });
        if s.active != self.switcher.settings.active {
            // Démarré : la fenêtre active est regardée tout de suite.
            self.switcher.last_title = None;
            self.switcher.next = None;
        }
        if s != self.switcher.settings {
            self.switcher.settings = s;
        }
        if close || !open {
            // `finished` : `obs_frontend_save`.
            self.save_scene_switcher();
        } else {
            self.switcher_dialog = Some(dlg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uuid_of(n: &str) -> Option<String> {
        ["Jeu", "Pause", "Discussion"].contains(&n).then(|| format!("id-{n}"))
    }

    #[test]
    fn regles_comme_obs() {
        let s = Settings {
            switches: vec![
                Switch { scene: "id-Jeu".into(), window: ".*Minecraft.*".into() },
                Switch { scene: "id-Discussion".into(), window: "Discord".into() },
            ],
            non_matching: "id-Pause".into(),
            switch_if_not: true,
            interval: 500,
            active: true,
        };
        assert_eq!(s.decide("Discord"), Some("id-Discussion"));
        assert_eq!(s.decide("Minecraft 1.21"), Some("id-Jeu"));
        // `regex_match` : tout le titre, pas une partie.
        let only =
            Settings { switches: vec![Switch { scene: "id-Jeu".into(), window: "Mine".into() }], ..Default::default() };
        assert_eq!(only.decide("Minecraft"), None);
        assert_eq!(s.decide("Bloc-notes"), Some("id-Pause"));
        assert!(full_regex("[").is_none());

        // Aller-retour par les clés d'OBS.
        let name_of = |u: &str| u.strip_prefix("id-").map(str::to_owned);
        let d = s.to_data(name_of);
        assert_eq!(d.get_array("switches").unwrap().iter().next().unwrap().get_string("scene"), "Jeu");
        assert_eq!(d.get_string("non_matching_scene"), "Pause");
        let mut modules = Data::new();
        modules.set_obj(MODULE, d);
        assert_eq!(Settings::load(Some(&modules), uuid_of), s);
        // Rien de rangé : 300 ms, inactif.
        assert_eq!(Settings::load(None, uuid_of), Settings::default());
        assert_eq!(switch_name("Jeu", "Discord"), "[Jeu]: Discord");
    }
}
