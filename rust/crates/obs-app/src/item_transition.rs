//! « Transition à l'affichage » et « Transition de masquage » d'un élément
//! (`CreateVisibilityTransitionMenu`, `PasteShowHideTransition`) : aucune
//! ou l'un des types d'OBS, durée, copier, coller. Rangées dans l'élément
//! comme OBS (`show_transition`, `hide_transition`). Ce logiciel n'a pas
//! encore de moteur de rendu pour les jouer dans l'aperçu.

use crate::edit::{Clip, Cmd};
use eframe::egui;
use egui_phosphor::regular as icon;
use obs_data::Data;
use obs_scene::{ItemTransition, SceneItem, TransitionRef};

/// Types de transitions d'obs-transitions, dans l'ordre où OBS les
/// enregistre (`obs_enum_transition_types`).
pub const TYPES: [(&str, &str); 7] = [
    ("cut_transition", "Coupure"),
    ("fade_transition", "Fondu"),
    ("swipe_transition", "Balayage"),
    ("slide_transition", "Glissement"),
    ("obs_stinger_transition", "Stinger"),
    ("fade_to_color_transition", "Fondu vers couleur"),
    ("wipe_transition", "Balayage Luma"),
];

/// Ce qu'un choix du menu change.
#[derive(Clone, Debug, PartialEq)]
pub enum TransOp {
    /// Aucune (`None`) ou un type.
    Set(Option<&'static str>),
    /// Durée en millisecondes (sans étape d'annulation, comme OBS).
    Duration(u32),
    /// Coller la transition copiée.
    Paste,
}

/// Durée de la transition de la scène comme OBS la charge
/// (`transition_duration`, 300 ms si absente ou nulle).
pub fn frontend_ms(ms: i64) -> u32 {
    if ms == 0 { 300 } else { ms.clamp(0, i64::from(u32::MAX)) as u32 }
}

fn label(show: bool) -> &'static str {
    if show { "Transition à l'affichage" } else { "Transition de masquage" }
}

/// Ligne d'annulation d'OBS (`Undo.ShowTransition`, `Undo.HideTransition`).
pub fn undo_label(show: bool, name: &str) -> String {
    if show { format!("Afficher la transition pour '{name}'") } else { format!("Cacher la transition pour '{name}'") }
}

/// Applique un choix. `source` : nom de la source de l'élément ;
/// `default_ms` : durée de la transition de la scène
/// (`obs_frontend_get_transition_duration`) ; `copied` : pour Coller.
pub fn apply(
    t: &mut ItemTransition,
    op: &TransOp,
    show: bool,
    source: &str,
    default_ms: u32,
    copied: Option<&ItemTransition>,
) {
    match op {
        TransOp::Set(None) => {
            t.transition = None;
            t.duration = 0;
        }
        TransOp::Set(Some(id)) => {
            // Même type : rien ne change (OBS ouvre ses propriétés).
            if t.transition.as_ref().is_some_and(|r| r.id == *id) {
                return;
            }
            t.transition = Some(TransitionRef {
                id: (*id).to_owned(),
                versioned_id: (*id).to_owned(),
                name: format!("{source} {}", label(show)),
                settings: Data::new(),
            });
            if t.duration == 0 {
                t.duration = default_ms;
            }
        }
        TransOp::Duration(ms) => t.duration = *ms,
        TransOp::Paste => {
            // `obs_source_duplicate` garde le nom et les réglages.
            if let Some(c) = copied.filter(|c| c.transition.is_some()) {
                t.transition = c.transition.clone();
                t.duration = c.duration;
            }
        }
    }
}

/// Le sous-menu d'une des deux transitions.
pub fn transition_menu(
    ui: &mut egui::Ui,
    scene: &str,
    item: &SceneItem,
    show: bool,
    default_ms: u32,
    clip: &Clip,
    cmd: &mut Option<Cmd>,
) {
    let t = if show { &item.show_transition } else { &item.hide_transition };
    let glyph = if show { icon::SIGN_IN } else { icon::SIGN_OUT };
    ui.menu_button(format!("{glyph}  {}", label(show)), |ui| {
        ui.set_min_width(200.0);
        let op = |op| Cmd::ItemTransition { scene: scene.to_owned(), id: item.id, name: item.name.clone(), show, op };
        let cur = t.transition.as_ref().map(|r| r.id.as_str());
        if ui.radio(cur.is_none(), "Aucune").clicked() {
            *cmd = Some(op(TransOp::Set(None)));
            ui.close();
        }
        for (id, name) in TYPES {
            if ui.radio(cur == Some(id), name).clicked() {
                *cmd = Some(op(TransOp::Set(Some(id))));
                ui.close();
            }
        }
        ui.separator();
        // `curDuration <= 0` : la durée de la transition de la scène.
        let mut ms = if t.duration == 0 { default_ms } else { t.duration };
        ui.horizontal(|ui| {
            ui.label("Durée");
            let r = ui.add(egui::DragValue::new(&mut ms).range(50..=20000).speed(10.0).suffix(" ms"));
            let name = format!("Durée de la {}", label(show).to_lowercase());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, &name));
            if r.changed() {
                *cmd = Some(op(TransOp::Duration(ms)));
            }
        });
        ui.separator();
        if ui.add_enabled(cur.is_some(), egui::Button::new("Copier")).clicked() {
            *cmd = Some(Cmd::CopyTransition(t.clone()));
            ui.close();
        }
        if ui.add_enabled(clip.transition, egui::Button::new("Coller")).clicked() {
            *cmd = Some(op(TransOp::Paste));
            ui.close();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choix_comme_obs() {
        let mut t = ItemTransition::default();
        apply(&mut t, &TransOp::Set(Some("fade_transition")), true, "Fond", 300, None);
        let r = t.transition.clone().unwrap();
        assert_eq!((r.id.as_str(), r.versioned_id.as_str()), ("fade_transition", "fade_transition"));
        assert_eq!(r.name, "Fond Transition à l'affichage");
        assert_eq!(t.duration, 300);
        // Durée gardée en changeant de type.
        apply(&mut t, &TransOp::Duration(1200), true, "Fond", 300, None);
        apply(&mut t, &TransOp::Set(Some("swipe_transition")), true, "Fond", 300, None);
        assert_eq!(t.duration, 1200);
        let saved = t.to_data();
        assert_eq!(saved.get_string("id"), "swipe_transition");
        assert_eq!(saved.get_int("duration"), 1200);
        // Coller garde le nom de la copie.
        let mut hide = ItemTransition::default();
        apply(&mut hide, &TransOp::Paste, false, "Titre", 300, Some(&t));
        assert_eq!(hide.transition.as_ref().unwrap().name, "Fond Transition à l'affichage");
        apply(&mut t, &TransOp::Set(None), true, "Fond", 300, None);
        assert_eq!(t, ItemTransition::default());
    }
}
