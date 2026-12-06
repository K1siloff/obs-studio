//! Options du programme en mode studio (`CreateProgramOptions`,
//! `OBSBasic_StudioMode.cpp`, `OBSBasic_Transitions.cpp`) : bouton
//! Transition et son menu (Dupliquer la scène, Dupliquer les sources,
//! Échanger les scènes), transitions rapides (dont « Fondu au noir »),
//! barre en T ; puis `TransitionToScene` et `TransitionStopped`.

use crate::App;
use crate::theme::*;
use crate::video::{Dup, ProgSrc};
use eframe::egui::{self, Rect, RichText};
use egui_phosphor::regular as icon;
use obs_data::Data;
use std::collections::HashMap;
use std::rc::Rc;

/// `T_BAR_PRECISION`, `T_BAR_CLAMP`
const T_BAR_PRECISION: i32 = 1024;
const T_BAR_CLAMP: i32 = T_BAR_PRECISION / 10;

/// Une transition rapide (`QuickTransition`) : transition par son nom,
/// durée, identifiant, fondu au noir.
#[derive(Clone, Debug, PartialEq)]
pub struct QuickDef {
    pub id: i64,
    pub name: String,
    pub duration: i64,
    pub ftb: bool,
}

/// `CreateDefaultQuickTransitions` : Coupure, Fondu, Fondu au noir.
pub fn default_quick() -> Vec<QuickDef> {
    vec![
        QuickDef { id: 1, name: "Coupure".into(), duration: 300, ftb: false },
        QuickDef { id: 2, name: "Fondu".into(), duration: 300, ftb: false },
        QuickDef { id: 3, name: "Fondu".into(), duration: 300, ftb: true },
    ]
}

/// `LoadQuickTransitions` : celles dont la transition existe (une
/// collection qui n'en a pas n'en a aucune ; les trois par défaut ne
/// viennent qu'avec une collection neuve, `CreateDefaultScene`).
pub fn load_quick(data: &Data, names: &[String]) -> Vec<QuickDef> {
    data.get_array("quick_transitions")
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let id = d.get_int("id");
            let name = d.get_string("name");
            (id != 0 && names.iter().any(|n| n == name)).then(|| QuickDef {
                id,
                name: name.to_owned(),
                duration: d.get_int("duration"),
                ftb: d.get_bool("fade_to_black"),
            })
        })
        .collect()
}

/// `MakeQuickTransitionText` : nom (ou « Fondu au noir »), puis la durée
/// sauf pour une transition à durée fixe.
pub fn quick_text(q: &QuickDef, fixed: bool) -> String {
    let name = if q.ftb { "Fondu au noir".to_owned() } else { q.name.clone() };
    if fixed { name } else { format!("{name} ({}ms)", q.duration) }
}

/// `obs_transition_fixed` : coupure et stinger.
fn fixed(id: &str) -> bool {
    matches!(id, "cut_transition" | "obs_stinger_transition")
}

/// `ValidTBarTransition`
fn valid_tbar(id: &str) -> bool {
    !fixed(id)
}

/// Ce qu'un menu de transition rapide demande.
enum QuickAct {
    Trigger(i64),
    Remove(i64),
    /// Transition (nom) ou fondu au noir pour une transition rapide
    /// existante ou nouvelle (`None`).
    Set(Option<i64>, String, bool),
    Duration(i64, i64),
}

impl App {
    /// Options du mode studio `[BasicWindow]` de user.ini.
    pub(crate) fn read_studio_modes(&mut self) {
        let c = self
            .dir
            .as_ref()
            .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok());
        let b = |k: &str, def: bool| {
            c.as_ref()
                .map_or(def, |c| if c.has_user_value("BasicWindow", k) { c.get_bool("BasicWindow", k) } else { def })
        };
        self.dup_mode = b("SceneDuplicationMode", true);
        self.swap_mode = b("SwapScenesMode", true);
        self.edit_props_mode = b("EditPropertiesMode", false);
    }

    fn save_studio_modes(&mut self) {
        if !self.can_manage() {
            return;
        }
        let Some(dir) = self.dir.clone() else { return };
        let (d, s, e) = (self.dup_mode, self.swap_mode, self.edit_props_mode);
        let res = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Always).and_then(|mut c| {
            c.set_bool("BasicWindow", "SceneDuplicationMode", d);
            c.set_bool("BasicWindow", "SwapScenesMode", s);
            c.set_bool("BasicWindow", "EditPropertiesMode", e);
            c.save_safe("tmp", None)
        });
        if let Err(e) = res {
            self.notify(format!("user.ini non écrit : {e:?}"));
        }
    }

    /// Type et réglages d'une transition par son nom (Fondu s'il manque).
    fn transition_def(&self, name: &str) -> (String, Data) {
        let Ok(l) = &self.loaded else { return ("fade_transition".into(), Data::new()) };
        crate::scene_transition::definition(l, name)
            .or_else(|| crate::scene_transition::definition(l, "Fondu"))
            .unwrap_or_else(|| ("fade_transition".into(), Data::new()))
    }

    /// Transition forcée de la scène (`GetOverrideTransition`), sa durée et
    /// son nom.
    fn override_transition(&self, scene: &str) -> Option<((String, Data), i64, String)> {
        let l = self.loaded.as_ref().ok()?;
        let (src, _) = l.scene(scene)?;
        let forced = src.private_settings.get_string("transition");
        if forced.is_empty() {
            return None;
        }
        let def = crate::scene_transition::definition(l, forced)?;
        let p = &src.private_settings;
        let ms = if p.has_user_value("transition_duration") { p.get_int("transition_duration") } else { 300 };
        Some((def, ms, forced.to_owned()))
    }

    /// Ce que le programme va montrer : la scène, copiée en mode studio
    /// « Dupliquer la scène » (`obs_scene_duplicate`, avec les sources si
    /// « Dupliquer les sources »).
    fn prog_src(&self, scene: &str) -> Option<ProgSrc> {
        let l = self.loaded.as_ref().ok()?;
        let (src, sc) = l.scene(scene)?;
        let dup = (self.studio && self.dup_mode).then(|| {
            let sources = self.edit_props_mode.then(|| {
                sc.items
                    .iter()
                    .filter_map(|i| l.source(&i.source_uuid).map(|s| (i.source_uuid.clone(), s.clone())))
                    .collect::<HashMap<_, _>>()
            });
            Rc::new(Dup { scene: sc.clone(), sources })
        });
        Some(ProgSrc { uuid: src.uuid.clone(), dup })
    }

    /// Lance la transition du programme vers `to` (`None` : le noir), avec
    /// la transition rapide `quick` (nom, durée) ou celle forcée par la
    /// scène, sinon celle du dock.
    pub(crate) fn start_program_transition(&mut self, to: Option<String>, quick: Option<(String, i64)>) {
        let target = match &to {
            Some(n) => match self.prog_src(n) {
                Some(p) => Some(p),
                None => return,
            },
            None => None,
        };
        let (def, ms, name) = match quick {
            Some((name, ms)) => (self.transition_def(&name), ms, name),
            None => match to.as_deref().and_then(|n| self.override_transition(n)) {
                Some(o) => o,
                None => {
                    let (name, ms) = match &self.loaded {
                        Ok(l) => (l.transition.clone(), l.transition_ms),
                        Err(_) => (String::new(), 0),
                    };
                    let name = if name.is_empty() { "Fondu".to_owned() } else { name };
                    (self.transition_def(&name), if ms > 0 { ms } else { 300 }, name)
                }
            },
        };
        if let Some(v) = self.video.as_mut() {
            v.set_program(target, Some((&def.0, &def.1, ms.clamp(0, i64::from(u32::MAX)) as u32, &name)));
        }
    }

    /// `TransitionToScene` du mode studio vers `scene` ; `black` : fondu au
    /// noir (aller ou retour). Vrai si une transition part.
    pub(crate) fn studio_transition_to(&mut self, scene: String, quick: Option<(String, i64)>, black: bool) -> bool {
        // « If actively transitioning, block new transitions from starting »
        if self.video.as_ref().is_some_and(|v| v.program_transitioning()) {
            return false;
        }
        // Une scène du canevas vertical ne passe jamais au programme principal.
        if self.loaded.as_ref().is_ok_and(|l| l.canvas_of(&scene).is_some()) {
            return false;
        }
        if !self.tbar_active {
            self.last_program = self.program.clone();
        }
        if !black {
            if !self.dup_mode && self.last_program == scene {
                return false;
            }
            if self.swap_mode && !self.last_program.is_empty() && self.last_program != self.scene {
                self.swap_scene = Some(self.last_program.clone());
            }
        }
        let shown = self.video.as_ref().and_then(|v| v.program_shown().map(str::to_owned));
        let shown_name = shown
            .and_then(|u| {
                self.loaded.as_ref().ok()?.scenes.iter().find(|(s, _)| s.uuid == u).map(|(s, _)| s.name.clone())
            })
            .unwrap_or_else(|| self.program.clone());
        let to = if black {
            match self.ftb.take() {
                None => {
                    log::info!("User faded from scene '{shown_name}' to black");
                    self.ftb = Some(scene.clone());
                    self.program = scene.clone();
                    None
                }
                Some(prev) => {
                    log::info!("User faded from black to scene '{prev}'");
                    self.program = prev.clone();
                    Some(prev)
                }
            }
        } else {
            log::info!("User switched Program to scene '{scene}'");
            self.ftb = None;
            self.program = scene.clone();
            Some(scene)
        };
        if let Some(d) = self.doc.as_mut() {
            d.set_current(&self.scene, &self.program);
        }
        self.rebuild_strips();
        self.start_program_transition(to, quick);
        true
    }

    /// `TransitionStopped` : l'aperçu reprend l'ancienne scène du
    /// programme (« Échanger les scènes »).
    pub(crate) fn transition_stopped(&mut self) {
        let swap = self.swap_scene.take();
        if self.studio
            && self.swap_mode
            && let Some(s) = swap
            && self.loaded.as_ref().is_ok_and(|l| l.scene(&s).is_some())
        {
            self.pick_scene(s);
        }
    }

    /// `TriggerQuickTransition`
    pub(crate) fn trigger_quick(&mut self, id: i64) {
        if !self.studio {
            return;
        }
        let Some(q) = self.quick.iter().find(|q| q.id == id).cloned() else { return };
        let scene = self.scene.clone();
        self.studio_transition_to(scene, Some((q.name, q.duration)), q.ftb);
    }

    /// `TBarChanged`
    pub(crate) fn tbar_changed(&mut self, value: i32) {
        if !self.tbar_active {
            let scene = self.scene.clone();
            // Transition forcée, sinon celle du dock, sinon Fondu ; jamais
            // une coupure ni un stinger.
            let current = match &self.loaded {
                Ok(l) if !l.transition.is_empty() => l.transition.clone(),
                _ => "Fondu".to_owned(),
            };
            let over = self.override_transition(&scene).map(|o| o.0).filter(|d| valid_tbar(&d.0));
            let def = over.unwrap_or_else(|| {
                let d = self.transition_def(&current);
                if valid_tbar(&d.0) { d } else { self.transition_def("Fondu") }
            });
            if self.video.as_ref().is_some_and(|v| v.program_transitioning()) {
                return;
            }
            self.last_program = self.program.clone();
            if !self.dup_mode && self.last_program == scene {
                self.tbar_active = true;
                return;
            }
            if self.swap_mode && !self.last_program.is_empty() && self.last_program != self.scene {
                self.swap_scene = Some(self.last_program.clone());
            }
            log::info!("User started manual transition to scene '{scene}'");
            self.ftb = None;
            let target = self.prog_src(&scene);
            self.program = scene;
            if let Some(d) = self.doc.as_mut() {
                d.set_current(&self.scene, &self.program);
            }
            self.rebuild_strips();
            if let Some(v) = self.video.as_mut() {
                v.start_manual(target, &def.0, &def.1);
            }
            self.tbar_active = true;
        }
        let t = (value as f32 / T_BAR_PRECISION as f32).clamp(0.01, 0.99);
        if let Some(v) = self.video.as_mut() {
            v.set_manual_time(t);
        }
    }

    /// `TBarReleased` : près de la fin, la transition finit ; près du
    /// début, elle est annulée ; entre les deux, elle reste en l'état.
    pub(crate) fn tbar_released(&mut self) {
        let val = self.tbar;
        if (T_BAR_PRECISION - 1 - val) <= T_BAR_CLAMP {
            if let Some(v) = self.video.as_mut() {
                v.set_manual_time(1.0);
            }
            self.tbar = 0;
            self.tbar_active = false;
            log::info!("Manual transition to scene '{}' finished", self.program);
        } else if val <= T_BAR_CLAMP {
            if let Some(v) = self.video.as_mut() {
                v.set_manual_time(0.0);
            }
            self.tbar = 0;
            self.tbar_active = false;
            self.program = self.last_program.clone();
            if let Some(d) = self.doc.as_mut() {
                d.set_current(&self.scene, &self.program);
            }
            self.rebuild_strips();
            log::info!("Manual transition cancelled");
            // `obs_transition_set` émet `transition_stop`.
            self.transition_stopped();
        }
    }

    /// Enregistre les transitions rapides dans la collection
    /// (`SaveQuickTransitions`).
    pub(crate) fn save_quick(&mut self) {
        self.sync_quick_hotkeys();
        let list = self.quick.clone();
        let f = &self.frontend_hk;
        if let Some(d) = self.doc.as_mut() {
            d.set_quick_transitions(&list, |q| f.as_ref()?.quick_bindings(q));
        }
    }

    /// Raccourcis « Transition rapide : … » (`AddQuickTransitionHotkey`,
    /// `RemoveQuickTransitionHotkey`) ; touches lues dans la collection.
    pub(crate) fn sync_quick_hotkeys(&mut self) {
        let (Ok(l), Some(f)) = (&self.loaded, self.frontend_hk.as_mut()) else { return };
        let saved: Vec<obs_data::Data> = self
            .doc
            .as_ref()
            .and_then(|d| d.coll.data.get_array("quick_transitions"))
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        let list: Vec<(i64, String, Option<obs_data::DataArray>)> = self
            .quick
            .iter()
            .map(|q| {
                let fx = !q.ftb && crate::scene_transition::definition(l, &q.name).is_some_and(|d| fixed(&d.0));
                let keys = saved.iter().find(|d| d.get_int("id") == q.id).and_then(|d| d.get_array("hotkeys").cloned());
                (q.id, quick_text(q, fx), keys)
            })
            .collect();
        f.sync_quick(&list);
    }

    /// Menu d'une transition rapide ou du bouton « + »
    /// (`CreateTransitionMenu`).
    fn quick_menu(ui: &mut egui::Ui, names: &[String], q: Option<&QuickDef>, dur: &mut i64, acts: &mut Vec<QuickAct>) {
        let id = q.map(|q| q.id);
        if let Some(q) = q {
            if ui.button("Supprimer").clicked() {
                acts.push(QuickAct::Remove(q.id));
                ui.close();
            }
            ui.separator();
        }
        if ui.button("Fondu au noir").clicked() {
            acts.push(QuickAct::Set(id, "Fondu".into(), true));
            ui.close();
        }
        for n in names {
            if ui.button(n).clicked() {
                acts.push(QuickAct::Set(id, n.clone(), false));
                ui.close();
            }
        }
        ui.separator();
        let r = ui.add(egui::DragValue::new(dur).range(50..=20000).speed(50.0).suffix(" ms"));
        if r.changed()
            && let Some(id) = id
        {
            acts.push(QuickAct::Duration(id, *dur));
        }
    }

    /// Le panneau entre l'aperçu et le programme.
    pub(crate) fn program_options(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let names = self.loaded.as_ref().map(crate::scene_transition::names).unwrap_or_default();
        let fixed_of = |name: &str| -> bool {
            match &self.loaded {
                Ok(l) => crate::scene_transition::definition(l, name).is_some_and(|d| fixed(&d.0)),
                Err(_) => false,
            }
        };
        let texts: Vec<(i64, String)> =
            self.quick.iter().map(|q| (q.id, quick_text(q, !q.ftb && fixed_of(&q.name)))).collect();
        let mut acts: Vec<QuickAct> = Vec::new();
        let mut transition = false;
        let mut modes_changed = false;
        let mut tbar = self.tbar;
        let (mut tbar_changed, mut tbar_released) = (false, false);
        let mut ui = ui.new_child(
            egui::UiBuilder::new().max_rect(rect.shrink(4.0)).layout(egui::Layout::top_down(egui::Align::Center)),
        );
        let ui = &mut ui;
        ui.spacing_mut().item_spacing.y = 4.0;
        let w = ui.available_width();
        ui.horizontal(|ui| {
            let b = egui::Button::new(RichText::new(format!("{}  Transition", icon::ARROW_FAT_RIGHT)).color(TITLE()))
                .fill(ACCENT().linear_multiply(0.85));
            if ui
                .add_sized(egui::vec2((w - 30.0).max(40.0), 28.0), b)
                .on_hover_text("L'aperçu passe au programme")
                .clicked()
            {
                transition = true;
            }
            ui.menu_button(icon::DOTS_THREE_VERTICAL, |ui| {
                ui.set_min_width(320.0);
                if ui.checkbox(&mut self.dup_mode, "Dupliquer la scène").on_hover_text(
                    "Lors de l'édition d'une même scène, permet la modification des transitions et de la visibilité \
                     des sources sans modifier la sortie.",
                ).changed()
                {
                    modes_changed = true;
                }
                let dup = self.dup_mode;
                if ui
                    .add_enabled(dup, egui::Checkbox::new(&mut self.edit_props_mode, "Dupliquer les sources"))
                    .on_hover_text(
                        "Lors de l'édition d'une même scène, permet la modification des propriétés des sources sans \
                         modifier la sortie. Ne peut être utilisé que si « Dupliquer la scène » est activé.",
                    )
                    .changed()
                {
                    modes_changed = true;
                }
                if ui
                    .checkbox(&mut self.swap_mode, "Échanger les scènes d'aperçu et de sortie après la transition")
                    .changed()
                {
                    modes_changed = true;
                }
            })
            .response
            .on_hover_text("Options des transitions du mode studio");
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Transitions rapides").small().color(PARAGRAPH()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut dur = 300;
                ui.menu_button(icon::PLUS, |ui| {
                    // Nouvelle : durée choisie dans le menu, 300 ms d'abord.
                    let id = egui::Id::unique("transition-rapide-duree");
                    dur = ui.data(|d| d.get_temp::<i64>(id)).unwrap_or(300);
                    App::quick_menu(ui, &names, None, &mut dur, &mut acts);
                    ui.data_mut(|d| d.insert_temp(id, dur));
                    if let Some(QuickAct::Set(None, n, ftb)) = acts.last() {
                        let (n, ftb) = (n.clone(), *ftb);
                        acts.pop();
                        acts.push(QuickAct::Set(None, format!("{n}\u{0}{dur}"), ftb));
                    }
                })
                .response
                .on_hover_text("Ajouter une transition rapide");
            });
        });
        for (id, text) in &texts {
            ui.horizontal(|ui| {
                if ui.add_sized(egui::vec2((w - 30.0).max(40.0), 24.0), egui::Button::new(text)).clicked() {
                    acts.push(QuickAct::Trigger(*id));
                }
                ui.menu_button(icon::CARET_DOWN, |ui| {
                    let q = self.quick.iter().find(|q| q.id == *id).cloned();
                    let mut dur = q.as_ref().map_or(300, |q| q.duration);
                    App::quick_menu(ui, &names, q.as_ref(), &mut dur, &mut acts);
                });
            });
        }
        ui.add_space(4.0);
        ui.spacing_mut().slider_width = w;
        let r = ui.add(egui::Slider::new(&mut tbar, 0..=T_BAR_PRECISION - 1).show_value(false));
        let r = r.on_hover_text("Barre en T : transition manuelle");
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Barre en T"));
        if r.changed() {
            tbar_changed = true;
        }
        // `sliderReleased` : seulement à la fin d'un glisser, comme Qt.
        if r.drag_stopped() {
            tbar_released = true;
        }

        if modes_changed {
            if !self.dup_mode {
                self.edit_props_mode = false;
            }
            self.save_studio_modes();
            // `toggleSceneDuplication` : le programme est repris tel quel.
            let program = self.program.clone();
            let target = self.prog_src(&program);
            if self.ftb.is_none()
                && let Some(v) = self.video.as_mut()
            {
                v.set_program(target, None);
            }
        }
        if transition {
            self.transition();
        }
        if tbar_changed {
            self.tbar = tbar;
            self.tbar_changed(tbar);
        }
        if tbar_released {
            self.tbar_released();
        }
        let mut save = false;
        for a in acts {
            match a {
                QuickAct::Trigger(id) => self.trigger_quick(id),
                QuickAct::Remove(id) => {
                    self.quick.retain(|q| q.id != id);
                    save = true;
                }
                QuickAct::Set(Some(id), name, ftb) => {
                    if let Some(q) = self.quick.iter_mut().find(|q| q.id == id) {
                        q.name = name;
                        q.ftb = ftb;
                    }
                    save = true;
                }
                QuickAct::Set(None, packed, ftb) => {
                    let (name, dur) = packed.split_once('\u{0}').unwrap_or((packed.as_str(), "300"));
                    let id = self.quick.iter().map(|q| q.id).max().unwrap_or(0) + 1;
                    self.quick.push(QuickDef { id, name: name.to_owned(), duration: dur.parse().unwrap_or(300), ftb });
                    save = true;
                }
                QuickAct::Duration(id, ms) => {
                    if let Some(q) = self.quick.iter_mut().find(|q| q.id == id) {
                        q.duration = ms;
                    }
                    save = true;
                }
            }
        }
        if save {
            self.save_quick();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_rapides_comme_obs() {
        let names = vec!["Coupure".to_owned(), "Fondu".to_owned()];
        // Rien d'enregistré : aucune (`LoadQuickTransitions`).
        assert!(load_quick(&Data::new(), &names).is_empty());
        let q = default_quick();
        assert_eq!(quick_text(&q[0], true), "Coupure");
        assert_eq!(quick_text(&q[1], false), "Fondu (300ms)");
        assert_eq!(quick_text(&q[2], false), "Fondu au noir (300ms)");
        // Une transition disparue est oubliée.
        let d = Data::from_json(
            r#"{"quick_transitions":[{"name":"Fondu","duration":800,"id":4,"fade_to_black":false,"hotkeys":[]},
                {"name":"Absente","duration":300,"id":5,"fade_to_black":false}]}"#,
        )
        .unwrap();
        assert_eq!(load_quick(&d, &names), vec![QuickDef { id: 4, name: "Fondu".into(), duration: 800, ftb: false }]);
    }
}
