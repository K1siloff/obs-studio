//! Modifier la collection depuis l'interface : barre de menus (Édition,
//! Scènes, Sources), menus contextuels et barres d'outils des blocs Scènes
//! et Sources, renommage sur place, confirmation des suppressions,
//! raccourcis clavier. Le travail sur le fichier est dans `doc.rs`.

use crate::App;
use crate::doc::Move;
use crate::theme::*;
use crate::widgets::icon_button;
use eframe::egui::{self, Align, Key, Layout, Modifiers, RichText};
use egui_phosphor::regular as icon;
use std::time::{Duration, Instant};

/// Renommage en cours, sur place dans une liste.
pub struct Rename {
    pub uuid: String,
    pub text: String,
    pub focus: bool,
}

/// Suppression qui attend une confirmation.
pub enum Confirm {
    Scene(String),
    Item { scene: String, id: i64, name: String },
}

/// Ce qu'un menu ou une barre d'outils demande.
#[derive(Clone, Debug)]
pub enum Cmd {
    /// Ouvrir un projecteur : sur l'écran donné, sinon en fenêtre.
    OpenProjector(crate::projector::ProjKind, Option<usize>),
    AddScene,
    /// Créer le canevas vertical (et sa première scène).
    AddVerticalCanvas,
    /// Supprimer un canevas de plus et ses scènes.
    RemoveCanvas(String),
    /// Taille d'un canevas de plus.
    CanvasSize(String, obs_scene::Canvas),
    /// Afficher dans l'aperçu les scènes d'un canevas de plus (`None` :
    /// le principal).
    ShowCanvas(Option<String>),
    DuplicateScene(String),
    RemoveScene(String),
    MoveScene(String, Move),
    Rename(String),
    /// Ouvrir « Ajouter une Source ».
    AddSourceDialog,
    /// Nouvelle source d'un type, ajoutée à la scène (`createNew`).
    CreateSource {
        type_id: &'static str,
        visible: bool,
    },
    /// Sources existantes ajoutées à la scène, chacune son étape
    /// d'annulation (`addExisting`).
    AddExisting {
        uuids: Vec<String>,
        visible: bool,
    },
    RemoveItem {
        scene: String,
        id: i64,
        name: String,
    },
    MoveItem {
        scene: String,
        id: i64,
        to: Move,
    },
    MoveSceneTo(String, usize),
    MoveItemTo {
        scene: String,
        id: i64,
        pos: usize,
    },
    Visible {
        scene: String,
        id: i64,
        on: bool,
    },
    Locked {
        scene: String,
        id: i64,
        on: bool,
    },
    Undo,
    Redo,
    /// « Définir la couleur » : effacer ou une pastille.
    ItemColor {
        scene: String,
        id: i64,
        color: crate::item_color::ItemColor,
    },
    /// « Couleur personnalisée » : ouvre la fenêtre de couleur.
    CustomColor {
        scene: String,
        id: i64,
    },
    /// Filtre de mise à l'échelle, mode ou méthode de fusion d'un élément.
    ItemRender {
        scene: String,
        id: i64,
        label: String,
        op: crate::item_render::RenderOp,
    },
    /// Désentrelacement d'une source : mode ou ordre des champs.
    Deinterlace {
        uuid: String,
        label: String,
        mode: Option<obs_scene::DeinterlaceMode>,
        order: Option<obs_scene::DeinterlaceFieldOrder>,
    },
    /// Transition à l'affichage (`show`) ou de masquage d'un élément.
    ItemTransition {
        scene: String,
        id: i64,
        /// Nom de la source, pour la ligne d'annulation.
        name: String,
        show: bool,
        op: crate::item_transition::TransOp,
    },
    /// Copier une transition d'affichage ou de masquage.
    CopyTransition(obs_scene::ItemTransition),
    /// Propriétés d'une transition d'affichage ou de masquage.
    TransitionProps {
        scene: String,
        id: i64,
        show: bool,
    },
    /// « Forcer une transition » d'une scène : nom (vide : aucune) ou durée.
    SceneTransition {
        uuid: String,
        transition: Option<String>,
        duration: Option<i64>,
    },
    /// « Afficher dans la multivue ».
    ShowInMultiview {
        uuid: String,
        on: bool,
    },
    /// « Grouper les éléments sélectionnés ».
    Group {
        scene: String,
        id: i64,
    },
    /// « Dissocier » un groupe.
    Ungroup {
        scene: String,
        id: i64,
    },
    Transition {
        name: String,
        ms: i64,
    },
    /// Menu Transformer.
    Transform {
        scene: String,
        id: i64,
        uuid: String,
        op: crate::xform::TOp,
    },
    CopyTransform {
        scene: String,
        id: i64,
    },
    EditTransform,
    /// Copier (Ctrl+C) : la source et son élément.
    CopySource {
        scene: String,
        id: i64,
        uuid: String,
    },
    /// Coller (Référence) ou Coller (Dupliquer) dans la scène affichée.
    Paste {
        duplicate: bool,
    },
    CopyFilters(String),
    PasteFilters(String),
    /// Capture d'écran : programme (`None`), ou une source ou une scène
    /// par son identifiant.
    Screenshot(Option<String>),
    /// Fenêtre « Propriétés » d'une source.
    Properties(String),
    /// Fenêtre « Filtres » d'une source ou d'une scène.
    Filters(String),
    /// Fenêtre « Intéragir avec '…' ».
    Interact(String),
}

/// Ce que les menus peuvent coller (`OBSBasic::UpdateEditMenu`).
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub transform: bool,
    pub reference: bool,
    pub duplicate: bool,
    /// Source dont les filtres ont été copiés.
    pub filters: Option<String>,
    /// Une transition d'affichage ou de masquage a été copiée.
    pub transition: bool,
}

impl App {
    pub(crate) fn can_edit(&self) -> bool {
        self.doc.is_some()
    }

    /// L'élément choisi : scène (ou groupe) qui le contient et son numéro.
    pub(crate) fn selected_item(&self) -> Option<(String, i64, String)> {
        let uuid = self.selected.as_deref()?;
        let l = self.loaded.as_ref().ok()?;
        let mut stack = vec![self.scene.clone()];
        while let Some(name) = stack.pop() {
            let (_, s) = l.scene_or_group(&name)?;
            for item in &s.items {
                if item.source_uuid == uuid {
                    return Some((name, item.id, item.name.clone()));
                }
                if item.is_group {
                    stack.push(item.name.clone());
                }
            }
        }
        None
    }

    /// Ce que les menus peuvent coller.
    pub(crate) fn clip(&self) -> Clip {
        let (reference, duplicate) =
            self.doc.as_ref().map_or((false, false), |d| crate::doc::paste_kinds(d, &self.clipboard));
        Clip {
            transform: self.copied_transform.is_some(),
            reference,
            duplicate,
            filters: self.copied_filters.clone(),
            transition: self.copied_transition.as_ref().is_some_and(|t| t.transition.is_some()),
        }
    }

    pub(crate) fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    /// Exécute une commande d'édition, puis relit la collection.
    pub(crate) fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::OpenProjector(kind, monitor) => return self.open_projector(kind, monitor),
            Cmd::Transform { scene, id, uuid, op } => {
                if self.apply_transform(&scene, id, &uuid, op) {
                    self.refresh();
                }
                return;
            }
            Cmd::CopyTransform { scene, id } => return self.copy_transform(&scene, id),
            Cmd::EditTransform => {
                self.transform_open = true;
                return;
            }
            Cmd::CopySource { scene, id, uuid } => {
                if let Some((item, canvas)) = self.item_at(&scene, id) {
                    self.notify(format!("« {} » copiée.", item.name));
                    self.clipboard = vec![crate::doc::Copied { uuid, item, canvas }];
                }
                return;
            }
            Cmd::CopyFilters(uuid) => {
                self.copied_filters = Some(uuid);
                return;
            }
            Cmd::Screenshot(target) => return self.screenshot_of(target.as_deref()),
            Cmd::Properties(uuid) => return self.open_properties(&uuid),
            Cmd::AddSourceDialog => return self.open_add_source(),
            Cmd::Filters(uuid) => return self.open_filters(&uuid),
            Cmd::Interact(uuid) => return self.open_interaction(&uuid),
            Cmd::CustomColor { scene, id } => return self.open_color_dialog(scene, id),
            Cmd::CopyTransition(t) => {
                self.copied_transition = Some(t);
                return;
            }
            Cmd::TransitionProps { scene, id, show } => return self.open_transition_props(scene, id, show),
            _ => {}
        }
        let clipboard = self.clipboard.clone();
        let filters_from = self.copied_filters.clone();
        let Some(doc) = self.doc.as_mut() else { return };
        let scene = self.scene.clone();
        let mut select = None;
        // Nouvelle source : ses propriétés s'ouvrent, comme dans OBS.
        let mut props_for = None;
        let mut pick = None;
        // Une scène ajoutée à elle-même (ou à une scène qu'elle contient).
        let mut nests = false;
        let changed = match cmd {
            Cmd::AddScene => {
                let name = match doc.canvas_of_scene(&scene) {
                    Some(c) => doc.add_canvas_scene(&c, "Scène verticale", Some(&scene)),
                    None => Some(doc.add_scene("Scène", Some(&scene))),
                };
                match name {
                    Some(name) => {
                        log::info!("User added scene '{name}'");
                        pick = Some(name.clone());
                        self.start_rename_scene = Some(name);
                        true
                    }
                    None => false,
                }
            }
            Cmd::AddVerticalCanvas => {
                let (_, name) = doc.add_vertical_canvas();
                log::info!("User added vertical canvas with scene '{name}'");
                pick = Some(name);
                self.layout.show_right(crate::layout::Dock::Vertical);
                true
            }
            Cmd::RemoveCanvas(uuid) => doc.remove_canvas(&uuid),
            Cmd::CanvasSize(uuid, size) => doc.set_canvas_size(&uuid, size),
            Cmd::ShowCanvas(canvas) => {
                let to = match &canvas {
                    Some(c) => doc.canvases().into_iter().find(|i| i.uuid == *c).map(|i| {
                        let list = doc.list_of_canvas(c);
                        if list.contains(&i.current_scene) {
                            i.current_scene
                        } else {
                            list.first().cloned().unwrap_or_default()
                        }
                    }),
                    None => Some(doc.coll.current_scene().to_owned()),
                };
                pick = to.filter(|n| !n.is_empty());
                false
            }
            Cmd::DuplicateScene(name) => match doc.duplicate_scene(&name) {
                Some(n) => {
                    pick = Some(n.clone());
                    self.start_rename_scene = Some(n);
                    true
                }
                None => false,
            },
            Cmd::RemoveScene(name) => {
                if doc.list_len(&name) <= 1 {
                    self.notify("La dernière scène ne peut pas être supprimée.");
                    false
                } else {
                    self.confirm = Some(Confirm::Scene(name));
                    self.confirm_at = Instant::now();
                    false
                }
            }
            Cmd::MoveScene(name, to) => doc.move_scene(&name, to),
            Cmd::Rename(uuid) => {
                let name = doc
                    .coll
                    .sources()
                    .into_iter()
                    .chain(doc.coll.groups())
                    .find(|s| s.uuid == uuid)
                    .map(|s| s.name)
                    .unwrap_or_default();
                self.renaming = Some(Rename { uuid, text: name, focus: true });
                false
            }
            Cmd::CreateSource { type_id, visible } => {
                // `getNewSourceName` : le nom affiché du type, suivi de 2, 3…
                let label = crate::source_select::display_name(type_id);
                match doc.add_new_source(&scene, type_id, label, visible) {
                    Some((uuid, _)) => {
                        let name = doc.coll.sources().into_iter().find(|s| s.uuid == uuid).map(|s| s.name);
                        log::info!(
                            "User added source '{}' ({type_id}) to scene '{scene}'",
                            name.as_deref().unwrap_or("")
                        );
                        props_for = Some(uuid.clone());
                        select = Some(uuid);
                        true
                    }
                    None => false,
                }
            }
            Cmd::AddExisting { uuids, visible } => {
                let mut added = false;
                for uuid in uuids {
                    match doc.add_existing(&scene, &uuid, visible) {
                        Some(_) => {
                            if let Some(s) = doc.coll.sources().into_iter().find(|s| s.uuid == uuid) {
                                log::info!("User added source '{}' ({}) to scene '{scene}'", s.name, s.id);
                            }
                            select = Some(uuid);
                            added = true;
                        }
                        None => nests = true,
                    }
                }
                added
            }
            Cmd::RemoveItem { scene, id, name } => {
                self.confirm = Some(Confirm::Item { scene, id, name });
                self.confirm_at = Instant::now();
                false
            }
            Cmd::MoveItem { scene, id, to } => doc.move_item(&scene, id, to),
            Cmd::MoveSceneTo(name, pos) => doc.move_scene_to(&name, pos),
            Cmd::MoveItemTo { scene, id, pos } => doc.move_item_to(&scene, id, pos),
            Cmd::Visible { scene, id, on } => {
                let changed = doc.set_visible(&scene, id, on);
                if changed {
                    let item = item_source(&self.loaded, &scene, id).map(|s| s.name.clone()).unwrap_or_default();
                    log::info!(
                        "User set sceneitem '{item}' ({id}) on scene '{scene}' to {}",
                        if on { "enabled" } else { "disabled" }
                    );
                }
                changed
            }
            Cmd::Locked { scene, id, on } => doc.set_locked(&scene, id, on),
            Cmd::ItemRender { scene, id, label, op } => {
                doc.new_step();
                doc.edit_item(&label, &scene, id, |i, _| op.apply(i))
            }
            Cmd::Deinterlace { uuid, label, mode, order } => {
                doc.new_step();
                doc.edit_source(&label, &uuid, |s| {
                    if let Some(m) = mode {
                        s.deinterlace_mode = m;
                    }
                    if let Some(o) = order {
                        s.deinterlace_field_order = o;
                    }
                })
            }
            Cmd::ItemTransition { scene, id, name, show, op } => {
                use crate::item_transition::{TransOp, apply, undo_label};
                let default_ms = crate::item_transition::frontend_ms(doc.coll.transition_duration());
                let copied = self.copied_transition.clone();
                let f = |i: &mut obs_scene::SceneItem| {
                    let t = if show { &mut i.show_transition } else { &mut i.hide_transition };
                    apply(t, &op, show, &name, default_ms, copied.as_ref());
                };
                // Un type réglable choisi : ses propriétés s'ouvrent, comme OBS.
                if let TransOp::Set(Some(t)) = &op
                    && crate::props_transitions::configurable(t)
                {
                    self.open_trans_props = Some((scene.clone(), id, show));
                }
                if matches!(op, TransOp::Duration(_)) {
                    doc.edit_item_quiet(&scene, id, f)
                } else {
                    doc.new_step();
                    doc.edit_item(&undo_label(show, &name), &scene, id, |i, _| f(i))
                }
            }
            // Sans étape d'annulation, comme OBS.
            Cmd::SceneTransition { uuid, transition, duration } => doc.edit_source_quiet(&uuid, |s| {
                if let Some(t) = &transition {
                    s.private_settings.set_string("transition", t);
                }
                if let Some(ms) = duration {
                    s.private_settings.set_int("transition_duration", ms);
                }
            }),
            Cmd::ShowInMultiview { uuid, on } => {
                doc.edit_source_quiet(&uuid, |s| s.private_settings.set_bool("show_in_multiview", on))
            }
            Cmd::Group { scene, id } => {
                let sizes = &self.sizes;
                let size = |i: &obs_scene::SceneItem| sizes.get(&i.source_uuid).copied().unwrap_or((0, 0));
                match doc.group_items(&scene, &[id], &size) {
                    // Comme `NewGroupEdit` : le groupe est choisi, son nom à saisir.
                    Some((name, uuid)) => {
                        self.renaming = Some(Rename { uuid: uuid.clone(), text: name, focus: true });
                        select = Some(uuid);
                        true
                    }
                    None => false,
                }
            }
            Cmd::Ungroup { scene, id } => {
                let done = doc.ungroup(&scene, id);
                if done {
                    self.selected = None;
                }
                done
            }
            Cmd::ItemColor { scene, id, color } => {
                // Chaque choix du menu est sa propre étape d'annulation.
                doc.new_step();
                doc.edit_item("Définir la couleur", &scene, id, |i, _| color.save_into(i))
            }
            Cmd::Undo => doc.undo(),
            Cmd::Redo => doc.redo(),
            Cmd::Transition { name, ms } => {
                doc.set_transition(&name, ms);
                true
            }
            Cmd::Paste { duplicate } => {
                // Comme `pasteSceneItem` : du dernier copié au premier.
                let mut last = None;
                for c in clipboard.iter().rev() {
                    if let Some((uuid, _)) = doc.paste(&scene, c, duplicate) {
                        last = Some(uuid);
                    }
                }
                match last {
                    Some(u) => {
                        select = Some(u);
                        true
                    }
                    None => {
                        self.notify("Rien à coller ici (source supprimée, ou groupe déjà présent dans la scène).");
                        false
                    }
                }
            }
            Cmd::PasteFilters(to) => match filters_from {
                Some(from) => doc.paste_filters(&from, &to),
                None => false,
            },
            Cmd::Transform { .. }
            | Cmd::CopyTransform { .. }
            | Cmd::OpenProjector(..)
            | Cmd::EditTransform
            | Cmd::CopySource { .. }
            | Cmd::CopyFilters(_)
            | Cmd::Screenshot(_)
            | Cmd::CustomColor { .. }
            | Cmd::CopyTransition(_)
            | Cmd::TransitionProps { .. }
            | Cmd::Properties(_)
            | Cmd::AddSourceDialog
            | Cmd::Filters(_)
            | Cmd::Interact(_) => false,
        };
        if changed {
            self.refresh();
        }
        if nests {
            self.notify("Une scène ne peut pas se contenir elle-même.");
        }
        if let Some(s) = pick {
            self.pick_scene(s);
        }
        if let Some(u) = select {
            self.selected = Some(u);
        }
        if let Some(u) = props_for {
            self.open_properties(&u);
        }
    }

    /// Fin d'un renommage (Entrée ou clic ailleurs).
    pub(crate) fn finish_rename(&mut self) {
        let Some(r) = self.renaming.take() else { return };
        let Some(doc) = self.doc.as_mut() else { return };
        let old =
            self.loaded.as_ref().ok().and_then(|l| l.sources.iter().find(|s| s.uuid == r.uuid).map(|s| s.name.clone()));
        match doc.rename(&r.uuid, &r.text) {
            Ok(()) => {
                // La scène affichée ou au programme suit son nouveau nom.
                if let Some(old) = old {
                    let new = r.text.trim().to_owned();
                    if self.scene == old {
                        self.scene = new.clone();
                    }
                    if self.program == old {
                        self.program = new;
                    }
                }
                self.refresh();
            }
            Err(e) => self.notify(format!("Renommage refusé : {e}.")),
        }
    }

    /// Applique la fin d'un renommage signalée par [`rename_widget`].
    pub(crate) fn rename_result(&mut self, commit: Option<bool>) {
        match commit {
            Some(true) => self.finish_rename(),
            Some(false) => self.renaming = None,
            None => {}
        }
    }

    /// Fenêtre de confirmation d'une suppression.
    pub(crate) fn confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else { return };
        let (title, text) = match c {
            Confirm::Scene(n) => ("Supprimer la scène", format!("Supprimer la scène « {n} » ?")),
            Confirm::Item { name, .. } => ("Supprimer la source", format!("Supprimer « {name} » de la scène ?")),
        };
        let mut answer = None;
        let t = appear(self.confirm_at.elapsed().as_secs_f32());
        crate::fenetre::Modal::new(egui::Id::unique("confirmation")).show(ctx, |ui| {
            ui.multiply_opacity(t);
            ui.set_width(360.0);
            ui.add_space(6.0 * (1.0 - t));
            crate::fenetre::heading(ui, title, 15.0);
            ui.add_space(8.0);
            ui.label(text.as_str());
            ui.label(RichText::new("Ctrl+Z annule la suppression.").small().color(ICON()));
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let yes = egui::Button::new(RichText::new("Supprimer").color(TITLE())).fill(PRIMARY());
                if ui.add(yes).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    answer = Some(true);
                }
                if crate::fenetre::cancel(ui, "Annuler") || ui.input(|i| i.key_pressed(Key::Escape)) {
                    answer = Some(false);
                }
            });
        });
        let Some(yes) = answer else { return };
        let c = self.confirm.take();
        if !yes {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        let changed = match c {
            Some(Confirm::Scene(n)) => {
                let done = doc.remove_scene(&n);
                if done {
                    log::info!("User Removed scene '{n}'");
                }
                done
            }
            Some(Confirm::Item { scene, id, .. }) => {
                let src = item_source(&self.loaded, &scene, id).map(|s| (s.name.clone(), s.id.clone()));
                let done = doc.remove_item(&scene, id);
                if done && let Some((name, sid)) = src {
                    log::info!("User Removed source '{name}' ({sid}) from scene '{scene}'");
                }
                done
            }
            None => false,
        };
        if changed {
            self.selected = None;
            self.refresh();
        }
    }

    /// Raccourcis d'OBS : Ctrl+Z, Ctrl+Y (ou Ctrl+Maj+Z), Suppr, F2, ceux du
    /// menu Transformer (Ctrl+E, Ctrl+Maj+C / V, Ctrl+R, Ctrl+F, Ctrl+S,
    /// Ctrl+D) et les flèches (1 pixel, 10 avec Maj). egui ignore une Maj
    /// en trop : les raccourcis avec Maj sont lus en premier.
    pub(crate) fn shortcuts(&mut self, ctx: &egui::Context) {
        if !self.can_edit() || self.renaming.is_some() || self.confirm.is_some() || ctx.egui_wants_keyboard_input() {
            return;
        }
        use crate::xform::TOp;
        use obs_scene::ops::Center;
        let mut cmds = Vec::new();
        let target = self.target();
        ctx.input_mut(|i| {
            let redo = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || i.consume_key(Modifiers::COMMAND, Key::Y);
            if redo {
                cmds.push(Cmd::Redo);
            }
            if i.consume_key(Modifiers::COMMAND, Key::Z) {
                cmds.push(Cmd::Undo);
            }
            // Ctrl+V (egui le change parfois en événement « Coller ») ;
            // Ctrl+Maj+V colle une transformation.
            let shift = i.modifiers.shift;
            let paste_event = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)));
            if !shift && (i.consume_key(Modifiers::COMMAND, Key::V) || paste_event) {
                cmds.push(Cmd::Paste { duplicate: false });
            }
            let Some((scene, id, uuid)) = target.clone() else { return };
            let op = |o: TOp| Cmd::Transform { scene: scene.clone(), id, uuid: uuid.clone(), op: o };
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C) {
                cmds.push(Cmd::CopyTransform { scene: scene.clone(), id });
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::V) {
                cmds.push(op(TOp::Paste));
            }
            if !shift
                && (i.consume_key(Modifiers::COMMAND, Key::C)
                    || i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
            {
                cmds.push(Cmd::CopySource { scene: scene.clone(), id, uuid: uuid.clone() });
            }
            for (m, k, c) in [
                (Modifiers::COMMAND, Key::R, op(TOp::Reset)),
                (Modifiers::COMMAND, Key::F, op(TOp::Fit)),
                (Modifiers::COMMAND, Key::S, op(TOp::Stretch)),
                (Modifiers::COMMAND, Key::D, op(TOp::Center(Center::Both))),
                (Modifiers::COMMAND, Key::E, Cmd::EditTransform),
            ] {
                if i.consume_key(m, k) {
                    cmds.push(c);
                }
            }
            for (k, dx, dy) in [
                (Key::ArrowUp, 0.0, -1.0),
                (Key::ArrowDown, 0.0, 1.0),
                (Key::ArrowLeft, -1.0, 0.0),
                (Key::ArrowRight, 1.0, 0.0),
            ] {
                if i.consume_key(Modifiers::SHIFT, k) {
                    cmds.push(op(TOp::Nudge(dx * 10.0, dy * 10.0)));
                } else if i.consume_key(Modifiers::NONE, k) {
                    cmds.push(op(TOp::Nudge(dx, dy)));
                }
            }
            if i.consume_key(Modifiers::NONE, Key::Delete) {
                cmds.push(Cmd::RemoveItem { scene: scene.clone(), id, name: String::new() });
            }
            if i.consume_key(Modifiers::NONE, Key::F2) {
                cmds.push(Cmd::Rename(uuid.clone()));
            }
        });
        for c in cmds {
            let c = match c {
                // Nom affiché dans la confirmation.
                Cmd::RemoveItem { scene, id, .. } => match self.selected_item() {
                    Some((_, _, name)) => Cmd::RemoveItem { scene, id, name },
                    None => continue,
                },
                c => c,
            };
            self.run(c);
        }
    }

    /// Barre de menus d'OBS (seulement ce qui marche déjà).
    pub(crate) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let mut cmd = None;
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("Fichier", |ui| {
                ui.set_min_width(260.0);
                // Ordre d'OBS : enregistrements, paramètres, dossiers, quitter.
                let rec = self.profile.as_ref().and_then(|p| p.rec_path.clone()).filter(|p| p.is_dir());
                if ui
                    .add_enabled(
                        rec.is_some(),
                        egui::Button::new(format!("{}  Afficher les enregistrements", icon::FILM_STRIP)),
                    )
                    .clicked()
                    && let Some(p) = &rec
                {
                    crate::help::open_folder(p);
                }
                // `on_actionRemux_triggered` : dossier d'enregistrement du profil.
                if ui.button(format!("{}  Convertir des enregistrements", icon::FILE_VIDEO)).clicked()
                    && self.remux.is_none()
                {
                    self.open_remux(None);
                }
                ui.separator();
                // Bascule vers OBS : même collection, même profil, même scène.
                let can = !self.obs_open && (self.test || crate::switch::obs_exe().is_some());
                let r = ui.add_enabled(can, egui::Button::new(format!("{}  Ouvrir dans OBS", icon::ARROW_SQUARE_OUT)));
                let r = if self.obs_open {
                    r.on_disabled_hover_text("OBS est déjà ouvert.")
                } else {
                    r.on_disabled_hover_text("OBS n'est pas installé sur cet ordinateur.")
                };
                if r.clicked() {
                    let ctx = ui.ctx().clone();
                    self.switch_to_obs(&ctx);
                }
                ui.separator();
                if ui.button(format!("{}  Paramètres", icon::GEAR_SIX)).clicked() {
                    self.page = crate::Page::Settings;
                }
                if let Some(dir) = self.dir.clone()
                    && ui.button(format!("{}  Afficher le dossier des paramètres", icon::FOLDER_OPEN)).clicked()
                {
                    crate::help::open_folder(&dir);
                }
                let profile = self
                    .dir
                    .as_ref()
                    .zip(self.profile_dir.as_ref())
                    .map(|(d, p)| d.join("basic/profiles").join(p))
                    .filter(|p| p.is_dir());
                if let Some(p) = &profile
                    && ui.button(format!("{}  Afficher le dossier du profil", icon::FOLDER_USER)).clicked()
                {
                    crate::help::open_folder(p);
                }
                if let Some(p) = self.collection.clone()
                    && ui.button(format!("{}  Afficher le fichier de la collection", icon::FILE)).clicked()
                {
                    let _ = std::process::Command::new("explorer").arg("/select,").arg(p).spawn();
                }
                ui.separator();
                if ui.button("Quitter").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Édition", |ui| {
                ui.set_min_width(240.0);
                let (u, r) = self
                    .doc
                    .as_ref()
                    .map_or((None, None), |d| (d.undo_label().map(str::to_owned), d.redo_label().map(str::to_owned)));
                let undo = u.as_ref().map_or("Annuler".to_owned(), |l| format!("Annuler « {l} »"));
                if ui.add_enabled(u.is_some(), egui::Button::new(undo).shortcut_text("Ctrl+Z")).clicked() {
                    cmd = Some(Cmd::Undo);
                }
                let redo = r.as_ref().map_or("Rétablir".to_owned(), |l| format!("Rétablir « {l} »"));
                if ui.add_enabled(r.is_some(), egui::Button::new(redo).shortcut_text("Ctrl+Y")).clicked() {
                    cmd = Some(Cmd::Redo);
                }
                ui.separator();
                let sel = self.selected_item();
                let clip = self.clip();
                let target = self.target();
                clipboard_items(ui, target.as_ref(), &clip, self.selected_filters(), &mut cmd);
                ui.separator();
                if ui.add_enabled(sel.is_some(), egui::Button::new("Renommer la source").shortcut_text("F2")).clicked()
                    && let Some(u) = self.selected.clone()
                {
                    cmd = Some(Cmd::Rename(u));
                }
                if ui
                    .add_enabled(sel.is_some(), egui::Button::new("Supprimer la source").shortcut_text("Suppr"))
                    .clicked()
                    && let Some((scene, id, name)) = sel.clone()
                {
                    cmd = Some(Cmd::RemoveItem { scene, id, name });
                }
                ui.menu_button("Transformer", |ui| {
                    crate::xform::transform_menu(ui, self.target(), self.copied_transform.is_some(), &mut cmd);
                });
                ui.menu_button("Ordre", |ui| {
                    for (label, to) in ORDER {
                        if ui.add_enabled(sel.is_some(), egui::Button::new(label)).clicked()
                            && let Some((scene, id, _)) = sel.clone()
                        {
                            cmd = Some(Cmd::MoveItem { scene, id, to });
                        }
                    }
                });
                // Comme OBS : Transformer, Ordre, Mise à l'échelle, Verrouiller.
                self.scaling_menu(ui);
                self.lock_preview_toggle(ui);
            });
            ui.menu_button("Afficher", |ui| self.view_menu(ui));
            {
                use egui::containers::menu::{MenuButton, MenuConfig};
                // Le nom d'une disposition se tape dans le menu.
                let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                MenuButton::new("Docks").config(config).ui(ui, |ui| self.layout_menu(ui));
            }
            ui.menu_button("Profil", |ui| self.manage_menu(ui, crate::manage::Kind::Profile));
            ui.menu_button("Collection de scènes", |ui| self.manage_menu(ui, crate::manage::Kind::Collection));
            ui.menu_button("Outils", |ui| {
                ui.set_min_width(240.0);
                // `autoConfigure` (inactif pendant une sortie, `OnActivate`),
                // `actionOpenPluginManager`, puis les outils des modules.
                let active = self.streaming_active()
                    || self.recording_active()
                    || self.replay_active()
                    || self.vcam_active()
                    || self.vertical_recording_active()
                    || self.source_record_active()
                    || self.vertical_streaming_active();
                if ui.add_enabled(!active, egui::Button::new("Revoir l'accueil")).clicked() {
                    self.open_accueil(None);
                    ui.close();
                }
                if ui.add_enabled(!active, egui::Button::new("Assistant de configuration automatique")).clicked() {
                    self.open_autoconfig();
                    ui.close();
                }
                if ui.button("Gestionnaire de plugins").clicked() {
                    self.open_plugin_manager();
                    ui.close();
                }
                ui.separator();
                if ui.button("Sous-titres (expérimental)").clicked() {
                    self.open_captions();
                    ui.close();
                }
                if ui.add_enabled(self.can_edit(), egui::Button::new("Commutateur de scène automatique")).clicked() {
                    self.open_scene_switcher();
                    ui.close();
                }
                if ui.button("Minuteur de sortie").clicked() {
                    self.toggle_output_timer();
                    ui.close();
                }
                // `obs_frontend_add_tools_menu_qaction` du module.
                if ui.button("Table des transitions").clicked() {
                    self.open_transition_table();
                    ui.close();
                }
                if ui.button("Alertes et widgets").clicked() {
                    self.alerts_ui.open = true;
                    ui.close();
                }
                if ui.button("Bot de chat").clicked() {
                    self.bot.open = true;
                    ui.close();
                }
                if ui.button("Collab Cam").clicked() {
                    self.collab.open = true;
                    ui.close();
                }
                if ui.button("Télécommande").clicked() {
                    self.remote.open = true;
                    ui.close();
                }
                if ui.button("Affichage en jeu").clicked() {
                    self.game_overlay.open = true;
                    ui.close();
                }
                // Pas d'outil de scripts en mode sans échec.
                if !self.safe_mode && ui.button("Scripts").clicked() {
                    self.open_scripts();
                    ui.close();
                }
                if ui.button("Paramètres du serveur WebSocket").clicked() {
                    self.open_ws_dialog();
                    ui.close();
                }
            });
            ui.menu_button("Aide", |ui| self.help_menu(ui));
        });
        if let Some(c) = cmd {
            self.run(c);
        }
    }

    /// Scène choisie ou élément affiché / caché par un raccourci : appliqué
    /// sans étape d'annulation, comme `obs_sceneitem_set_visible`.
    pub(crate) fn run_hotkey_actions(&mut self) {
        // `OBSBasic::ProcessHotkey` : `obs_hotkey_trigger_routed_callback`.
        let routed = std::mem::take(&mut *self.hk_routed.lock().unwrap_or_else(|e| e.into_inner()));
        for (id, pressed) in routed {
            self.hotkeys.trigger_routed_callback(id, pressed);
        }
        let actions = std::mem::take(&mut *self.hk_queue.lock().unwrap_or_else(|e| e.into_inner()));
        if actions.is_empty() {
            return;
        }
        let name_of = |l: &crate::model::Loaded, uuid: &str| {
            l.scenes.iter().find(|(s, _)| s.uuid == uuid).map(|(s, _)| s.name.clone())
        };
        let mut changed = false;
        for a in actions {
            let Ok(l) = &self.loaded else { return };
            match a {
                crate::scene_hotkeys::Action::Select(uuid) => {
                    if let Some(name) = name_of(l, &uuid) {
                        self.pick_scene(name);
                    }
                }
                crate::scene_hotkeys::Action::Visible { scene, id, visible } => {
                    if let (Some(name), Some(doc)) = (name_of(l, &scene), self.doc.as_mut()) {
                        changed |= doc.set_visible_quiet(&name, id, visible);
                    }
                }
                crate::scene_hotkeys::Action::Studio(on) => {
                    if self.studio != on {
                        self.set_studio(on);
                    }
                }
                crate::scene_hotkeys::Action::Stream(on) => {
                    if on != self.streaming_active() {
                        if on { self.start_streaming() } else { self.stop_streaming(false) }
                    }
                }
                crate::scene_hotkeys::Action::ForceStopStream => self.stop_streaming(true),
                crate::scene_hotkeys::Action::Record(on) => {
                    if on != self.recording_active() {
                        if on { self.start_recording() } else { self.stop_recording() }
                    }
                }
                crate::scene_hotkeys::Action::Pause(on) => {
                    if self.rec_ui.rec.as_ref().is_some_and(|r| r.is_paused() != on) {
                        self.toggle_pause();
                    }
                }
                crate::scene_hotkeys::Action::SplitFile => self.split_recording(),
                crate::scene_hotkeys::Action::GameOverlay => self.game_overlay_toggle(),
                crate::scene_hotkeys::Action::Marker(i) => {
                    let name = i.map(|i| self.markers.name(i));
                    self.add_marker(name.as_deref());
                }
                crate::scene_hotkeys::Action::Replay(on) => {
                    if on {
                        self.start_replay()
                    } else {
                        self.stop_replay()
                    }
                }
                crate::scene_hotkeys::Action::SaveReplay => self.save_replay(),
                crate::scene_hotkeys::Action::VirtualCam(on) => {
                    if on {
                        self.start_vcam()
                    } else {
                        self.stop_vcam()
                    }
                }
                crate::scene_hotkeys::Action::Screenshot(false) => self.screenshot(),
                crate::scene_hotkeys::Action::Screenshot(true) => self.screenshot_selected(),
                crate::scene_hotkeys::Action::ResetStats => self.reset_stats(),
                crate::scene_hotkeys::Action::Transition => {
                    if self.studio {
                        self.transition();
                    }
                }
                crate::scene_hotkeys::Action::Quick(id) => self.trigger_quick(id),
                crate::scene_hotkeys::Action::Media { uuid, op } => {
                    if let Some(v) = self.video.as_mut() {
                        v.media_hotkey(&uuid, op);
                    }
                }
                crate::scene_hotkeys::Action::Game { uuid, start, foreground } => {
                    if let Some(v) = self.video.as_mut() {
                        v.game_hotkey(&uuid, start, foreground);
                    }
                }
                crate::scene_hotkeys::Action::BrowserRefresh(uuid) => {
                    if let Some(v) = &self.video {
                        v.browser_refresh(&uuid);
                    }
                }
                crate::scene_hotkeys::Action::MoveFilter { filter, hold, pressed } => {
                    self.move_pending.keys.push((filter, hold, pressed));
                }
                crate::scene_hotkeys::Action::Freeze { filter, op } => {
                    self.freezes.pending.push((filter, op));
                }
                crate::scene_hotkeys::Action::SourceRecord { filter, op } => {
                    self.records.pending.push((filter, op));
                }
                crate::scene_hotkeys::Action::TransitionTable(on) => self.set_transition_table_enabled(on),
                crate::scene_hotkeys::Action::Dsk { keyer, op } => self.dsk_hotkey(keyer, op),
                crate::scene_hotkeys::Action::CompositeBlur { filter, on } => {
                    changed |= self.composite_blur_hotkey(&filter, on);
                }
                crate::scene_hotkeys::Action::FilterSingle { filter, index } => {
                    self.filter_single_hotkey(&filter, index);
                }
                crate::scene_hotkeys::Action::SourceSingle { uuid, index } => {
                    self.replay_source_hotkey(&uuid, index);
                }
                crate::scene_hotkeys::Action::FilterToggle { filter, on } => {
                    changed |= self.filter_toggle_hotkey(&filter, on);
                }
            }
        }
        if changed {
            self.refresh();
        }
    }

    /// Volume et sourdine changés dans le mixeur : écrits dans la source.
    pub(crate) fn sync_audio(&mut self) {
        let Some(doc) = self.doc.as_mut() else { return };
        // Raccourci (couper / restaurer, surveillance) : écrit sans étape
        // d'annulation, comme OBS ; la tranche affichée suit.
        for c in &self.audio_ctl {
            if let Some((muted, monitoring)) = c.take_hotkey_change() {
                doc.edit_source_quiet(&c.uuid, |src| {
                    src.muted = muted;
                    src.monitoring_enabled = monitoring;
                });
                if let Some(s) = self.strips.iter_mut().find(|s| s.uuid == c.uuid) {
                    s.muted = muted;
                    s.saved.1 = muted;
                    s.props.monitoring = monitoring;
                }
            }
        }
        let mut relink = Vec::new();
        for s in &mut self.strips {
            let now = (s.fader.mul(), s.muted);
            // Un fondu écrit son volume à la fin, sans étape d'annulation.
            if now == s.saved || self.fades.iter().any(|f| f.uuid == s.uuid) {
                continue;
            }
            let label = if now.1 != s.saved.1 { "Sourdine" } else { "Volume" };
            doc.edit_source(label, &s.uuid, |src| {
                src.volume = now.0;
                src.muted = now.1;
            });
            if now.0 != s.saved.0 {
                relink.push((s.uuid.clone(), now.0));
            }
            s.saved = now;
        }
        // Source liée : la scène retient le nouveau volume.
        for (uuid, v) in relink {
            self.relink_volume(&uuid, v);
        }
    }

    /// Suit un glisser dans une liste : commence, dessine, et au lâcher
    /// renvoie le déplacement à faire.
    pub(crate) fn finish_drag(
        &mut self,
        body: &egui::Ui,
        list: &'static str,
        rows: &[DropRow],
        started: Option<Drag>,
    ) -> Option<Cmd> {
        if let Some(d) = started {
            self.drag = Some(d);
        }
        let d = self.drag.clone().filter(|d| d.list == list)?;
        // Scènes en grille : insertion en deux dimensions.
        if list == "scenes" && self.view.grid {
            let (down, p) = body.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
            let target = p.and_then(|p| grid_drop_target(rows, &d, p));
            if down {
                if let Some((_, bar)) = target {
                    paint_drag_grid(body, &d, bar);
                }
                return None;
            }
            self.drag = None;
            let (pos, _) = target?;
            return Some(Cmd::MoveSceneTo(d.key, pos));
        }
        let (down, y) = body.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos().map(|p| p.y)));
        let target = y.and_then(|y| drop_target(rows, &d, y));
        if down {
            if let Some((_, bar)) = target {
                paint_drag(body, &d, bar, body.max_rect().x_range());
            }
            return None;
        }
        self.drag = None;
        let (pos, _) = target?;
        Some(match list {
            "scenes" => Cmd::MoveSceneTo(d.key, pos),
            _ => Cmd::MoveItemTo { scene: d.parent, id: d.key.parse().ok()?, pos },
        })
    }

    /// Avertissement et état de l'enregistrement, pour la barre d'état.
    pub(crate) fn save_state(&self) -> Option<(egui::Color32, String, String)> {
        if let Some((t, at)) = &self.notice
            && at.elapsed() < Duration::from_secs(5)
        {
            return Some((INFO(), t.clone(), String::new()));
        }
        let doc = self.doc.as_ref()?;
        if let Some(e) = &doc.error {
            return Some((
                WARNING(),
                format!("{} {e}", icon::WARNING),
                "Le fichier de la collection n'a pas pu être écrit".into(),
            ));
        }
        if self.obs_open && (doc.is_dirty() || doc.saved_at.is_some()) {
            return Some((
                WARNING(),
                format!("{}  OBS est ouvert", icon::WARNING),
                "OBS réécrit la collection en se fermant : il effacerait les changements faits ici. \
                 Fermez OBS avant de modifier."
                    .into(),
            ));
        }
        if doc.read_only {
            return None;
        }
        if doc.is_dirty() {
            return Some((ICON(), "Enregistrement…".into(), String::new()));
        }
        doc.saved_at.map(|_| {
            (
                ICON(),
                format!("{}  Enregistrée", icon::CHECK),
                "Collection enregistrée au format d'OBS (copie de l'ancienne version en .bak, et une sauvegarde \
                 de l'original dans %APPDATA%\\obs-rs-studio\\sauvegardes)"
                    .into(),
            )
        })
    }
}

/// Champ de renommage à la place d'une ligne : `Some(true)` pour valider
/// (Entrée, clic ailleurs), `Some(false)` pour abandonner (Échap).
pub fn rename_widget(ui: &mut egui::Ui, r: &mut Rename, indent: f32) -> Option<bool> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.add_space(8.0 + indent);
        let resp = ui.add(egui::TextEdit::singleline(&mut r.text).desired_width(ui.available_width() - 8.0));
        if r.focus {
            resp.request_focus();
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(r.text.chars().count()),
                )));
                st.store(ui.ctx(), resp.id);
            }
            r.focus = false;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            out = Some(false);
        } else if resp.lost_focus() {
            out = Some(true);
        }
    });
    out
}

pub const ORDER: [(&str, Move); 4] =
    [("Monter", Move::Up), ("Descendre", Move::Down), ("Tout en haut", Move::Top), ("Tout en bas", Move::Bottom)];

/// Menu contextuel d'une scène.
pub fn scene_menu(
    ui: &mut egui::Ui,
    name: &str,
    uuid: &str,
    clip: &Clip,
    filters: usize,
    extras: &crate::scene_transition::SceneExtras,
    cmd: &mut Option<Cmd>,
) {
    ui.set_min_width(220.0);
    if ui.button(format!("{}  Renommer", icon::PENCIL_SIMPLE)).clicked() {
        *cmd = Some(Cmd::Rename(uuid.to_owned()));
    }
    if ui.button(format!("{}  Dupliquer", icon::COPY)).clicked() {
        *cmd = Some(Cmd::DuplicateScene(name.to_owned()));
    }
    if ui.button(format!("{}  Supprimer", icon::TRASH)).clicked() {
        *cmd = Some(Cmd::RemoveScene(name.to_owned()));
    }
    ui.separator();
    filter_items(ui, uuid, clip, filters, cmd);
    if ui.button(format!("{}  Filtres", icon::FUNNEL)).clicked() {
        *cmd = Some(Cmd::Filters(uuid.to_owned()));
    }
    ui.separator();
    ui.menu_button("Ordre", |ui| {
        for (label, to) in ORDER {
            if ui.button(label).clicked() {
                *cmd = Some(Cmd::MoveScene(name.to_owned(), to));
            }
        }
    });
    ui.separator();
    crate::projector::projector_menu(
        ui,
        "Ouvrir le projecteur de Scène",
        crate::projector::ProjKind::Scene(name.to_owned()),
        cmd,
    );
    ui.separator();
    if ui.button(format!("{}  Capture d'écran (scène)", icon::CAMERA)).clicked() {
        *cmd = Some(Cmd::Screenshot(Some(uuid.to_owned())));
    }
    ui.separator();
    crate::scene_transition::menu(ui, uuid, extras, cmd);
}

/// Copier les filtres de `uuid`, ou y coller ceux copiés.
fn filter_items(ui: &mut egui::Ui, uuid: &str, clip: &Clip, filters: usize, cmd: &mut Option<Cmd>) {
    if ui.add_enabled(filters > 0, egui::Button::new("Copier les filtres")).clicked() {
        *cmd = Some(Cmd::CopyFilters(uuid.to_owned()));
    }
    let can = clip.filters.as_deref().is_some_and(|f| f != uuid);
    if ui.add_enabled(can, egui::Button::new("Coller les filtres")).clicked() {
        *cmd = Some(Cmd::PasteFilters(uuid.to_owned()));
    }
}

/// Copier, Coller (Référence), Coller (Dupliquer), puis les filtres (menu
/// Édition d'OBS et clic droit d'une source).
pub fn clipboard_items(
    ui: &mut egui::Ui,
    target: Option<&crate::xform::Target>,
    clip: &Clip,
    filters: usize,
    cmd: &mut Option<Cmd>,
) {
    if ui.add_enabled(target.is_some(), egui::Button::new("Copier").shortcut_text("Ctrl+C")).clicked()
        && let Some((scene, id, uuid)) = target.cloned()
    {
        *cmd = Some(Cmd::CopySource { scene, id, uuid });
    }
    if ui.add_enabled(clip.reference, egui::Button::new("Coller (Référence)").shortcut_text("Ctrl+V")).clicked() {
        *cmd = Some(Cmd::Paste { duplicate: false });
    }
    if ui.add_enabled(clip.duplicate, egui::Button::new("Coller (Dupliquer)")).clicked() {
        *cmd = Some(Cmd::Paste { duplicate: true });
    }
    ui.separator();
    match target {
        Some((_, _, uuid)) => filter_items(ui, uuid, clip, filters, cmd),
        None => {
            ui.add_enabled(false, egui::Button::new("Copier les filtres"));
            ui.add_enabled(false, egui::Button::new("Coller les filtres"));
        }
    }
}

/// Menu contextuel d'un élément de la liste des sources.
#[allow(clippy::too_many_arguments)]
pub fn item_menu(
    ui: &mut egui::Ui,
    scene: &str,
    id: i64,
    name: &str,
    uuid: &str,
    visible: bool,
    locked: bool,
    // Groupe, et élément rangé dans un groupe.
    group: (bool, bool),
    color: crate::item_color::ItemColor,
    // L'élément et sa source, pour les menus de rendu.
    // et la durée de la transition de la scène.
    render: Option<(&obs_scene::SceneItem, &obs_scene::Source, u32)>,
    clip: &Clip,
    filters: usize,
    cmd: &mut Option<Cmd>,
) {
    ui.set_min_width(230.0);
    crate::projector::projector_menu(
        ui,
        "Ouvrir le projecteur de Source",
        crate::projector::ProjKind::Source(uuid.to_owned()),
        cmd,
    );
    ui.separator();
    // En tête du menu, comme dans la liste des sources d'OBS.
    ui.menu_button(format!("{}  Définir la couleur", icon::PALETTE), |ui| {
        crate::item_color::color_menu(ui, scene, id, color, cmd)
    });
    ui.separator();
    if let Some((_, src, _)) = render
        && crate::item_render::has_video(&src.id)
    {
        if ui.button(format!("{}  Capture d'écran (source)", icon::CAMERA)).clicked() {
            *cmd = Some(Cmd::Screenshot(Some(uuid.to_owned())));
        }
        ui.separator();
    }
    if let Some((item, src, ms)) = render
        && crate::item_render::has_video(&src.id)
    {
        crate::item_render::render_menus(ui, scene, item, src, cmd);
        crate::selective::menu(ui, scene, item, &src.name, cmd);
        crate::item_transition::transition_menu(ui, scene, item, true, ms, clip, cmd);
        crate::item_transition::transition_menu(ui, scene, item, false, ms, clip, cmd);
        ui.separator();
    }
    if ui.button(format!("{}  Renommer", icon::PENCIL_SIMPLE)).clicked() {
        *cmd = Some(Cmd::Rename(uuid.to_owned()));
    }
    if ui.button(format!("{}  Supprimer", icon::TRASH)).clicked() {
        *cmd = Some(Cmd::RemoveItem { scene: scene.to_owned(), id, name: name.to_owned() });
    }
    ui.separator();
    let (g, t) = if visible { (icon::EYE_SLASH, "Masquer") } else { (icon::EYE, "Afficher") };
    if ui.button(format!("{g}  {t}")).clicked() {
        *cmd = Some(Cmd::Visible { scene: scene.to_owned(), id, on: !visible });
    }
    let (g, t) = if locked { (icon::LOCK_SIMPLE_OPEN, "Déverrouiller") } else { (icon::LOCK_SIMPLE, "Verrouiller") };
    if ui.button(format!("{g}  {t}")).clicked() {
        *cmd = Some(Cmd::Locked { scene: scene.to_owned(), id, on: !locked });
    }
    ui.separator();
    let target = (scene.to_owned(), id, uuid.to_owned());
    clipboard_items(ui, Some(&target), clip, filters, cmd);
    ui.separator();
    ui.menu_button("Transformer", |ui| {
        crate::xform::transform_menu(ui, Some(target.clone()), clip.transform, cmd);
    });
    ui.menu_button("Ordre", |ui| {
        for (label, to) in ORDER {
            if ui.button(label).clicked() {
                *cmd = Some(Cmd::MoveItem { scene: scene.to_owned(), id, to });
            }
        }
    });
    // `MultipleBaseSelected` / `GroupsSelected` d'OBS.
    let (is_group, in_group) = group;
    if is_group {
        if ui.button(format!("{}  Dissocier", icon::FOLDER_SIMPLE_MINUS)).clicked() {
            *cmd = Some(Cmd::Ungroup { scene: scene.to_owned(), id });
        }
    } else if !in_group
        && ui.button(format!("{}  Grouper les éléments sélectionnés", icon::FOLDER_SIMPLE_PLUS)).clicked()
    {
        *cmd = Some(Cmd::Group { scene: scene.to_owned(), id });
    }
    ui.separator();
    if render.is_some_and(|(_, s, _)| crate::interaction::interactive(&s.id))
        && ui.button(format!("{}  Interagir", icon::HAND_TAP)).clicked()
    {
        *cmd = Some(Cmd::Interact(uuid.to_owned()));
    }
    if ui.button(format!("{}  Filtres", icon::FUNNEL)).clicked() {
        *cmd = Some(Cmd::Filters(uuid.to_owned()));
    }
    if ui.button(format!("{}  Propriétés", icon::GEAR_SIX)).clicked() {
        *cmd = Some(Cmd::Properties(uuid.to_owned()));
    }
}

/// Source d'un élément de scène, d'après la vue chargée (journal).
fn item_source<'a>(
    loaded: &'a Result<crate::model::Loaded, String>,
    scene: &str,
    id: i64,
) -> Option<&'a obs_scene::Source> {
    let l = loaded.as_ref().ok()?;
    let (_, sc) = l.scene_or_group(scene)?;
    let uuid = &sc.items.iter().find(|i| i.id == id)?.source_uuid;
    l.source(uuid).or_else(|| l.scenes.iter().map(|(s, _)| s).find(|s| &s.uuid == uuid))
}

/// Bouton cliqué dans la barre d'outils d'une liste.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Remove,
    Properties,
    Up,
    Down,
}

/// Barre d'outils du bas d'une liste, comme celles d'OBS : + − ↑ ↓.
/// `what` : « scène » ou « source ». Renvoie le bouton « + » (pour son
/// menu) et le bouton cliqué.
pub fn list_toolbar(ui: &mut egui::Ui, has_selection: bool, what: &str) -> (egui::Response, Option<Tool>) {
    let mut tool = None;
    let add = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let add = icon_button(ui, icon::PLUS, ICON(), &format!("Ajouter une {what}"));
            ui.add_enabled_ui(has_selection, |ui| {
                if icon_button(ui, icon::MINUS, ICON(), &format!("Supprimer la {what}")).clicked() {
                    tool = Some(Tool::Remove);
                }
                // Roue des propriétés, comme dans la barre des sources d'OBS.
                if what == "source" && icon_button(ui, icon::GEAR_SIX, ICON(), "Propriétés de la source").clicked() {
                    tool = Some(Tool::Properties);
                }
                if icon_button(ui, icon::CARET_UP, ICON(), &format!("Monter la {what}")).clicked() {
                    tool = Some(Tool::Up);
                }
                if icon_button(ui, icon::CARET_DOWN, ICON(), &format!("Descendre la {what}")).clicked() {
                    tool = Some(Tool::Down);
                }
            });
            add
        })
        .inner;
    (add, tool)
}

// ------------------------------------------------------- glisser-déposer

/// Ligne saisie dans une liste.
#[derive(Clone)]
pub struct Drag {
    pub list: &'static str,
    /// Scène ou groupe qui contient la ligne (vide pour la liste des scènes).
    pub parent: String,
    pub key: String,
    pub label: String,
    pub glyph: &'static str,
    /// Décalage entre le pointeur et le coin de la ligne saisie.
    pub grab: egui::Vec2,
    pub width: f32,
    /// Début du glisser, pour l'apparition du fantôme.
    pub since: Instant,
}

/// Une ligne affichée, pour trouver où lâcher.
pub struct DropRow {
    pub parent: String,
    pub key: String,
    pub rect: egui::Rect,
}

/// Rang où la ligne irait (parmi ses voisines, elle exclue) et hauteur de
/// la barre d'insertion.
pub fn drop_target(rows: &[DropRow], drag: &Drag, y: f32) -> Option<(usize, f32)> {
    let sib: Vec<&DropRow> = rows.iter().filter(|r| r.parent == drag.parent && r.key != drag.key).collect();
    let me = rows.iter().find(|r| r.parent == drag.parent && r.key == drag.key)?;
    if sib.is_empty() {
        return Some((0, me.rect.top() - 2.0));
    }
    let pos = sib.iter().filter(|r| r.rect.center().y < y).count();
    let bar = if pos == 0 { sib[0].rect.top() - 2.0 } else { sib[pos - 1].rect.bottom() + 2.0 };
    Some((pos, bar))
}

/// Grille : rang d'insertion parmi les cases voisines (ordre de lecture)
/// et barre verticale à dessiner (x, haut, bas).
pub fn grid_drop_target(rows: &[DropRow], drag: &Drag, p: egui::Pos2) -> Option<(usize, (f32, f32, f32))> {
    let sib: Vec<&DropRow> = rows.iter().filter(|r| r.parent == drag.parent && r.key != drag.key).collect();
    let me = rows.iter().find(|r| r.parent == drag.parent && r.key == drag.key)?;
    if sib.is_empty() {
        return Some((0, (me.rect.left(), me.rect.top(), me.rect.bottom())));
    }
    // Une case vient avant si sa rangée est au-dessus, ou si elle est sur
    // la même rangée et que son centre est à gauche du pointeur.
    let before = |r: &DropRow| r.rect.bottom() < p.y || (r.rect.top() <= p.y && r.rect.center().x < p.x);
    let pos = sib.iter().filter(|r| before(r)).count();
    let bar = match (pos.checked_sub(1).map(|i| sib[i]), sib.get(pos)) {
        (Some(a), Some(b)) if (a.rect.center().y - b.rect.center().y).abs() < 1.0 => {
            ((a.rect.right() + b.rect.left()) / 2.0, b.rect.top(), b.rect.bottom())
        }
        (_, Some(b)) => (b.rect.left(), b.rect.top(), b.rect.bottom()),
        (Some(a), None) => (a.rect.right(), a.rect.top(), a.rect.bottom()),
        (None, None) => unreachable!("au moins une voisine"),
    };
    Some((pos, bar))
}

/// Barre d'insertion verticale (grille), qui glisse vers sa place.
pub fn paint_drag_grid(ui: &egui::Ui, drag: &Drag, (x, top, bottom): (f32, f32, f32)) {
    let ctx = ui.ctx();
    let x = ctx.animate_value_with_time(egui::Id::unique(("barre-insertion-x", drag.list)), x, motion_time(0.09));
    let y = ctx.animate_value_with_time(egui::Id::unique(("barre-insertion-y", drag.list)), top, motion_time(0.09));
    let h = bottom - top;
    let p = ui.painter();
    p.line_segment([egui::pos2(x, y + 2.0), egui::pos2(x, y + h - 2.0)], egui::Stroke::new(2.0, ACCENT()));
    p.circle_filled(egui::pos2(x, y + 2.0), 3.5, ACCENT());
    paint_ghost(ui, drag);
}

/// Dessine la barre d'insertion (qui glisse vers sa place) et le fantôme
/// de la ligne sous le pointeur.
pub fn paint_drag(ui: &egui::Ui, drag: &Drag, bar_y: f32, x: egui::Rangef) {
    let ctx = ui.ctx();
    let y = ctx.animate_value_with_time(egui::Id::unique(("barre-insertion", drag.list)), bar_y, motion_time(0.09));
    let p = ui.painter();
    p.line_segment([egui::pos2(x.min + 4.0, y), egui::pos2(x.max - 4.0, y)], egui::Stroke::new(2.0, ACCENT()));
    p.circle_filled(egui::pos2(x.min + 4.0, y), 3.5, ACCENT());
    paint_ghost(ui, drag);
}

/// Fantôme de la ligne (ou de la case) tenue, sous le pointeur.
fn paint_ghost(ui: &egui::Ui, drag: &Drag) {
    let ctx = ui.ctx();
    let Some(pos) = ctx.pointer_latest_pos() else { return };
    let rect = egui::Rect::from_min_size(pos - drag.grab, egui::vec2(drag.width, 28.0));
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("fantome-de-ligne"));
    let fp = ctx.layer_painter(layer);
    // Le fantôme apparaît en fondu et se soulève légèrement.
    let t = appear(drag.since.elapsed().as_secs_f32());
    let rect = rect.translate(egui::vec2(0.0, -3.0 * t));
    fp.rect_filled(rect.translate(egui::vec2(0.0, 4.0)), 4.0, egui::Color32::from_black_alpha((70.0 * t) as u8));
    fp.rect(rect, 3.0, PRIMARY().gamma_multiply(0.92 * t), egui::Stroke::new(1.0, ACCENT()), egui::StrokeKind::Inside);
    fp.text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        drag.glyph,
        egui::FontId::proportional(15.0),
        TITLE().gamma_multiply(t),
    );
    fp.text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &drag.label,
        egui::FontId::proportional(13.0),
        TITLE().gamma_multiply(t),
    );
}

/// Pendant un glisser, la liste défile quand le pointeur s'approche de ses
/// bords.
pub fn autoscroll(ui: &mut egui::Ui) {
    let Some(pos) = ui.ctx().pointer_latest_pos() else { return };
    let clip = ui.clip_rect();
    let speed = if pos.y < clip.top() + 24.0 {
        (clip.top() + 24.0 - pos.y).min(24.0) * 0.5
    } else if pos.y > clip.bottom() - 24.0 {
        -(pos.y - (clip.bottom() - 24.0)).min(24.0) * 0.5
    } else {
        0.0
    };
    if speed != 0.0 {
        ui.scroll_with_delta(egui::vec2(0.0, speed));
    }
}
