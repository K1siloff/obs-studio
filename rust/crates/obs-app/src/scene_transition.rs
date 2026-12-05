//! Clic droit d'une scène : « Forcer une transition »
//! (`CreatePerSceneTransitionMenu`) et « Afficher dans la multivue ». OBS
//! range les deux dans les `private_settings` de la scène (`transition`,
//! `transition_duration`, `show_in_multiview`) sans étape d'annulation.

use crate::edit::Cmd;
use crate::model::Loaded;
use eframe::egui;
use egui_phosphor::regular as icon;
use obs_scene::Source;

/// Transitions proposées : les deux qu'OBS crée toujours, puis celles de
/// la collection.
pub fn names(l: &Loaded) -> Vec<String> {
    // `InitDefaultTransitions` : Coupure puis Fondu (ordre d'enregistrement
    // d'obs-transitions), puis celles de la collection.
    let mut names = vec!["Coupure".to_owned(), "Fondu".to_owned()];
    names.extend(l.transitions.iter().filter(|n| !names.contains(n)).cloned().collect::<Vec<_>>());
    names
}

/// Type et réglages de la transition `name` : Fondu et Coupure, toujours
/// là, puis celles de la collection (`LoadTransitions` : `name`, `id`,
/// `settings`).
pub fn definition(l: &Loaded, name: &str) -> Option<(String, obs_data::Data)> {
    if let Some(d) = l.transition_defs.iter().find(|(n, _, _)| n == name) {
        return Some((d.1.clone(), d.2.clone()));
    }
    match name {
        "Fondu" => Some(("fade_transition".into(), obs_data::Data::new())),
        "Coupure" => Some(("cut_transition".into(), obs_data::Data::new())),
        _ => None,
    }
}

/// Ce que le menu montre d'une scène.
pub struct SceneExtras {
    pub names: Vec<String>,
    /// Transition forcée (vide : aucune).
    pub transition: String,
    pub duration: i64,
    pub multiview: bool,
}

impl SceneExtras {
    pub fn of(scene: &Source, names: Vec<String>) -> Self {
        let p = &scene.private_settings;
        // `obs_data_set_default_int(data, "transition_duration", 300)` et
        // `obs_data_set_default_bool(data, "show_in_multiview", true)`.
        let duration = if p.has_user_value("transition_duration") { p.get_int("transition_duration") } else { 300 };
        let multiview = !p.has_user_value("show_in_multiview") || p.get_bool("show_in_multiview");
        Self { names, transition: p.get_string("transition").to_owned(), duration, multiview }
    }
}

pub fn menu(ui: &mut egui::Ui, uuid: &str, ex: &SceneExtras, cmd: &mut Option<Cmd>) {
    ui.menu_button(format!("{}  Forcer une transition", icon::FILM_SLATE), |ui| {
        ui.set_min_width(180.0);
        let set =
            |t: &str| Cmd::SceneTransition { uuid: uuid.to_owned(), transition: Some(t.to_owned()), duration: None };
        if ui.radio(ex.transition.is_empty(), "Aucune").clicked() {
            *cmd = Some(set(""));
            ui.close();
        }
        for n in &ex.names {
            if ui.radio(&ex.transition == n, n.as_str()).clicked() {
                *cmd = Some(set(n));
                ui.close();
            }
        }
        ui.separator();
        let mut ms = ex.duration.clamp(50, 20000);
        ui.horizontal(|ui| {
            ui.label("Durée");
            let r = ui.add(egui::DragValue::new(&mut ms).range(50..=20000).speed(10.0).suffix(" ms"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Durée de la transition forcée"));
            if r.changed() {
                *cmd = Some(Cmd::SceneTransition { uuid: uuid.to_owned(), transition: None, duration: Some(ms) });
            }
        });
    });
    let mut on = ex.multiview;
    if ui.checkbox(&mut on, "Afficher dans la multivue").clicked() {
        *cmd = Some(Cmd::ShowInMultiview { uuid: uuid.to_owned(), on });
        ui.close();
    }
}
