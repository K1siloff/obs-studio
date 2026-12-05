//! Transformer un élément comme dans OBS : menu Édition > Transformer (et
//! clic droit), fenêtre « Modification de la transformation », barre de
//! l'élément modifiable, souris dans l'aperçu (déplacer avec magnétisme,
//! étirer par les poignées, rogner avec Alt, tourner par la poignée du
//! haut) et flèches du clavier. Les calculs sont ceux d'OBS, portés dans
//! `obs_scene::ops`.

use crate::App;
use crate::edit::Cmd;
use crate::theme::*;
use eframe::egui::{self, Align, Color32, Layout, Pos2, RichText, Shape, Stroke};
use egui_phosphor::regular as icon;
use obs_config::{Config, OpenType};
use obs_data::Vec2;
use obs_scene::ops::{
    Center, CopiedTransform, Grab, GrabKind, Guide, HANDLES, ITEM_BOTTOM, ITEM_LEFT, ITEM_RIGHT, ITEM_TOP, Snapping,
};
use obs_scene::{Affine2, Alignment, BoundsType, Canvas, SceneItem};
use std::path::Path;

/// Une transformation du menu (`OBSBasic_SceneItems.cpp`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TOp {
    Reset,
    Rotate(f32),
    /// `true` : horizontalement.
    Flip(bool),
    Fit,
    Stretch,
    Center(Center),
    Paste,
    /// Flèches du clavier (`OBSBasic::Nudge`).
    Nudge(f32, f32),
}

impl TOp {
    /// Il faut connaître la taille de la source (coin englobant).
    fn needs_size(self) -> bool {
        matches!(self, TOp::Rotate(_) | TOp::Flip(_) | TOp::Center(_))
    }

    /// Nom de l'action dans l'historique (`Undo.Transform.*` d'OBS).
    fn label(self, scene: &str) -> String {
        let what = match self {
            TOp::Reset => "Réinitialisation de la transformation",
            TOp::Rotate(_) => "Rotation",
            TOp::Flip(true) => "Retournement horizontal",
            TOp::Flip(false) => "Retournement vertical",
            TOp::Fit => "Ajuster à l'écran",
            TOp::Stretch => "Étirer à l'écran",
            TOp::Center(Center::Both) => "Centrer sur l'écran",
            TOp::Center(Center::Vertical) => "Centrer verticalement à l'écran",
            TOp::Center(Center::Horizontal) => "Centrer horizontalement à l'écran",
            TOp::Paste => "Coller la transformation",
            TOp::Nudge(..) => "Transformer la source",
        };
        format!("{what} dans « {scene} »")
    }
}

/// L'élément visé : scène (ou groupe), numéro, source.
pub type Target = (String, i64, String);

/// Ce que la souris tient dans l'aperçu.
pub struct PreviewDrag {
    pub scene: String,
    pub id: i64,
    pub uuid: String,
    label: String,
    canvas: Canvas,
    /// Canevas principal vers le canevas de la scène de l'élément.
    parent_inv: Affine2,
    /// Élément du premier niveau : magnétisme et guides.
    top: bool,
    hold: Hold,
}

enum Hold {
    Move { start: Vec2, last: Vec2 },
    Stretch(Grab),
    Crop(Grab),
    Rotate(Grab),
}

/// Champ numérique de la fenêtre Transformer.
fn dv(v: &mut f32) -> egui::DragValue<'_> {
    egui::DragValue::new(v).speed(1.0).max_decimals(4)
}

/// Inverse d'une transformation affine (`None` si elle écrase le plan).
pub fn inverse(m: &Affine2) -> Option<Affine2> {
    let det = m.a * m.d - m.b * m.c;
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m.d / det, -m.b / det, -m.c / det, m.a / det);
    Some(Affine2 { a, b, c, d, tx: -(m.tx * a + m.ty * c), ty: -(m.tx * b + m.ty * d) })
}

/// Réglages de magnétisme de `user.ini` (`[BasicWindow]`), sinon ceux
/// d'OBS par défaut.
pub fn snapping(dir: Option<&Path>) -> Snapping {
    let mut s = Snapping::default();
    let Some(dir) = dir else { return s };
    let Ok(c) = Config::open(dir.join("user.ini"), OpenType::Existing) else { return s };
    let has = |k: &str| c.get_string("BasicWindow", k).is_some();
    if has("SnappingEnabled") {
        s.enabled = c.get_bool("BasicWindow", "SnappingEnabled");
    }
    if has("ScreenSnapping") {
        s.screen = c.get_bool("BasicWindow", "ScreenSnapping");
    }
    if has("SourceSnapping") {
        s.sources = c.get_bool("BasicWindow", "SourceSnapping");
    }
    if has("CenterSnapping") {
        s.center = c.get_bool("BasicWindow", "CenterSnapping");
    }
    if has("SnapDistance") {
        s.distance = c.get_double("BasicWindow", "SnapDistance") as f32;
    }
    s
}

const ALIGNS: [(u32, &str); 9] = [
    (Alignment::TOP.0 | Alignment::LEFT.0, "En haut à gauche"),
    (Alignment::TOP.0, "Centrer en haut"),
    (Alignment::TOP.0 | Alignment::RIGHT.0, "En haut à droite"),
    (Alignment::LEFT.0, "Centrer à gauche"),
    (0, "Centrer"),
    (Alignment::RIGHT.0, "Centrer à droite"),
    (Alignment::BOTTOM.0 | Alignment::LEFT.0, "En bas à gauche"),
    (Alignment::BOTTOM.0, "Centrer en bas"),
    (Alignment::BOTTOM.0 | Alignment::RIGHT.0, "En bas à droite"),
];

const BOUNDS: [(BoundsType, &str); 7] = [
    (BoundsType::None, "Aucun cadre"),
    (BoundsType::Stretch, "Étirer"),
    (BoundsType::ScaleInner, "Ajuster"),
    (BoundsType::ScaleOuter, "Remplir"),
    (BoundsType::ScaleToWidth, "Remplir la largeur"),
    (BoundsType::ScaleToHeight, "Remplir la hauteur"),
    (BoundsType::MaxOnly, "Taille maximale uniquement"),
];

fn align_label(a: Alignment) -> &'static str {
    ALIGNS.iter().find(|(v, _)| *v == a.0).map_or("En haut à gauche", |(_, l)| l)
}

/// Sous-menu Transformer (menu Édition et clic droit d'une source).
pub fn transform_menu(ui: &mut egui::Ui, target: Option<Target>, can_paste: bool, cmd: &mut Option<Cmd>) {
    ui.set_min_width(290.0);
    let on = target.is_some();
    let mut item = |ui: &mut egui::Ui, text: &str, keys: &str, enabled: bool, c: &dyn Fn(Target) -> Cmd| {
        let b = egui::Button::new(text);
        let b = if keys.is_empty() { b } else { b.shortcut_text(keys) };
        if ui.add_enabled(enabled, b).clicked()
            && let Some(t) = target.clone()
        {
            *cmd = Some(c(t));
        }
    };
    let op = |o: TOp| move |(scene, id, uuid): Target| Cmd::Transform { scene, id, uuid, op: o };
    item(ui, "Éditer la transformation…", "Ctrl+E", on, &|_| Cmd::EditTransform);
    item(ui, "Copier la transformation", "Ctrl+Maj+C", on, &|(scene, id, _)| Cmd::CopyTransform { scene, id });
    item(ui, "Coller la transformation", "Ctrl+Maj+V", on && can_paste, &op(TOp::Paste));
    item(ui, "Réinitialiser la transformation", "Ctrl+R", on, &op(TOp::Reset));
    ui.separator();
    item(ui, "Rotation de 90° sens horaire", "", on, &op(TOp::Rotate(90.0)));
    item(ui, "Rotation de 90° sens antihoraire", "", on, &op(TOp::Rotate(-90.0)));
    item(ui, "Rotation de 180°", "", on, &op(TOp::Rotate(180.0)));
    ui.separator();
    item(ui, "Inverser horizontalement", "", on, &op(TOp::Flip(true)));
    item(ui, "Inverser verticalement", "", on, &op(TOp::Flip(false)));
    ui.separator();
    item(ui, "Adapter à l'écran", "Ctrl+F", on, &op(TOp::Fit));
    item(ui, "Étirer à l'écran", "Ctrl+S", on, &op(TOp::Stretch));
    item(ui, "Centrer à l'écran", "Ctrl+D", on, &op(TOp::Center(Center::Both)));
    item(ui, "Centrer verticalement", "", on, &op(TOp::Center(Center::Vertical)));
    item(ui, "Centrer horizontalement", "", on, &op(TOp::Center(Center::Horizontal)));
}

impl App {
    /// Élément `id` de la scène (ou du groupe) `scene`, avec son canevas.
    pub(crate) fn item_at(&self, scene: &str, id: i64) -> Option<(SceneItem, Canvas)> {
        let l = self.loaded.as_ref().ok()?;
        let (_, s) = l.scene_or_group(scene)?;
        let canvas = s.canvas(l.base);
        s.items.iter().find(|i| i.id == id).map(|i| (i.clone(), canvas))
    }

    /// Nombre de filtres de la source choisie.
    pub(crate) fn selected_filters(&self) -> usize {
        let (Ok(l), Some(u)) = (&self.loaded, &self.selected) else { return 0 };
        l.source(u).map_or(0, |s| s.filters.len())
    }

    /// Élément choisi, avec la source, pour les menus.
    pub(crate) fn target(&self) -> Option<Target> {
        let (scene, id, _) = self.selected_item()?;
        Some((scene, id, self.selected.clone()?))
    }

    /// Taille de la source : connue si elle a été dessinée ; pour un
    /// élément avec cadre, le cadre suffit aux calculs.
    fn size_for(&self, uuid: &str, item: &SceneItem) -> Option<(u32, u32)> {
        self.sizes.get(uuid).copied().or((item.bounds_type != BoundsType::None).then_some((1, 1)))
    }

    /// Applique une transformation du menu ; rend `true` si la collection
    /// a changé.
    pub(crate) fn apply_transform(&mut self, scene: &str, id: i64, uuid: &str, op: TOp) -> bool {
        let Some((item, _)) = self.item_at(scene, id) else { return false };
        let Ok(base) = self.loaded.as_ref().map(|l| l.base) else { return false };
        if item.locked {
            self.notify(format!("« {} » est verrouillé : déverrouille-le pour le transformer.", item.name));
            return false;
        }
        let size = self.size_for(uuid, &item);
        if op.needs_size() && size.is_none() {
            self.notify(format!(
                "Taille de « {} » inconnue tant que le moteur vidéo n'est pas porté : utilise un cadre (Ctrl+E).",
                item.name
            ));
            return false;
        }
        let copied = self.copied_transform;
        if op == TOp::Paste && copied.is_none() {
            return false;
        }
        let label = op.label(&self.scene);
        let sz = size.unwrap_or((0, 0));
        let screen = Vec2::new(base.width as f32, base.height as f32);
        let mut sized = true;
        let Some(doc) = self.doc.as_mut() else { return false };
        let changed = doc.edit_item(&label, scene, id, |it, c| match op {
            TOp::Reset => it.reset_transform(c),
            TOp::Rotate(d) => it.rotate_by(d, c, sz),
            TOp::Flip(h) => it.multiply_scale(if h { Vec2::new(-1.0, 1.0) } else { Vec2::new(1.0, -1.0) }, c, sz),
            TOp::Fit => it.align_to_screen(BoundsType::ScaleInner, screen, c),
            TOp::Stretch => it.align_to_screen(BoundsType::Stretch, screen, c),
            TOp::Center(k) => sized = it.center_on_screen(k, screen, c, sz),
            TOp::Paste => {
                if let Some(t) = &copied {
                    it.paste_transform(t, c);
                }
            }
            TOp::Nudge(x, y) => it.move_by(Vec2::new(x, y), c),
        });
        if !sized {
            self.notify(format!("« {} » n'a pas de taille : rien à centrer.", item.name));
        }
        changed
    }

    /// `on_actionCopyTransform_triggered`
    pub(crate) fn copy_transform(&mut self, scene: &str, id: i64) {
        if let Some((item, canvas)) = self.item_at(scene, id) {
            self.copied_transform = Some(CopiedTransform { info: item.info(canvas), crop: item.crop });
            self.notify(format!("Transformation de « {} » copiée.", item.name));
        }
    }

    // ------------------------------------------------------------ aperçu

    /// Souris dans l'aperçu, après son dessin : choisir, déplacer, étirer,
    /// rogner, tourner. `screen` : canevas principal vers l'écran.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn preview_mouse(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        screen: Affine2,
        hits: &[(String, [Pos2; 4])],
        frame: Option<Affine2>,
        parent: Option<(Affine2, Canvas)>,
        boxes: &[(String, Vec2, Vec2)],
    ) {
        let Some(screen_inv) = inverse(&screen) else { return };
        let to_canvas = |p: Pos2| {
            let (x, y) = screen_inv.apply(p.x, p.y);
            Vec2::new(x, y)
        };
        let to_screen = |m: &Affine2, x: f32, y: f32| {
            let (x, y) = m.then(&screen).apply(x, y);
            Pos2::new(x, y)
        };
        let painter = ui.painter_at(resp.rect);
        let ctx = ui.ctx().clone();
        let mods = ui.input(|i| i.modifiers);

        // L'élément choisi, s'il peut être transformé à la souris.
        let sel = self.selected_item().and_then(|(scene, id, _)| {
            let uuid = self.selected.clone()?;
            let (item, canvas) = self.item_at(&scene, id)?;
            Some((scene, id, uuid, item, canvas))
        });
        let editable = |item: &SceneItem| self.doc.is_some() && !item.locked;

        // Poignées à l'écran : les huit du cadre, puis celle de rotation.
        let mut handles: Vec<(Pos2, Option<u32>)> = Vec::new();
        if let (Some(f), Some((_, _, _, item, canvas))) = (frame, &sel)
            && editable(item)
        {
            for (x, y, flags) in HANDLES {
                handles.push((to_screen(&f, x, y), Some(flags)));
            }
            let s = item.canvas_scale(*canvas);
            let inv_y = s.y < 0.0 && item.bounds_type == BoundsType::None;
            let top = to_screen(&f, 0.5, if inv_y { 1.0 } else { 0.0 });
            let mid = to_screen(&f, 0.5, 0.5);
            let dir = (top - mid).normalized();
            let dir = if dir.is_finite() && dir.length() > 0.5 {
                dir
            } else {
                let r = item.rot.to_radians();
                egui::vec2(r.sin(), -r.cos())
            };
            let knob = top + dir * 22.0;
            painter.line_segment([top, knob], Stroke::new(1.5, ACCENT));
            handles.push((knob, None));
        }
        let near = |p: Pos2| {
            handles
                .iter()
                .enumerate()
                .map(|(i, (h, _))| (i, h.distance(p)))
                .filter(|(_, d)| *d < 9.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        let hover = resp.hover_pos();
        let hovered_handle = if self.pdrag.is_none() { hover.and_then(near) } else { None };
        // Poignées animées : elles grossissent au survol.
        for (i, (p, flags)) in handles.iter().enumerate() {
            let t = fade(&ctx, resp.id.with(("poignee", i)), hovered_handle == Some(i), HOVER_TIME);
            if flags.is_some() {
                let s = 7.0 + 4.0 * t;
                painter.rect_filled(egui::Rect::from_center_size(*p, egui::vec2(s, s)), 1.0, ACCENT);
                painter.rect_stroke(
                    egui::Rect::from_center_size(*p, egui::vec2(s, s)),
                    1.0,
                    Stroke::new(1.0, mix(ACCENT, Color32::WHITE, t)),
                    egui::StrokeKind::Outside,
                );
            } else {
                painter.circle_filled(*p, 5.0 + 2.0 * t, mix(ACCENT, ACCENT_LIGHT, t));
            }
        }

        // Curseur.
        if let Some(i) = hovered_handle {
            let cursor = match handles[i].1 {
                None => egui::CursorIcon::Alias,
                Some(f) if f == ITEM_TOP | ITEM_LEFT || f == ITEM_BOTTOM | ITEM_RIGHT => egui::CursorIcon::ResizeNwSe,
                Some(f) if f == ITEM_TOP | ITEM_RIGHT || f == ITEM_BOTTOM | ITEM_LEFT => egui::CursorIcon::ResizeNeSw,
                Some(f) if f == ITEM_TOP || f == ITEM_BOTTOM => egui::CursorIcon::ResizeVertical,
                Some(_) => egui::CursorIcon::ResizeHorizontal,
            };
            ctx.set_cursor_icon(cursor);
        } else if let Some(d) = &self.pdrag {
            ctx.set_cursor_icon(match d.hold {
                Hold::Move { .. } => egui::CursorIcon::Grabbing,
                Hold::Rotate(_) => egui::CursorIcon::Alias,
                _ => egui::CursorIcon::Crosshair,
            });
        } else if let (Some(h), Some(f), Some((_, _, _, item, _))) = (hover, frame, &sel)
            && editable(item)
        {
            let q = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| to_screen(&f, x, y));
            if crate::preview::quad_contains(&q, h) {
                ctx.set_cursor_icon(egui::CursorIcon::Grab);
            }
        }

        // Début : poignée, élément choisi, ou élément sous la souris.
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let origin = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            let Some(o) = origin else { return };
            let p0 = to_canvas(o);
            let mut start = None;
            if let (Some(i), Some((scene, id, uuid, item, canvas))) = (near(o), &sel) {
                let kind = match handles[i].1 {
                    Some(f) => GrabKind::Stretch(f),
                    None => GrabKind::Rotate,
                };
                let size = self.sizes.get(uuid).copied();
                if let (Some(g), Some((par, _))) = (Grab::new(item, *canvas, size, kind), parent) {
                    let (hold, what) = match kind {
                        GrabKind::Rotate => (Hold::Rotate(g), "Rotation"),
                        _ if mods.alt => (Hold::Crop(g), "Rognage"),
                        _ => (Hold::Stretch(g), "Redimensionnement"),
                    };
                    start = Some((scene.clone(), *id, uuid.clone(), what, *canvas, par, hold));
                }
            }
            if start.is_none()
                && let (Some(f), Some((scene, id, uuid, item, canvas)), Some((par, _))) = (frame, &sel, parent)
                && editable(item)
            {
                let q = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| to_screen(&f, x, y));
                if crate::preview::quad_contains(&q, o) {
                    start = Some((
                        scene.clone(),
                        *id,
                        uuid.clone(),
                        "Déplacement",
                        *canvas,
                        par,
                        Hold::Move { start: Vec2::default(), last: Vec2::default() },
                    ));
                }
            }
            if start.is_none() {
                // Élément du premier niveau sous la souris : choisi, puis déplacé.
                let top = hits.iter().rev().find(|(_, q)| crate::preview::quad_contains(q, o)).map(|(u, _)| u.clone());
                self.selected = top.clone();
                if let Some(u) = top
                    && let Some((scene, id, _)) = self.selected_item()
                    && let Some((item, canvas)) = self.item_at(&scene, id)
                    && editable(&item)
                {
                    start = Some((
                        scene,
                        id,
                        u,
                        "Déplacement",
                        canvas,
                        Affine2::IDENTITY,
                        Hold::Move { start: Vec2::default(), last: Vec2::default() },
                    ));
                }
            }
            if let Some((scene, id, uuid, what, canvas, par, mut hold)) = start
                && let Some(par_inv) = inverse(&par)
            {
                let (x, y) = par_inv.apply(p0.x, p0.y);
                if let Hold::Move { start, .. } = &mut hold {
                    *start = Vec2::new(x, y);
                }
                if let Some(d) = self.doc.as_mut() {
                    d.new_step();
                }
                let top = par == Affine2::IDENTITY;
                let label = format!("{what} dans « {} »", self.scene);
                self.pdrag = Some(PreviewDrag { scene, id, uuid, label, canvas, parent_inv: par_inv, top, hold });
            }
        }

        // Pendant le glisser.
        if let Some(d) = &mut self.pdrag
            && let Some(p) = resp.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos()))
            && resp.dragged()
        {
            let pc = to_canvas(p);
            let (x, y) = d.parent_inv.apply(pc.x, pc.y);
            let p = Vec2::new(x, y);
            let base = self.loaded.as_ref().map(|l| l.base).unwrap_or(d.canvas);
            let screen_size = Vec2::new(base.width as f32, base.height as f32);
            // Distance d'aimantation : pixels de l'aperçu ramenés au canevas.
            let clamp = self.snapping.distance / (screen.a * ctx.pixels_per_point()).max(1e-3);
            let snap = if d.top { self.snapping } else { Snapping { enabled: false, ..self.snapping } };
            let mut guides: Vec<Guide> = Vec::new();
            let size = self.sizes.get(&d.uuid).copied();
            let (shift, ctrl) = (mods.shift, mods.ctrl || mods.command);
            let others: Vec<(Vec2, Vec2)> =
                boxes.iter().filter(|(u, _, _)| *u != d.uuid).map(|(_, a, b)| (*a, *b)).collect();
            let current = self.loaded.as_ref().ok().and_then(|l| {
                let (_, s) = l.scene_or_group(&d.scene)?;
                s.items.iter().find(|i| i.id == d.id).cloned()
            });
            if let (Some(doc), Some(cur)) = (self.doc.as_mut(), current) {
                match &mut d.hold {
                    Hold::Move { start, last } => {
                        let offset = Vec2::new(p.x - start.x, p.y - start.y);
                        let mut mv = Vec2::new(offset.x - last.x, offset.y - last.y);
                        if !ctrl {
                            let sz = size.unwrap_or((0, 0));
                            let (tl, br) = cur.item_box(d.canvas, sz);
                            mv = obs_scene::ops::snap_movement(
                                mv,
                                tl,
                                br,
                                &others,
                                screen_size,
                                &snap,
                                clamp,
                                &mut guides,
                            );
                        }
                        *last = Vec2::new(last.x + mv.x, last.y + mv.y);
                        doc.edit_item(&d.label, &d.scene, d.id, |it, c| it.move_by(mv, c));
                    }
                    Hold::Stretch(g) => {
                        doc.edit_item(&d.label, &d.scene, d.id, |it, c| {
                            g.stretch(it, c, p, shift, ctrl, screen_size, &snap, clamp, &mut guides);
                        });
                    }
                    Hold::Crop(g) => {
                        doc.edit_item(&d.label, &d.scene, d.id, |it, c| g.crop(it, c, p));
                    }
                    Hold::Rotate(g) => {
                        doc.edit_item(&d.label, &d.scene, d.id, |it, c| g.rotate(it, c, p, shift, ctrl));
                    }
                }
                doc.hold();
            }
            self.guides = guides;
            self.refresh();
            ctx.request_repaint();
        }
        if self.pdrag.is_some() && (resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down())) {
            self.pdrag = None;
            self.guides.clear();
        }

        // Guides de magnétisme, en pointillés.
        for (a, b) in &self.guides {
            let (pa, pb) = (to_screen(&Affine2::IDENTITY, a.x, a.y), to_screen(&Affine2::IDENTITY, b.x, b.y));
            painter.extend(Shape::dashed_line(&[pa, pb], Stroke::new(1.0, WARNING), 6.0, 4.0));
        }
    }

    // ---------------------------------------------- champs de transformation

    /// Champs modifiables de la barre de l'élément : position, taille,
    /// rotation. Rend la nouvelle transformation si elle a changé.
    pub(crate) fn transform_fields(
        ui: &mut egui::Ui,
        item: &SceneItem,
        canvas: Canvas,
        size: Option<(u32, u32)>,
    ) -> Option<obs_scene::ops::TransformInfo> {
        let mut info = item.info(canvas);
        let before = info;
        let label = |ui: &mut egui::Ui, t: &str| {
            ui.label(RichText::new(t).size(12.0).color(ICON));
        };
        let drag = |ui: &mut egui::Ui, v: &mut f32, suffix: &str, name: &str| {
            ui.add(egui::DragValue::new(v).speed(1.0).max_decimals(1).suffix(suffix)).on_hover_text(name).changed()
        };
        label(ui, "Position");
        drag(ui, &mut info.pos.x, " px", "Position X");
        drag(ui, &mut info.pos.y, " px", "Position Y");
        ui.add_space(10.0);
        if info.bounds_type != BoundsType::None {
            label(ui, "Cadre");
            drag(ui, &mut info.bounds.x, " px", "Largeur du cadre");
            drag(ui, &mut info.bounds.y, " px", "Hauteur du cadre");
        } else if let Some((w, h)) = size.filter(|(w, h)| *w > 0 && *h > 0) {
            label(ui, "Taille");
            let (mut sw, mut sh) = (info.scale.x * w as f32, info.scale.y * h as f32);
            if drag(ui, &mut sw, " px", "Largeur") {
                info.scale.x = (f64::from(sw) / f64::from(w)) as f32;
            }
            if drag(ui, &mut sh, " px", "Hauteur") {
                info.scale.y = (f64::from(sh) / f64::from(h)) as f32;
            }
        } else {
            label(ui, "Taille");
            ui.label(RichText::new("inconnue sans moteur vidéo").size(12.0).color(PARAGRAPH))
                .on_hover_text("Ajoute un cadre (Ctrl+E) pour lui donner une taille.");
        }
        ui.add_space(10.0);
        label(ui, "Rotation");
        ui.add(egui::DragValue::new(&mut info.rot).speed(0.5).max_decimals(2).suffix(" °").range(-360.0..=360.0))
            .on_hover_text("Rotation");
        (info != before).then_some(info)
    }

    /// Fenêtre « Modification de la transformation » (`OBSBasicTransform`)
    /// pour l'élément choisi.
    pub(crate) fn transform_window(&mut self, ctx: &egui::Context) {
        if !self.transform_open {
            return;
        }
        let target = self.target();
        let data = target.as_ref().and_then(|(scene, id, uuid)| {
            let (item, canvas) = self.item_at(scene, *id)?;
            Some((scene.clone(), *id, uuid.clone(), item, canvas))
        });
        let title = match &data {
            Some((_, _, _, item, _)) => format!("Transformation de « {} »", item.name),
            None => "Modification de la transformation".to_owned(),
        };
        let mut open = true;
        let mut change: Option<(SceneItem, &'static str)> = None;
        let mut reset = false;
        let mut close = false;
        egui::Window::new(title)
            .id(egui::Id::unique("fenetre-transformer"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                let Some((_, _, uuid, item, canvas)) = &data else {
                    ui.label(RichText::new("Aucune source sélectionnée").color(ICON));
                    return;
                };
                let locked = item.locked || self.doc.is_none();
                if item.locked {
                    ui.label(RichText::new(format!("{}  Élément verrouillé", icon::LOCK_SIMPLE)).color(INFO));
                }
                let size = self.sizes.get(uuid).copied().filter(|(w, h)| *w > 0 && *h > 0);
                let mut it = item.clone();
                ui.add_enabled_ui(!locked, |ui| {
                    egui::Grid::new("grille-transformer").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                        let mut info = it.info(*canvas);
                        let before = info;
                        ui.label("Position");
                        ui.horizontal(|ui| {
                            ui.add(dv(&mut info.pos.x).suffix(" px")).on_hover_text("Position X");
                            ui.add(dv(&mut info.pos.y).suffix(" px")).on_hover_text("Position Y");
                        });
                        ui.end_row();
                        ui.label("Rotation");
                        ui.add(dv(&mut info.rot).speed(0.5).suffix(" °").range(-360.0..=360.0));
                        ui.end_row();
                        ui.label("Taille");
                        ui.horizontal(|ui| match size {
                            Some((w, h)) => {
                                let (mut sw, mut sh) = (info.scale.x * w as f32, info.scale.y * h as f32);
                                if ui.add(dv(&mut sw).suffix(" px")).on_hover_text("Largeur").changed() {
                                    info.scale.x = (f64::from(sw) / f64::from(w)) as f32;
                                }
                                if ui.add(dv(&mut sh).suffix(" px")).on_hover_text("Hauteur").changed() {
                                    info.scale.y = (f64::from(sh) / f64::from(h)) as f32;
                                }
                            }
                            None => {
                                ui.label(RichText::new("inconnue sans moteur vidéo").color(ICON));
                            }
                        });
                        ui.end_row();
                        if info != before {
                            it.set_info(&info, *canvas);
                            change = Some((it.clone(), "Transformer la source"));
                        }

                        ui.label("Alignement");
                        let can_align = size.is_some() || it.bounds_type != BoundsType::None;
                        ui.add_enabled_ui(can_align, |ui| {
                            egui::ComboBox::from_id_salt("alignement-position")
                                .selected_text(align_label(it.align))
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for (a, l) in ALIGNS {
                                        if ui.selectable_label(it.align.0 == a, l).clicked() && it.align.0 != a {
                                            it.change_alignment(Alignment(a), *canvas, size.unwrap_or((0, 0)));
                                            change = Some((it.clone(), "Transformer la source"));
                                        }
                                    }
                                })
                        })
                        .response
                        .on_disabled_hover_text("Il faut la taille de la source (moteur vidéo) ou un cadre.");
                        ui.end_row();

                        ui.separator();
                        ui.separator();
                        ui.end_row();
                        ui.label("Type de cadre");
                        let cur = BOUNDS.iter().find(|(b, _)| *b == it.bounds_type).map_or("", |(_, l)| l);
                        egui::ComboBox::from_id_salt("type-cadre").selected_text(cur).width(220.0).show_ui(ui, |ui| {
                            for (b, l) in BOUNDS {
                                // Passer avec ou sans cadre demande la taille de la source.
                                let crosses = (b == BoundsType::None) != (it.bounds_type == BoundsType::None);
                                let ok = size.is_some() || !crosses;
                                let r = ui.add_enabled(ok, egui::Button::selectable(it.bounds_type == b, l));
                                if r.clicked() && it.bounds_type != b {
                                    it.change_bounds_type(b, *canvas, size.unwrap_or((0, 0)));
                                    change = Some((it.clone(), "Transformer la source"));
                                }
                            }
                        });
                        ui.end_row();
                        let bounded = it.bounds_type != BoundsType::None;
                        ui.label("Alignement des limites");
                        ui.add_enabled_ui(bounded && it.bounds_type != BoundsType::Stretch, |ui| {
                            egui::ComboBox::from_id_salt("alignement-cadre")
                                .selected_text(align_label(it.bounds_align))
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for (a, l) in ALIGNS {
                                        if ui.selectable_label(it.bounds_align.0 == a, l).clicked() {
                                            it.bounds_align = Alignment(a);
                                            change = Some((it.clone(), "Transformer la source"));
                                        }
                                    }
                                });
                        });
                        ui.end_row();
                        ui.label("Taille du cadre");
                        ui.add_enabled_ui(bounded, |ui| {
                            ui.horizontal(|ui| {
                                let mut b = it.absolute_bounds(*canvas);
                                let w = ui.add(dv(&mut b.x).suffix(" px")).on_hover_text("Largeur du cadre").changed();
                                let h = ui.add(dv(&mut b.y).suffix(" px")).on_hover_text("Hauteur du cadre").changed();
                                if w || h {
                                    it.set_abs_bounds(b, *canvas);
                                    change = Some((it.clone(), "Transformer la source"));
                                }
                            });
                        });
                        ui.end_row();
                        let cover = matches!(
                            it.bounds_type,
                            BoundsType::ScaleOuter | BoundsType::ScaleToWidth | BoundsType::ScaleToHeight
                        );
                        ui.label("");
                        let mut crop_b = it.crop_to_bounds;
                        if ui.add_enabled(cover, egui::Checkbox::new(&mut crop_b, "Rogner selon le cadre")).changed() {
                            it.crop_to_bounds = crop_b;
                            change = Some((it.clone(), "Transformer la source"));
                        }
                        ui.end_row();

                        ui.separator();
                        ui.separator();
                        ui.end_row();
                        let mut c = it.crop;
                        let before_c = c;
                        for (name, v) in [
                            ("Rognage à gauche", &mut c.left),
                            ("Rognage à droite", &mut c.right),
                            ("Rognage en haut", &mut c.top),
                            ("Rognage en bas", &mut c.bottom),
                        ] {
                            ui.label(name);
                            ui.add(egui::DragValue::new(v).speed(1.0).suffix(" px").range(0..=100_000));
                            ui.end_row();
                        }
                        if c != before_c {
                            it.crop = c;
                            change = Some((it.clone(), "Transformer la source"));
                        }
                    });
                });
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Fermer").clicked() {
                        close = true;
                    }
                    if ui.add_enabled(!locked, egui::Button::new("Réinitialiser")).clicked() {
                        reset = true;
                    }
                });
            });
        if !open || close {
            self.transform_open = false;
        }
        let Some((scene, id, uuid, _, _)) = data else { return };
        if reset && self.apply_transform(&scene, id, &uuid, TOp::Reset) {
            self.refresh();
        }
        if let Some((new, _)) = change
            && let Some(doc) = self.doc.as_mut()
        {
            let label = format!("Transformer la source dans « {} »", self.scene);
            // Seule la transformation change : le reste de l'élément reste tel quel.
            doc.edit_item(&label, &scene, id, |it, _| {
                it.pos = new.pos;
                it.rot = new.rot;
                it.scale = new.scale;
                it.align = new.align;
                it.bounds_type = new.bounds_type;
                it.bounds_align = new.bounds_align;
                it.bounds = new.bounds;
                it.crop_to_bounds = new.crop_to_bounds;
                it.crop = new.crop;
            });
            self.refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inverse;
    use obs_scene::Affine2;

    #[test]
    fn inverse_d_une_transformation() {
        let m = Affine2 { a: 2.0, b: 0.5, c: -0.3, d: 1.5, tx: 10.0, ty: -4.0 };
        let i = inverse(&m).unwrap();
        let (x, y) = m.apply(3.0, 7.0);
        let (x, y) = i.apply(x, y);
        assert!((x - 3.0).abs() < 1e-4 && (y - 7.0).abs() < 1e-4);
        assert!(inverse(&Affine2 { a: 0.0, b: 0.0, c: 0.0, d: 0.0, tx: 1.0, ty: 1.0 }).is_none());
    }
}
