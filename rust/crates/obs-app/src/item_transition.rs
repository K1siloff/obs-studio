//! « Transition à l'affichage » et « Transition de masquage » d'un élément
//! (`CreateVisibilityTransitionMenu`, `PasteShowHideTransition`) : aucune
//! ou l'un des types d'OBS, durée, copier, coller. Rangées dans l'élément
//! comme OBS (`show_transition`, `hide_transition`). Ce logiciel n'a pas
//! encore de moteur de rendu pour les jouer dans l'aperçu.

use crate::App;
use crate::edit::{Clip, Cmd};
use crate::props::{Edit, ViewState, apply as apply_edit, build, view};
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_data::Data;
use obs_scene::{ItemTransition, SceneItem, TransitionRef};

/// Types de transitions d'obs-transitions, dans l'ordre où OBS les
/// enregistre (`obs_enum_transition_types`), puis celles des greffons
/// réécrits ici (obs-shaderfilter, Move).
pub const TYPES: [(&str, &str); 9] = [
    ("cut_transition", "Coupure"),
    ("fade_transition", "Fondu"),
    ("swipe_transition", "Balayage"),
    ("slide_transition", "Glissement"),
    ("obs_stinger_transition", "Stinger"),
    ("fade_to_color_transition", "Fondu vers couleur"),
    ("wipe_transition", "Balayage Luma"),
    (crate::shader_filter::TRANSITION_ID, crate::shader_filter::NAME),
    (crate::move_transition::ID, crate::move_transition::NAME),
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
        if cur.is_some_and(crate::props_transitions::configurable) {
            ui.separator();
            if ui.button("Propriétés").clicked() {
                *cmd = Some(Cmd::TransitionProps { scene: scene.to_owned(), id: item.id, show });
                ui.close();
            }
        }
    });
}

/// Fenêtre « Propriétés » de la transition d'un élément
/// (`CreatePropertiesWindow` sur la transition privée).
pub(crate) struct TransProps {
    pub scene: String,
    pub id: i64,
    pub show: bool,
    label: String,
    title: String,
    changed: bool,
    view: ViewState,
    preview: crate::transitions_dock::TransPreview,
}

impl App {
    /// Ouvre les propriétés d'une transition d'élément réglable.
    pub(crate) fn open_transition_props(&mut self, scene: String, id: i64, show: bool) {
        let Some((item, _)) = self.item_at(&scene, id) else { return };
        let t = if show { &item.show_transition } else { &item.hide_transition };
        let Some(r) = t.transition.as_ref().filter(|r| crate::props_transitions::configurable(&r.id)) else { return };
        self.close_transition_props(false);
        let label = format!("Changement de propriété sur « {} »", r.name);
        if let Some(doc) = self.doc.as_mut() {
            doc.stick(Some(&label));
        }
        let title = format!("Propriétés pour « {} »", r.name);
        self.trans_props = Some(TransProps {
            scene,
            id,
            show,
            label,
            title,
            changed: false,
            view: ViewState::default(),
            preview: Default::default(),
        });
    }

    /// Ferme la fenêtre ; `revert` : Annuler, les changements sont repris.
    fn close_transition_props(&mut self, revert: bool) {
        let Some(w) = self.trans_props.take() else { return };
        if let Some(doc) = self.doc.as_mut() {
            if revert && w.changed && doc.drop_step(&w.label) {
                self.refresh();
            }
            if let Some(doc) = self.doc.as_mut() {
                doc.stick(None);
            }
        }
    }

    pub(crate) fn transition_props_window(&mut self, ctx: &egui::Context) {
        if let Some((scene, id, show)) = self.open_trans_props.take() {
            self.open_transition_props(scene, id, show);
        }
        let Some(w) = self.trans_props.as_ref() else { return };
        let (scene, id, show) = (w.scene.clone(), w.id, w.show);
        // L'élément ou sa transition a disparu : la fenêtre se ferme.
        let current = self.item_at(&scene, id).and_then(|(item, _)| {
            let t = if show { item.show_transition } else { item.hide_transition };
            t.transition.filter(|r| crate::props_transitions::configurable(&r.id))
        });
        let Some(r) = current else {
            self.close_transition_props(false);
            return;
        };
        let base = self.loaded.as_ref().map_or((1920, 1080), |l| (l.base.width, l.base.height));
        let built = build(&r.versioned_id, &r.settings, base);
        let canvas = obs_scene::Canvas::new(base.0, base.1);
        // `GetTransitionDuration` : la durée du dock.
        let ms = self.loaded.as_ref().map_or(300, |l| if l.transition_ms > 0 { l.transition_ms as u32 } else { 300 });
        let video = &mut self.video;
        let mut edits: Vec<(String, Edit)> = Vec::new();
        let mut defaults = false;
        let mut close = None;
        let mut open = true;
        let w = self.trans_props.as_mut().expect("fenêtre ouverte");
        crate::fenetre::Window::new(w.title.clone())
            .id(egui::Id::unique("proprietes-transition-element"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([560.0, 560.0])
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                App::transition_preview_ui(
                    ui,
                    video,
                    canvas,
                    ms,
                    &r.id,
                    &r.settings,
                    &mut w.preview,
                    "\u{0}apercu-transition-element",
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical().max_height((ui.available_height() - 48.0).max(80.0)).show(ui, |ui| {
                    if let Some((props, eff)) = &built {
                        view(ui, props, eff, &mut w.view, &mut edits);
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                egui::Sides::new().show(
                    ui,
                    |ui| {
                        if ui.button("Valeurs par défaut").clicked() {
                            defaults = true;
                        }
                    },
                    |ui| {
                        if ui.button("Annuler").clicked() {
                            close = Some(true);
                        }
                        if ui.add(egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY())).clicked() {
                            close = Some(false);
                        }
                    },
                );
            });
        let label = w.label.clone();
        if !edits.is_empty() || defaults {
            let changed = self.doc.as_mut().is_some_and(|doc| {
                doc.edit_item(&label, &scene, id, |i, _| {
                    let t = if show { &mut i.show_transition } else { &mut i.hide_transition };
                    if let Some(r) = t.transition.as_mut() {
                        if defaults {
                            r.settings = obs_data::Data::new();
                        }
                        for (k, e) in edits {
                            apply_edit(&mut r.settings, &k, e);
                        }
                    }
                })
            });
            if let Some(w) = self.trans_props.as_mut() {
                w.changed |= changed;
            }
            if changed {
                self.refresh();
            }
        }
        if !open {
            close = Some(false);
        }
        if let Some(revert) = close {
            self.close_transition_props(revert);
        }
    }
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
