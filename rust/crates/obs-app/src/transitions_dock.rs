//! Dock « Transitions de scène » d'OBS (`OBSBasic_Transitions.cpp`) : la
//! transition en cours et sa durée, les boutons Ajouter (types réglables
//! d'obs-transitions), Supprimer (`QueryRemoveSource`) et Propriétés
//! (Renommer, Propriétés), la fenêtre de propriétés avec son aperçu A/B
//! (`OBSBasicProperties` : « Prévisualiser la transition »).

use crate::App;
use crate::edit::Cmd;
use crate::props::{Edit, ViewState, apply as apply_edit, build, view};
use crate::theme::*;
use eframe::egui::{self, Margin, RichText};
use egui_phosphor::regular as icon;
use obs_data::Data;
use std::time::Instant;

/// Avertissement d'un nom refusé (`NoNameEntered`, `NameExists`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Warn {
    Empty,
    Exists,
}

impl Warn {
    fn texts(self) -> (&'static str, &'static str) {
        match self {
            Warn::Empty => ("Veuillez saisir un nom valide", "Vous ne pouvez pas utiliser de noms vides."),
            Warn::Exists => ("Ce nom existe déjà", "Ce nom est déjà utilisé."),
        }
    }
}

/// Bulle d'aide et nom accessible d'un bouton à icône.
trait Labeled {
    fn labeled(self, text: &str) -> Self;
}

impl Labeled for egui::Response {
    fn labeled(self, text: &str) -> Self {
        self.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, self.enabled(), text));
        self.on_hover_text(text)
    }
}

/// Question posée par le dock.
pub(crate) enum TrAsk {
    /// `NameDialog::AskForName` : nom d'une transition ajoutée (`add` : son
    /// type) ou renommée (`rename` : l'ancien nom).
    Name { add: Option<&'static str>, rename: Option<String>, text: String, warn: Option<Warn>, focus: bool },
    /// `QueryRemoveSource`
    Remove(String),
}

/// Aperçu d'une transition : scène affichée (A ou B), sens du prochain
/// essai et transition en cours (`previewTransitionClicked`).
#[derive(Default)]
pub(crate) struct TransPreview {
    shown_b: bool,
    /// `direction` d'OBS inversé : faux, le prochain essai va de A vers B.
    back: bool,
    running: Option<(Instant, u32)>,
    /// La transition vient de finir (`transition_stop`).
    ended: bool,
    /// Réglages de la dernière image : un changement remet l'aperçu sur A.
    settings: Option<Data>,
}

impl TransPreview {
    /// `previewTransitionClicked` : de A vers B, puis de B vers A.
    fn click(&mut self, ms: u32) {
        let forward = !self.back;
        self.shown_b = !forward;
        self.running = Some((Instant::now(), ms));
        self.back = forward;
    }

    /// Temps de la transition en cours ; finie, la scène d'arrivée reste.
    fn time(&mut self) -> Option<f32> {
        let (start, ms) = self.running?;
        let t = if ms == 0 { 1.0 } else { start.elapsed().as_secs_f32() / (ms as f32 / 1000.0) };
        if t >= 1.0 {
            self.shown_b = !self.shown_b;
            self.running = None;
            self.ended = true;
            return None;
        }
        Some(t)
    }

    /// Réglages modifiés : `obs_transition_set(sourceA)`, sens remis.
    fn follow(&mut self, settings: &Data) {
        if self.settings.as_ref() != Some(settings) {
            if self.settings.is_some() {
                self.shown_b = false;
                self.running = None;
                self.back = false;
            }
            self.settings = Some(settings.clone());
        }
    }
}

/// Fenêtre Propriétés d'une transition de la collection.
pub(crate) struct SceneTransProps {
    name: String,
    /// Réglages à l'ouverture, repris par Annuler.
    old: Data,
    preview: TransPreview,
    view: ViewState,
}

impl App {
    /// Aperçu A/B et bouton « Prévisualiser la transition », pour les
    /// propriétés d'une transition (de la collection ou d'un élément).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn transition_preview_ui(
        ui: &mut egui::Ui,
        video: &mut Option<crate::video::Video>,
        base: obs_scene::Canvas,
        ms: u32,
        id: &str,
        settings: &Data,
        p: &mut TransPreview,
        key: &str,
    ) {
        p.follow(settings);
        let t = p.time();
        let stinger = id == "obs_stinger_transition";
        if std::mem::take(&mut p.ended)
            && stinger
            && let Some(v) = video.as_mut()
        {
            v.preview_stinger_stop(key);
        }
        let width = ui.available_width();
        let height = (width * base.height as f32 / base.width.max(1) as f32).min(220.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        let shown = video.as_mut().and_then(|v| v.transition_preview(ui.ctx(), key, base, id, settings, p.shown_b, t));
        if let Some((tex, size)) = shown {
            crate::video::paint_fit(ui.painter(), tex, size, rect);
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Aperçu indisponible : pas de GPU",
                egui::FontId::proportional(13.0),
                PARAGRAPH(),
            );
        }
        ui.add_space(6.0);
        if ui.button(format!("{}  Prévisualiser la transition", icon::PLAY)).clicked() {
            // Durée fixe du stinger : sa vidéo plus 250 ms.
            let ms = match video.as_mut() {
                Some(v) if stinger => v.preview_stinger_start(key, settings),
                _ => ms,
            };
            p.click(ms);
        }
    }

    /// Transition en cours du dock (Fondu si aucune n'est enregistrée).
    fn current_transition_name(&self) -> String {
        match &self.loaded {
            Ok(l) if !l.transition.is_empty() => l.transition.clone(),
            _ => "Fondu".to_owned(),
        }
    }

    /// Dock « Transitions de scène ».
    pub(crate) fn transitions_dock(&mut self, ui: &mut egui::Ui) {
        let Ok(l) = &self.loaded else { return };
        let mut names = crate::scene_transition::names(l);
        let mut name = self.current_transition_name();
        if !names.contains(&name) {
            names.push(name.clone());
        }
        // Coupure et Fondu n'ont ni réglages, ni suppression.
        let configurable =
            l.transition_defs.iter().any(|(n, id, _)| *n == name && crate::props_transitions::configurable(id));
        let mut ms = if l.transition_ms > 0 { l.transition_ms } else { 300 };
        let (old_name, old_ms) = (name.clone(), ms);
        let editable = self.can_edit();
        let mut ask = None;
        let mut props = false;
        egui::Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(editable, |ui| {
                let combo = egui::ComboBox::from_id_salt("transition")
                    .width(ui.available_width())
                    .selected_text(&name)
                    .show_ui(ui, |ui| {
                        for n in &names {
                            ui.selectable_value(&mut name, n.clone(), n);
                        }
                    });
                combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Transition"));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    // Ajouter : les types réglables (`on_transitionAdd_clicked`).
                    ui.menu_button(icon::PLUS, |ui| {
                        for (id, label) in crate::item_transition::TYPES {
                            if !crate::props_transitions::configurable(id) {
                                continue;
                            }
                            if ui.button(label).clicked() {
                                ask = Some(TrAsk::Name {
                                    add: Some(id),
                                    rename: None,
                                    text: free_name(label, &names),
                                    warn: None,
                                    focus: true,
                                });
                                ui.close();
                            }
                        }
                    })
                    .response
                    .labeled("Ajouter une transition");
                    let remove = ui.add_enabled(configurable, egui::Button::new(icon::MINUS));
                    if remove.labeled("Supprimer la transition").clicked() {
                        ask = Some(TrAsk::Remove(name.clone()));
                    }
                    ui.add_enabled_ui(configurable, |ui| {
                        ui.menu_button(icon::GEAR_SIX, |ui| {
                            if ui.button("Renommer").clicked() {
                                ask = Some(TrAsk::Name {
                                    add: None,
                                    rename: Some(name.clone()),
                                    text: name.clone(),
                                    warn: None,
                                    focus: true,
                                });
                                ui.close();
                            }
                            if ui.button("Propriétés").clicked() {
                                props = true;
                                ui.close();
                            }
                        })
                        .response
                        .labeled("Propriétés de la transition");
                    });
                });
                ui.add_space(4.0);
                // Sur sa ligne, comme dans OBS : le bloc est souvent étroit.
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Durée").color(PARAGRAPH()));
                    let cut = name == "Coupure";
                    ui.add_enabled(!cut, egui::DragValue::new(&mut ms).range(50..=20000).speed(10.0).suffix(" ms"))
                        .on_hover_text("Durée de la transition, comme dans OBS (50 ms à 20 s)");
                });
            });
            ui.add_space(8.0);
            if self.studio {
                let b = egui::Button::new("Transition");
                if ui
                    .add_sized(egui::vec2(ui.available_width(), 28.0), b)
                    .on_hover_text("L'aperçu passe au programme")
                    .clicked()
                {
                    self.transition();
                }
            }
        });
        if name != old_name || ms != old_ms {
            self.run(Cmd::Transition { name: name.clone(), ms });
        }
        if ask.is_some() {
            self.tr_ask = ask;
        }
        if props {
            self.open_scene_transition_props(&name);
        }
    }

    /// `CreatePropertiesWindow` d'une transition de la collection.
    pub(crate) fn open_scene_transition_props(&mut self, name: &str) {
        let Ok(l) = &self.loaded else { return };
        let Some((_, _, settings)) = l.transition_defs.iter().find(|(n, _, _)| n == name) else { return };
        self.tr_props = Some(SceneTransProps {
            name: name.to_owned(),
            old: settings.clone(),
            preview: TransPreview::default(),
            view: ViewState::default(),
        });
    }

    /// Questions du dock et fenêtre de propriétés.
    pub(crate) fn transitions_windows(&mut self, ctx: &egui::Context) {
        self.transition_ask(ctx);
        self.scene_transition_props_window(ctx);
    }

    fn transition_ask(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.tr_ask.as_mut() else { return };
        let names = self.loaded.as_ref().map(crate::scene_transition::names).unwrap_or_default();
        let mut done = false;
        let mut add: Option<(&'static str, String)> = None;
        let mut rename: Option<(String, String)> = None;
        let mut remove: Option<String> = None;
        match ask {
            TrAsk::Name { add: kind, rename: old, text, warn, focus } => {
                crate::fenetre::Modal::new(egui::Id::unique("transition-nom")).show(ctx, |ui| {
                    ui.set_width(380.0);
                    crate::fenetre::heading(ui, "Nom de la transition", 16.0);
                    ui.add_space(6.0);
                    ui.label("Veuillez entrer le nom de la transition");
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY));
                    if std::mem::take(focus) {
                        r.request_focus();
                        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                            let all = egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(text.chars().count()),
                            );
                            st.cursor.set_char_range(Some(all));
                            st.store(ui.ctx(), r.id);
                        }
                    }
                    if let Some(w) = warn {
                        let (t, x) = w.texts();
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("{}  {t} : {x}", icon::WARNING)).color(WARNING()));
                    }
                    ui.add_space(8.0);
                    let mut ok = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    egui::Sides::new().show(
                        ui,
                        |_| {},
                        |ui| {
                            if crate::fenetre::cancel(ui, "Annuler") {
                                done = true;
                            }
                            if ui.add(egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY())).clicked() {
                                ok = true;
                            }
                        },
                    );
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        done = true;
                    }
                    if ok && !done {
                        let name = text.trim().to_owned();
                        if name.is_empty() {
                            *warn = Some(Warn::Empty);
                            *focus = true;
                        } else if old.as_deref() == Some(name.as_str()) {
                            done = true;
                        } else if names.contains(&name) {
                            *warn = Some(Warn::Exists);
                            *focus = true;
                        } else {
                            match (&*kind, &*old) {
                                (Some(id), _) => add = Some((*id, name)),
                                (None, Some(old)) => rename = Some((old.clone(), name)),
                                _ => {}
                            }
                            done = true;
                        }
                    }
                });
            }
            TrAsk::Remove(name) => {
                crate::fenetre::Modal::new(egui::Id::unique("transition-supprimer")).show(ctx, |ui| {
                    ui.set_width(360.0);
                    crate::fenetre::heading(ui, "Confirmer la suppression", 16.0);
                    ui.add_space(6.0);
                    ui.label(format!("Êtes-vous sûr de vouloir supprimer '{name}' ?"));
                    ui.add_space(10.0);
                    egui::Sides::new().show(
                        ui,
                        |_| {},
                        |ui| {
                            if crate::fenetre::cancel(ui, "Non") {
                                done = true;
                            }
                            if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY())).clicked()
                            {
                                remove = Some(name.clone());
                                done = true;
                            }
                        },
                    );
                });
            }
        }
        if done {
            self.tr_ask = None;
        }
        if let Some((id, name)) = add {
            if let Some(d) = self.doc.as_mut() {
                d.add_transition(&name, id);
            }
            self.refresh();
            log::info!("User added transition '{name}' ({id})");
            self.open_scene_transition_props(&name);
        }
        if let Some((old, new)) = rename {
            if let Some(d) = self.doc.as_mut() {
                d.rename_transition(&old, &new);
            }
            if let Some(w) = self.tr_props.as_mut().filter(|w| w.name == old) {
                w.name = new.clone();
            }
            self.refresh();
        }
        if let Some(name) = remove {
            if let Some(d) = self.doc.as_mut() {
                d.remove_transition(&name);
            }
            if self.tr_props.as_ref().is_some_and(|w| w.name == name) {
                self.tr_props = None;
            }
            self.refresh();
        }
    }

    fn scene_transition_props_window(&mut self, ctx: &egui::Context) {
        let Some(w) = self.tr_props.as_ref() else { return };
        let Ok(l) = &self.loaded else { return };
        // Transition retirée entre-temps : la fenêtre se ferme.
        let Some((_, id, settings)) = l.transition_defs.iter().find(|(n, _, _)| *n == w.name).cloned() else {
            self.tr_props = None;
            return;
        };
        let base = l.base;
        let ms = if l.transition_ms > 0 { l.transition_ms as u32 } else { 300 };
        let built = build(&id, &settings, (base.width, base.height));
        let mut edits: Vec<(String, Edit)> = Vec::new();
        let mut defaults = false;
        let mut close: Option<bool> = None;
        let mut open = true;
        let video = &mut self.video;
        let w = self.tr_props.as_mut().expect("fenêtre ouverte");
        let title = format!("Propriétés pour « {} »", w.name);
        crate::fenetre::Window::new(title)
            .id(egui::Id::unique("proprietes-transition"))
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
                    base,
                    ms,
                    &id,
                    &settings,
                    &mut w.preview,
                    "\u{0}apercu-transition",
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
        let name = w.name.clone();
        let old = w.old.clone();
        if (!edits.is_empty() || defaults)
            && self.doc.as_mut().is_some_and(|d| {
                d.edit_transition_settings(&name, |s| {
                    if defaults {
                        *s = Data::new();
                    }
                    for (k, e) in edits {
                        apply_edit(s, &k, e);
                    }
                })
            })
        {
            self.refresh();
        }
        if !open {
            close = Some(false);
        }
        if let Some(revert) = close {
            // Annuler : les réglages d'avant reviennent.
            if revert && self.doc.as_mut().is_some_and(|d| d.edit_transition_settings(&name, |s| *s = old)) {
                self.refresh();
            }
            self.tr_props = None;
        }
    }
}

/// `AddTransition` : nom du type, puis « Nom (2) », « Nom (3) »…
fn free_name(base: &str, names: &[String]) -> String {
    let mut text = base.to_owned();
    let mut i = 1;
    while names.contains(&text) {
        i += 1;
        text = format!("{base} ({i})");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nom_libre_comme_obs() {
        let names = vec!["Coupure".to_owned(), "Fondu".to_owned(), "Balayage".to_owned()];
        assert_eq!(free_name("Glissement", &names), "Glissement");
        assert_eq!(free_name("Balayage", &names), "Balayage (2)");
    }

    #[test]
    fn apercu_aller_retour() {
        let mut p = TransPreview::default();
        p.follow(&Data::new());
        p.click(0);
        // Durée nulle : arrivée tout de suite sur B.
        assert_eq!(p.time(), None);
        assert!(p.shown_b);
        // Deuxième essai : de B vers A.
        p.click(0);
        assert_eq!(p.time(), None);
        assert!(!p.shown_b);
        // Réglage changé : retour sur A, prochain essai de A vers B.
        p.click(10_000);
        let mut s = Data::new();
        s.set_bool("swipe_in", true);
        p.follow(&s);
        assert!(!p.shown_b && p.running.is_none() && !p.back);
    }
}
