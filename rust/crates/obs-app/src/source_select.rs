//! « Ajouter une Source » (`OBSBasicSourceSelect` d'OBS 32) : liste des
//! types à gauche (« Créé récemment » en tête, types triés, « Obsolète » en
//! bas), à droite la création d'une source du type choisi et les sources
//! existantes en vignettes (`SourceSelectButton`), choisies au clic, à
//! Ctrl+clic, à Maj+clic, ou glissées sur la fenêtre principale. Les
//! vignettes suivent `ThumbnailManager` : une seule mise à jour par tic,
//! toutes les 5 s (100 ms tant qu'une vignette n'a que son icône), en
//! priorité celle survolée. Fenêtre non modale ; les raccourcis sont
//! coupés tant qu'elle est ouverte (`DisableHotkeys`).

use crate::App;
use crate::doc::addable;
use crate::edit::Cmd;
use crate::model::Loaded;
use crate::theme::*;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use egui_phosphor::regular as icon;
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// `kRecentTypeId`
pub const RECENT: &str = "_recent";
/// `kRecentListLimit`
const RECENT_LIMIT: usize = 16;
/// Taille des vignettes (`kDefaultWidth`, `kDefaultHeight`).
pub const THUMB_W: u32 = 320;
pub const THUMB_H: u32 = 180;
/// Taille affichée (`image->setMinimumSize(160, 90)`).
const SHOWN: Vec2 = Vec2::new(160.0, 90.0);
/// `kMinimumThumbnailUpdateInterval`, `kThumbnailUpdateInterval`
const MIN_INTERVAL: Duration = Duration::from_millis(100);
const INTERVAL: Duration = Duration::from_millis(5000);

/// « Créé récemment » (`Basic.SourceSelect.Recent`).
const RECENT_LABEL: &str = "Créé récemment";
const SCENE_LABEL: &str = "Scène";

/// Ligne de la liste des types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeRow {
    Type {
        id: &'static str,
        name: &'static str,
    },
    /// Titre « Obsolète », ni actif ni sélectionnable.
    DeprecatedTitle,
}

/// `rebuildSourceTypeList` : types triés comme `QListWidget::sortItems`
/// (comparaison des textes affichés, sans la langue), « Scène » parmi eux,
/// « Créé récemment » au-dessus et le titre « Obsolète » au bout (aucun
/// type de Windows n'est obsolète).
pub fn type_rows() -> Vec<TypeRow> {
    let mut types: Vec<(&'static str, &'static str)> = addable().into_iter().map(|(id, _, name)| (id, name)).collect();
    types.push(("scene", SCENE_LABEL));
    types.sort_by(|a, b| a.1.cmp(b.1));
    let mut rows = vec![TypeRow::Type { id: RECENT, name: RECENT_LABEL }];
    rows.extend(types.into_iter().map(|(id, name)| TypeRow::Type { id, name }));
    rows.push(TypeRow::DeprecatedTitle);
    rows
}

/// `getDisplayNameForSourceType`
pub fn display_name(kind: &str) -> &'static str {
    if kind == "scene" {
        return SCENE_LABEL;
    }
    addable().into_iter().find(|(id, _, _)| *id == kind).map_or("", |(_, _, name)| name)
}

/// Une source proposée : UUID, nom, type (non versionné).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Existing {
    pub uuid: String,
    pub name: String,
    pub id: String,
}

/// `refreshSources` puis `updateExistingSources` : les entrées
/// (`obs_enum_sources`, dans leur ordre de création) puis les scènes de la
/// liste ; jamais les groupes. « Créé récemment » : les 16 dernières
/// entrées créées, la plus récente d'abord, sans les scènes.
pub fn existing(l: &Loaded, kind: &str) -> Vec<Existing> {
    let inputs = l.sources.iter().filter(|s| !s.is_scene() && !s.is_group());
    let scenes = l.order.iter().filter_map(|n| l.sources.iter().find(|s| s.is_scene() && &s.name == n));
    let all: Vec<Existing> = inputs
        .chain(scenes)
        .map(|s| Existing { uuid: s.uuid.clone(), name: s.name.clone(), id: s.id.clone() })
        .collect();
    if kind == RECENT {
        all.into_iter().filter(|s| s.id != "scene").rev().take(RECENT_LIMIT).collect()
    } else {
        all.into_iter().filter(|s| s.id == kind).collect()
    }
}

/// Sources choisies (`selectedItems`) et dernier bouton touché
/// (`lastSelectedIndex`, -1 au départ).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub items: Vec<String>,
    last: Option<usize>,
}

impl Selection {
    /// `addSelectedItem`
    fn add(&mut self, list: &[String], uuid: &str) {
        if !self.items.iter().any(|u| u == uuid) {
            self.items.push(uuid.to_owned());
        }
        if let Some(i) = list.iter().position(|u| u == uuid) {
            self.last = Some(i);
        }
    }

    /// `removeSelectedItem`
    fn remove(&mut self, list: &[String], uuid: &str) {
        self.items.retain(|u| u != uuid);
        if let Some(i) = list.iter().position(|u| u == uuid) {
            self.last = Some(i);
        }
    }

    /// `clearSelectedItems`
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// `sourceButtonToggled` : clic sur le bouton `index` des boutons
    /// affichés `list` (qui bascule son état coché).
    pub fn click(&mut self, list: &[String], index: usize, ctrl: bool, shift: bool) {
        let Some(uuid) = list.get(index).cloned() else { return };
        let checked = !self.items.contains(&uuid);
        if shift {
            if !ctrl {
                self.clear();
            }
            let original = self.last;
            let last = original.map_or(-1, |i| i as i64);
            let (start, end) = ((index as i64).min(last), (index as i64).max(last));
            for i in start..=end {
                if let Some(u) = usize::try_from(i).ok().and_then(|i| list.get(i)) {
                    let u = u.clone();
                    self.add(list, &u);
                }
            }
            self.last = original;
        } else if ctrl {
            self.last = Some(index);
            if checked {
                self.add(list, &uuid);
            } else {
                self.remove(list, &uuid);
            }
        } else {
            self.last = Some(index);
            let reselect = self.items.len() > 1;
            self.clear();
            if checked || reselect {
                self.add(list, &uuid);
            }
        }
    }
}

/// `GetScaleAndCenterPos` (`display-helpers.hpp`) : coin et échelle d'une
/// image `base` ajustée et centrée dans `window`.
pub fn scale_and_center(base: (u32, u32), window: (u32, u32)) -> (i32, i32, f32) {
    let (bcx, bcy) = (base.0 as i32, base.1 as i32);
    let (wcx, wcy) = (window.0 as i32, window.1 as i32);
    let window_aspect = f64::from(wcx) / f64::from(wcy);
    let base_aspect = f64::from(bcx) / f64::from(bcy);
    let (scale, new_cx, new_cy);
    if window_aspect > base_aspect {
        scale = wcy as f32 / bcy as f32;
        new_cx = (f64::from(wcy) * base_aspect) as i32;
        new_cy = wcy;
    } else {
        scale = wcx as f32 / bcx as f32;
        new_cx = wcx;
        // `float(windowCX) / baseAspect` : division en double.
        new_cy = (f64::from(wcx) / base_aspect) as i32;
    }
    (wcx / 2 - new_cx / 2, wcy / 2 - new_cy / 2, scale)
}

/// File des vignettes (`ThumbnailManager`), commune à l'application.
pub struct Thumbs {
    /// `updateQueue`, `priorityQueue`
    update: VecDeque<String>,
    priority: VecDeque<String>,
    /// Vignettes affichées (`thumbnailList`).
    items: Vec<String>,
    /// Vignettes qui ont une image (les autres montrent l'icône du type),
    /// gardées après fermeture comme `thumbnailCache`.
    rendered: HashSet<String>,
    interval: Duration,
    /// `elapsedTimer` : remis à zéro quand l'intervalle change.
    since: Instant,
    next: Instant,
}

impl Default for Thumbs {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            update: VecDeque::new(),
            priority: VecDeque::new(),
            items: Vec::new(),
            rendered: HashSet::new(),
            interval: MIN_INTERVAL,
            since: now,
            next: now + MIN_INTERVAL,
        }
    }
}

impl Thumbs {
    /// `updateTickInterval`
    fn set_interval(&mut self, now: Instant, interval: Duration) {
        if self.interval != interval {
            self.interval = interval;
            self.since = now;
            self.next = now + interval;
        }
    }

    pub fn has_image(&self, uuid: &str) -> bool {
        self.rendered.contains(uuid)
    }

    /// Oublie l'image d'une vignette (cible du moteur vidéo disparue).
    pub fn forget(&mut self, uuid: &str) {
        self.rendered.remove(uuid);
    }

    /// Vignettes affichées à cette image : les nouvelles entrent dans la
    /// file (`createThumbnailItem`), celles qui n'ont plus de vue en
    /// sortent (`deleteItemById`).
    pub fn set_views(&mut self, now: Instant, views: &[String]) {
        for u in views {
            if self.items.contains(u) {
                continue;
            }
            self.items.push(u.clone());
            if self.rendered.contains(u) {
                self.update.push_back(u.clone());
            } else {
                self.update.push_front(u.clone());
                self.set_interval(now, MIN_INTERVAL);
            }
        }
        let gone: Vec<String> = self.items.iter().filter(|u| !views.contains(u)).cloned().collect();
        for u in gone {
            self.update.retain(|x| *x != u);
            self.priority.retain(|x| *x != u);
            self.items.retain(|x| *x != u);
        }
    }

    /// `addToPriorityQueue(uuid, true)` (survol) : la vignette passe en
    /// tête et se met à jour aussitôt si le dernier changement de rythme
    /// date de plus de 100 ms.
    pub fn request(&mut self, now: Instant, uuid: &str, update: impl FnMut(&str) -> bool) {
        if self.priority.front().is_some_and(|u| u == uuid) {
            return;
        }
        self.update.retain(|x| x != uuid);
        self.priority.retain(|x| x != uuid);
        self.priority.push_front(uuid.to_owned());
        if now.duration_since(self.since) > MIN_INTERVAL {
            self.next_item(now, 0, update);
        }
    }

    /// Minuterie : une vignette au plus par tic (`updateTick`).
    pub fn tick(&mut self, now: Instant, update: impl FnMut(&str) -> bool) {
        if now < self.next {
            return;
        }
        self.next = now + self.interval;
        self.next_item(now, 0, update);
    }

    /// `updateNextItem` : `update` rend la vignette et dit si elle a pu
    /// l'être (source vidéo affichée, de taille non nulle).
    fn next_item(&mut self, now: Instant, depth: usize, mut update: impl FnMut(&str) -> bool) {
        if self.items.is_empty() {
            return;
        }
        let mut quick = false;
        if let Some(u) = self.priority.pop_front() {
            self.update.push_back(u.clone());
            if update(&u) {
                self.rendered.insert(u);
            } else if depth < self.items.len() {
                return self.next_item(now, depth + 1, update);
            }
        } else if let Some(u) = self.update.pop_front() {
            self.update.push_back(u.clone());
            quick = !self.rendered.contains(&u);
            if update(&u) {
                self.rendered.insert(u);
            } else if depth < self.items.len() {
                return self.next_item(now, depth + 1, update);
            }
        }
        let next = if !self.priority.is_empty() || quick { MIN_INTERVAL } else { INTERVAL };
        self.set_interval(now, next);
    }
}

/// Source glissée depuis le dialogue (`application/x-obs-source-uuid`).
#[derive(Clone, Debug)]
pub struct SourceDrag {
    pub uuid: String,
    pub name: String,
}

/// État du dialogue.
pub struct SourceSelect {
    /// `selectedTypeId`
    pub kind: &'static str,
    pub selection: Selection,
    /// « Rendre la source visible »
    pub visible: bool,
    /// Rectangle de la fenêtre à l'image précédente (dépôt d'un glisser).
    rect: Option<Rect>,
    /// Vignette survolée : la mise à jour n'est demandée qu'à l'entrée du
    /// pointeur (`enterEvent`).
    hovered: Option<String>,
}

impl Default for SourceSelect {
    fn default() -> Self {
        Self { kind: RECENT, selection: Selection::default(), visible: true, rect: None, hovered: None }
    }
}

impl SourceSelect {
    /// `sourceTypeSelected`
    pub fn select_type(&mut self, kind: &'static str) {
        self.selection.clear();
        self.kind = kind;
    }

    /// `createNew` : rien pour « Créé récemment » ni pour les scènes.
    fn create(&self) -> Option<Cmd> {
        if self.kind == RECENT || self.kind == "scene" {
            return None;
        }
        Some(Cmd::CreateSource { type_id: self.kind, visible: self.visible })
    }
}

/// Bord en tirets d'un rectangle (`border: 2px dashed`).
fn dashed_rect(p: &egui::Painter, r: Rect, stroke: Stroke) {
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(egui::Shape::dashed_line(&pts, stroke, 6.0, 4.0));
}

impl App {
    /// Ouvre le dialogue (`AddSourceDialog`) : un dialogue déjà ouvert est
    /// fermé et recréé.
    pub(crate) fn open_add_source(&mut self) {
        self.add_source = Some(SourceSelect::default());
    }

    pub(crate) fn add_source_window(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        // Dépôt d'une source glissée hors du dialogue : ajoutée à la scène
        // (`sourceDropped`), le dialogue reste ouvert.
        // Le glisser part de la fenêtre du dialogue, qui garde la souris.
        let own = crate::fenetre::viewport(egui::Id::unique("ajouter-une-source"));
        let own = if ctx.embed_viewports() { egui::ViewportId::ROOT } else { own };
        if let Some(dlg) = &self.add_source
            && ctx.input_for(own, |i| i.pointer.any_released())
            && let Some(drag) = egui::DragAndDrop::payload::<SourceDrag>(ctx)
        {
            let pos = ctx.input_for(own, |i| i.pointer.latest_pos());
            let inside = matches!((dlg.rect, pos), (Some(r), Some(p)) if r.contains(p));
            egui::DragAndDrop::clear_payload(ctx);
            if !inside && pos.is_some() {
                let visible = dlg.visible;
                self.run(Cmd::AddExisting { uuids: vec![drag.uuid.clone()], visible });
            }
        }
        let Some(dlg) = self.add_source.as_mut() else { return };
        let Ok(l) = self.loaded.as_ref() else {
            self.add_source = None;
            return;
        };
        // Sources disparues : retirées de la sélection (`handleSourceRemoved`).
        dlg.selection.items.retain(|u| l.sources.iter().any(|s| &s.uuid == u));
        let list = existing(l, dlg.kind);
        let uuids: Vec<String> = list.iter().map(|e| e.uuid.clone()).collect();
        let rows = type_rows();
        let mut cmd: Option<Cmd> = None;
        let mut close = false;
        let mut open = true;
        let mut hovered: Option<String> = None;
        let mut visible_views: Vec<String> = Vec::new();
        let video = &mut self.video;
        let thumbs = &mut self.thumbs;
        let resp = crate::fenetre::Window::new("Ajouter une Source")
            .id(egui::Id::unique("ajouter-une-source"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([1040.0, 620.0])
            .min_size([640.0, 420.0])
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                // Tailles fixées sur la place de la fenêtre : le contenu ne la
                // fait jamais grandir.
                let avail = ui.available_size();
                let footer_h = 26.0;
                let gap = 8.0;
                let body_h = (avail.y - footer_h - gap).max(200.0);
                // `stretch="1,4"`, la liste jamais plus étroite que ses noms
                // (`QSizePolicy::Minimum`).
                let widest = rows
                    .iter()
                    .filter_map(|r| match r {
                        TypeRow::Type { name, .. } => Some(*name),
                        TypeRow::DeprecatedTitle => None,
                    })
                    .map(|n| ui.painter().layout_no_wrap(n.to_owned(), text_font(13.0), PARAGRAPH()).size().x)
                    .fold(0.0f32, f32::max);
                let left_w = ((avail.x - gap) / 5.0).max(widest + 56.0);
                let right_w = (avail.x - gap - left_w).max(200.0);
                let down = egui::Layout::top_down(egui::Align::Min);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    // Liste des types (`sourceTypeList`).
                    ui.allocate_ui_with_layout(Vec2::new(left_w, body_h), down, |ui| {
                        egui::Frame::new()
                            .fill(SECTION())
                            .stroke(Stroke::new(1.0, BORDER()))
                            .corner_radius(4.0)
                            .inner_margin(4.0)
                            .show(ui, |ui| {
                                ui.set_width(left_w - 10.0);
                                ui.set_height(body_h - 10.0);
                                egui::ScrollArea::vertical().id_salt("types-de-sources").show(ui, |ui| {
                                    for row in &rows {
                                        type_row(ui, row, dlg, &mut cmd);
                                    }
                                });
                            });
                    });
                    ui.allocate_ui_with_layout(Vec2::new(right_w, body_h), down, |ui| {
                        ui.set_width(right_w);
                        ui.set_height(body_h);
                        {
                            let title = if dlg.kind == RECENT { RECENT_LABEL } else { display_name(dlg.kind) };
                            ui.label(RichText::new(title).font(text_font(15.0)).strong().color(TITLE()));
                            ui.label(
                                RichText::new("Sélectionner les sources à ajouter à la scène actuelle.")
                                    .font(text_font(11.0))
                                    .color(ICON()),
                            );
                            ui.add_space(6.0);
                            let frame_h = (ui.available_height() - 18.0).max(100.0);
                            egui::Frame::new()
                                .fill(SECTION())
                                .stroke(Stroke::new(1.0, BORDER()))
                                .corner_radius(4.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.set_width(right_w - 18.0);
                                    ui.set_height(frame_h);
                                    if dlg.kind != RECENT && dlg.kind != "scene" {
                                        let text = format!("Ajouter un nouveau {}", display_name(dlg.kind));
                                        if create_button(ui, &text).clicked() {
                                            cmd = dlg.create();
                                        }
                                        ui.add_space(4.0);
                                    }
                                    let list_h = (ui.available_height() - 40.0).max(60.0);
                                    if list.is_empty() && dlg.kind != RECENT {
                                        ui.allocate_ui(Vec2::new(ui.available_width(), list_h), |ui| {
                                            ui.centered_and_justified(|ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "Vous n'avez pas encore de sources {} existantes.",
                                                        display_name(dlg.kind)
                                                    ))
                                                    .color(ICON()),
                                                );
                                            });
                                        });
                                    } else {
                                        let scroll = egui::ScrollArea::vertical()
                                            .id_salt("sources-existantes")
                                            .max_height(list_h)
                                            .min_scrolled_height(list_h)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing = Vec2::splat(4.0);
                                                    let mut clicked = None;
                                                    for (i, e) in list.iter().enumerate() {
                                                        let src = l.source(&e.uuid);
                                                        let tex = match (src, video.as_mut()) {
                                                            (Some(s), Some(v)) if thumbs.has_image(&e.uuid) => {
                                                                let t = v.thumbnail(ui.ctx(), l, s, false);
                                                                if t.is_none() {
                                                                    thumbs.forget(&e.uuid);
                                                                }
                                                                t
                                                            }
                                                            _ => None,
                                                        };
                                                        let checked = dlg.selection.items.contains(&e.uuid);
                                                        let r = source_button(ui, e, checked, tex);
                                                        if ui.clip_rect().intersects(r.rect.expand(r.rect.height())) {
                                                            visible_views.push(e.uuid.clone());
                                                        }
                                                        if r.hovered() && !r.dragged() {
                                                            hovered = Some(e.uuid.clone());
                                                        }
                                                        if r.drag_started() {
                                                            egui::DragAndDrop::set_payload(
                                                                ui.ctx(),
                                                                SourceDrag {
                                                                    uuid: e.uuid.clone(),
                                                                    name: e.name.clone(),
                                                                },
                                                            );
                                                        }
                                                        if r.clicked() {
                                                            clicked = Some(i);
                                                        }
                                                    }
                                                    if let Some(i) = clicked {
                                                        let m = ui.input(|i| i.modifiers);
                                                        dlg.selection.click(&uuids, i, m.command, m.shift);
                                                    }
                                                });
                                            });
                                        let _ = scroll;
                                    }
                                    ui.add_space(6.0);
                                    let n = dlg.selection.items.len();
                                    let text = if n > 0 {
                                        format!("Ajouter {n} existant")
                                    } else {
                                        "Ajouter un élément existant".to_owned()
                                    };
                                    let b = egui::Button::new(RichText::new(text).color(TITLE())).fill(PRIMARY());
                                    if ui.add_enabled(n > 0, b).clicked() {
                                        cmd = Some(Cmd::AddExisting {
                                            uuids: dlg.selection.items.clone(),
                                            visible: dlg.visible,
                                        });
                                        close = true;
                                    }
                                });
                        }
                    });
                });
                ui.add_space(6.0);
                egui::Sides::new().show(
                    ui,
                    |ui| {
                        ui.checkbox(&mut dlg.visible, "Rendre la source visible");
                    },
                    |ui| {
                        if ui.button("Fermer").clicked() {
                            close = true;
                        }
                    },
                );
            });
        if let Some(r) = &resp {
            dlg.rect = Some(r.response.rect);
        }
        // Fantôme du glisser (`drag->setPixmap(grab())`).
        if let Some(drag) = egui::DragAndDrop::payload::<SourceDrag>(ctx)
            && let Some(p) = ctx.pointer_interact_pos()
        {
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("glisser-source"));
            let painter = ctx.layer_painter(layer);
            let galley = painter.layout_no_wrap(drag.name.clone(), text_font(13.0), TITLE());
            let r = Rect::from_min_size(p + Vec2::new(12.0, 8.0), galley.size() + Vec2::new(16.0, 10.0));
            painter.rect(r, 4.0, PRIMARY(), Stroke::new(1.0, ACCENT()), egui::StrokeKind::Inside);
            painter.galley(r.min + Vec2::new(8.0, 5.0), galley, TITLE());
        }
        // Vignettes : vues de cette image, survol, puis le tic.
        thumbs.set_views(now, &visible_views);
        let mut render = |uuid: &str| -> bool {
            let Some(src) = l.source(uuid) else { return false };
            // `isVideoSource` : les captures audio gardent leur icône.
            if matches!(
                src.id.as_str(),
                "wasapi_input_capture" | "wasapi_output_capture" | "wasapi_process_output_capture"
            ) {
                return false;
            }
            video.as_mut().is_some_and(|v| v.thumbnail(ctx, l, src, true).is_some())
        };
        if hovered != dlg.hovered {
            if let Some(u) = &hovered {
                thumbs.request(now, u, &mut render);
            }
            dlg.hovered = hovered;
        }
        thumbs.tick(now, &mut render);
        ctx.request_repaint_after(MIN_INTERVAL);
        let create = matches!(cmd, Some(Cmd::CreateSource { .. }));
        if !open || close || create {
            self.add_source = None;
        }
        if let Some(c) = cmd {
            self.run(c);
        }
    }
}

/// Une ligne de la liste des types ; double-clic : `createNew`.
fn type_row(ui: &mut egui::Ui, row: &TypeRow, dlg: &mut SourceSelect, cmd: &mut Option<Cmd>) {
    let width = ui.available_width();
    match *row {
        TypeRow::DeprecatedTitle => {
            let (r, _) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::hover());
            ui.painter().text(
                r.left_center() + Vec2::new(8.0, 0.0),
                egui::Align2::LEFT_CENTER,
                "Obsolète",
                text_font(13.0),
                ICON().gamma_multiply(0.6),
            );
        }
        TypeRow::Type { id, name } => {
            let selected = dlg.kind == id;
            let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, name));
            let fill = if selected {
                PRIMARY()
            } else if resp.hovered() {
                HOVER_BG()
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(r, 3.0, fill);
            let mut x = r.left() + 8.0;
            // « Créé récemment » n'a pas d'icône.
            if id != RECENT {
                ui.painter().text(
                    Pos2::new(x, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    crate::docks::source_icon(id),
                    text_font(14.0),
                    PARAGRAPH(),
                );
                x += 22.0;
            }
            ui.painter().text(
                Pos2::new(x, r.center().y),
                egui::Align2::LEFT_CENTER,
                name,
                text_font(13.0),
                if selected { TITLE() } else { PARAGRAPH() },
            );
            if resp.clicked() || resp.double_clicked() {
                if dlg.kind != id {
                    dlg.select_type(id);
                } else {
                    dlg.selection.clear();
                }
            }
            if resp.double_clicked() {
                *cmd = dlg.create();
            }
        }
    }
}

/// « Ajouter un nouveau … » (`btn-create-new` : fond transparent, bord en
/// tirets).
fn create_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    // `qproperty-icon: plus.svg` devant le texte.
    let galley = ui.painter().layout_no_wrap(format!("{}  {text}", icon::PLUS), text_font(13.0), PARAGRAPH());
    let size = Vec2::new(galley.size().x + 32.0, galley.size().y + 16.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let color = if resp.hovered() { ACCENT() } else { BUTTON() };
    dashed_rect(ui.painter(), r.shrink(1.0), Stroke::new(2.0, color));
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, PARAGRAPH());
    resp
}

/// `SourceSelectButton` : vignette 160 × 90 et nom, case à cocher.
fn source_button(ui: &mut egui::Ui, e: &Existing, checked: bool, tex: Option<egui::TextureId>) -> egui::Response {
    let pad = Vec2::new(5.0, 4.0);
    let label_h = 26.0;
    let size = Vec2::new(SHOWN.x + 2.0 * pad.x, pad.y + 2.0 + SHOWN.y + label_h + pad.y);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, checked, &e.name));
    let p = ui.painter();
    let (fill, border) = if resp.is_pointer_button_down_on() {
        (BUTTON_DOWN(), BUTTON_BG())
    } else if checked {
        (PRIMARY(), ACCENT())
    } else if resp.hovered() {
        (HOVER_BG(), ACCENT())
    } else {
        (TITLE_BAR(), BUTTON())
    };
    p.rect(r, 4.0, fill, Stroke::new(1.0, border), egui::StrokeKind::Inside);
    let img = Rect::from_min_size(r.min + Vec2::new(pad.x, pad.y + 2.0), SHOWN);
    p.rect_filled(img, 4.0, SECTION());
    match tex {
        Some(id) => {
            p.image(id, img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        // `getDefaultThumbnail` : l'icône du type, 90 px sur 320 × 180.
        None => {
            p.text(
                img.center(),
                egui::Align2::CENTER_CENTER,
                crate::docks::source_icon(&e.id),
                text_font(40.0),
                PARAGRAPH(),
            );
        }
    }
    let label = Rect::from_min_size(Pos2::new(r.left() + pad.x, img.bottom()), Vec2::new(SHOWN.x, label_h));
    let mut job = egui::text::LayoutJob::simple_singleline(e.name.clone(), text_font(13.0), PARAGRAPH());
    job.wrap = egui::text::TextWrapping::truncate_at_width(SHOWN.x);
    let galley = p.layout_job(job);
    p.galley(
        Pos2::new(label.center().x - galley.size().x / 2.0, label.center().y - galley.size().y / 2.0),
        galley,
        PARAGRAPH(),
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("u{i}")).collect()
    }

    #[test]
    fn liste_des_types_dans_l_ordre_d_obs() {
        let rows = type_rows();
        let names: Vec<&str> = rows
            .iter()
            .map(|r| match r {
                TypeRow::Type { name, .. } => *name,
                TypeRow::DeprecatedTitle => "Obsolète",
            })
            .collect();
        assert_eq!(
            names,
            [
                "Créé récemment",
                "Capture audio (entrée)",
                "Capture audio (sortie)",
                "Capture audio de l'application (BÊTA)",
                "Capture d'écran",
                "Capture de fenêtre",
                "Capture de jeu",
                // Module réécrit (`stroke_glow.rs`).
                "Contour",
                "Couleur",
                "Diaporama",
                // Module réécrit (`gradient_source.rs`).
                "Gradient",
                "Image",
                "Lueur",
                "Média",
                "Navigateur web",
                "Ombre",
                "Périphérique de capture vidéo",
                // Module réécrit (`replay_source.rs`).
                "Replay Source",
                "Scène",
                // Module réécrit (`source_clone.rs`).
                "Source Clone",
                "Source de sortie",
                "Texte (GDI+)",
                "Vidéo VLC",
                "Obsolète",
            ]
        );
    }

    #[test]
    fn selection_comme_sourcebuttontoggled() {
        let l = ids(6);
        let mut s = Selection::default();
        // Clic simple : une seule source.
        s.click(&l, 1, false, false);
        assert_eq!(s.items, ["u1"]);
        s.click(&l, 3, false, false);
        assert_eq!(s.items, ["u3"]);
        // Reclic sur la seule choisie : plus rien.
        s.click(&l, 3, false, false);
        assert!(s.items.is_empty());
        // Ctrl : ajoute et retire.
        s.click(&l, 0, true, false);
        s.click(&l, 2, true, false);
        assert_eq!(s.items, ["u0", "u2"]);
        s.click(&l, 0, true, false);
        assert_eq!(s.items, ["u2"]);
        // Maj : plage depuis le dernier bouton touché (0, celui du Ctrl).
        s.click(&l, 4, false, true);
        assert_eq!(s.items, ["u0", "u1", "u2", "u3", "u4"]);
        // Le point de départ de la plage ne bouge pas.
        s.click(&l, 1, false, true);
        assert_eq!(s.items, ["u0", "u1"]);
        // Clic simple sur une source déjà choisie parmi plusieurs : elle
        // reste seule choisie.
        s.click(&l, 1, false, false);
        assert_eq!(s.items, ["u1"]);
        // Ctrl+Maj : la plage s'ajoute.
        s.click(&l, 5, true, false);
        s.click(&l, 3, true, true);
        assert_eq!(s.items, ["u1", "u5", "u3", "u4"]);
        // Maj sans bouton touché auparavant : depuis le premier.
        let mut s = Selection::default();
        s.click(&l, 2, false, true);
        assert_eq!(s.items, ["u0", "u1", "u2"]);
    }

    #[test]
    fn centrage_des_vignettes() {
        // 1920 × 1080 dans 320 × 180 : pleine taille.
        assert_eq!(scale_and_center((1920, 1080), (320, 180)), (0, 0, 1.0 / 6.0));
        // Portrait : bandes sur les côtés.
        let (x, y, s) = scale_and_center((1080, 1920), (320, 180));
        assert_eq!((x, y), (160 - 50, 0));
        assert!((s - 180.0 / 1920.0).abs() < 1e-7);
        // Image carrée de 400.
        assert_eq!(scale_and_center((400, 400), (320, 180)), (70, 0, 0.45));
    }

    #[test]
    fn file_des_vignettes() {
        let mut q = Thumbs::default();
        let t0 = q.since;
        let views: Vec<String> = ids(3);
        q.set_views(t0, &views);
        let mut done = Vec::new();
        // Toutes sans image : une par 100 ms, la dernière entrée d'abord.
        q.tick(t0 + MIN_INTERVAL, |u| {
            done.push(u.to_owned());
            true
        });
        assert_eq!(done, ["u2"]);
        q.tick(t0 + MIN_INTERVAL + Duration::from_millis(50), |_| panic!("trop tôt"));
        q.tick(t0 + MIN_INTERVAL * 2, |u| {
            done.push(u.to_owned());
            true
        });
        q.tick(t0 + MIN_INTERVAL * 3, |u| {
            done.push(u.to_owned());
            true
        });
        assert_eq!(done, ["u2", "u1", "u0"]);
        // Toutes rendues : le tic suivant passe à 5 s.
        let t = t0 + MIN_INTERVAL * 4;
        q.tick(t, |_| true);
        assert_eq!(q.interval, INTERVAL);
        q.tick(t + Duration::from_millis(4000), |_| panic!("5 s entre deux mises à jour"));
        // Survol : mise à jour immédiate.
        let mut got = None;
        q.request(t + Duration::from_millis(4100), "u1", |u| {
            got = Some(u.to_owned());
            true
        });
        assert_eq!(got.as_deref(), Some("u1"));
        // Une source sans image possible est sautée.
        let mut seen = Vec::new();
        q.next_item(t, 0, |u| {
            seen.push(u.to_owned());
            u != seen[0]
        });
        assert_eq!(seen.len(), 2);
        // Vues fermées : la file se vide, les images restent connues.
        q.set_views(t, &[]);
        assert!(q.update.is_empty() && q.items.is_empty());
        assert!(q.has_image("u0"));
    }
}
