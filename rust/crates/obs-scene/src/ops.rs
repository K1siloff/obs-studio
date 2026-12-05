//! Les transformations qu'OBS applique depuis son interface, portées à
//! l'identique :
//!
//! - menu Édition > Transformer (`OBSBasic_SceneItems.cpp`,
//!   `OBSBasic_Scenes.cpp`, `OBSBasic_Clipboard.cpp`) : réinitialiser,
//!   tourner de 90° ou 180°, retourner, ajuster ou étirer à l'écran, centrer,
//!   copier et coller une transformation ;
//! - souris dans l'aperçu (`OBSBasicPreview.cpp`) : déplacer avec le
//!   magnétisme, étirer par les poignées, rogner (Alt), tourner par la
//!   poignée du haut.
//!
//! Les positions passées et rendues sont en pixels de la scène (celles
//! d'`obs_sceneitem_get_pos`), les calculs suivent l'ordre du C en `f32`.

use crate::item::{SceneItem, pos_from_absolute, size_from_absolute};
use crate::scene::Canvas;
use crate::transform::Affine2;
use crate::types::{Alignment, BoundsType, Crop};
use obs_data::Vec2;

/// `EPSILON` de `math-defs.h`.
const EPSILON: f32 = 1e-4;
/// `M_INFINITE`.
const INFINITE: f32 = 3.4e38;

/// `RAD()` et `DEG()` de `math-defs.h`.
fn rad(v: f32) -> f32 {
    v * 0.017_453_292_f32
}
fn deg(v: f32) -> f32 {
    v * 57.295_78_f32
}

pub const ITEM_LEFT: u32 = 1 << 0;
pub const ITEM_RIGHT: u32 = 1 << 1;
pub const ITEM_TOP: u32 = 1 << 2;
pub const ITEM_BOTTOM: u32 = 1 << 3;

/// Les huit poignées d'un cadre : position dans le carré unité et côtés
/// qu'elles tirent (`ItemHandle`).
pub const HANDLES: [(f32, f32, u32); 8] = [
    (0.0, 0.0, ITEM_TOP | ITEM_LEFT),
    (0.5, 0.0, ITEM_TOP),
    (1.0, 0.0, ITEM_TOP | ITEM_RIGHT),
    (0.0, 0.5, ITEM_LEFT),
    (1.0, 0.5, ITEM_RIGHT),
    (0.0, 1.0, ITEM_BOTTOM | ITEM_LEFT),
    (0.5, 1.0, ITEM_BOTTOM),
    (1.0, 1.0, ITEM_BOTTOM | ITEM_RIGHT),
];

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn apply(m: &Affine2, p: Vec2) -> Vec2 {
    let (x, y) = m.apply(p.x, p.y);
    v(x, y)
}

/// `RotatePos` : `cos` et `sin` du C, calculés en double puis ramenés.
fn rotate_pos(p: Vec2, rot: f32) -> Vec2 {
    let (s, c) = (f64::from(rot).sin() as f32, f64::from(rot).cos() as f32);
    v(c * p.x - s * p.y, s * p.x + c * p.y)
}

/// `struct obs_transform_info`, en pixels de la scène.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformInfo {
    pub pos: Vec2,
    pub rot: f32,
    pub scale: Vec2,
    pub align: Alignment,
    pub bounds_type: BoundsType,
    pub bounds_align: Alignment,
    pub bounds: Vec2,
    pub crop_to_bounds: bool,
}

/// Transformation copiée (`copiedTransformInfo` et `copiedCropInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopiedTransform {
    pub info: TransformInfo,
    pub crop: Crop,
}

/// Centrage d'`OBSBasic::CenterSelectedSceneItems`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Center {
    Both,
    /// Centrer verticalement : seul `y` change.
    Vertical,
    /// Centrer horizontalement : seul `x` change.
    Horizontal,
}

impl SceneItem {
    /// `obs_sceneitem_get_info2`
    pub fn info(&self, canvas: Canvas) -> TransformInfo {
        TransformInfo {
            pos: self.absolute_pos(canvas),
            rot: self.rot,
            scale: self.canvas_scale(canvas),
            align: self.align,
            bounds_type: self.bounds_type,
            bounds_align: self.bounds_align,
            bounds: self.absolute_bounds(canvas),
            crop_to_bounds: self.crop_to_bounds,
        }
    }

    /// `obs_sceneitem_set_info2`
    pub fn set_info(&mut self, info: &TransformInfo, canvas: Canvas) {
        self.pos = pos_from_absolute(info.pos, canvas);
        self.bounds = size_from_absolute(info.bounds, canvas);
        if info.scale.x.is_finite() && info.scale.y.is_finite() {
            self.set_canvas_scale(info.scale, canvas);
        }
        self.rot = info.rot;
        self.align = info.align;
        self.bounds_type = info.bounds_type;
        self.bounds_align = info.bounds_align;
        self.crop_to_bounds = info.crop_to_bounds;
    }

    /// `obs_sceneitem_set_pos`
    pub fn set_abs_pos(&mut self, pos: Vec2, canvas: Canvas) {
        self.pos = pos_from_absolute(pos, canvas);
    }

    /// `obs_sceneitem_set_bounds`
    pub fn set_abs_bounds(&mut self, bounds: Vec2, canvas: Canvas) {
        self.bounds = size_from_absolute(bounds, canvas);
    }

    /// `obs_sceneitem_set_scale` (`item_relative_scale`).
    pub fn set_canvas_scale(&mut self, scale: Vec2, canvas: Canvas) {
        if self.is_group || self.is_scene {
            self.scale = scale;
            return;
        }
        let (_, y) = canvas.size_f32();
        let f = self.scale_ref.y / y;
        self.scale = v(scale.x * f, scale.y * f);
    }

    /// `obs_sceneitem_set_crop` : les valeurs négatives deviennent 0.
    pub fn set_crop_signed(&mut self, left: i32, top: i32, right: i32, bottom: i32) {
        self.crop = Crop {
            left: left.max(0) as u32,
            top: top.max(0) as u32,
            right: right.max(0) as u32,
            bottom: bottom.max(0) as u32,
        };
    }

    /// Cadre (`box_transform`) pour une source de `size` pixels.
    pub fn box_transform(&self, canvas: Canvas, size: (u32, u32)) -> Affine2 {
        self.transform(canvas, size.0, size.1).frame
    }

    /// `GetItemBox` : rectangle qui englobe le cadre.
    pub fn item_box(&self, canvas: Canvas, size: (u32, u32)) -> (Vec2, Vec2) {
        let m = self.box_transform(canvas, size);
        let (mut tl, mut br) = (v(INFINITE, INFINITE), v(-INFINITE, -INFINITE));
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let p = apply(&m, v(x, y));
            tl = v(tl.x.min(p.x), tl.y.min(p.y));
            br = v(br.x.max(p.x), br.y.max(p.y));
        }
        (tl, br)
    }

    /// `SetItemTL` : déplace l'élément pour que son coin haut gauche
    /// englobant soit en `tl`.
    pub fn set_item_tl(&mut self, canvas: Canvas, size: (u32, u32), tl: Vec2) {
        let mut pos = self.absolute_pos(canvas);
        let (now, _) = self.item_box(canvas, size);
        pos.x += tl.x - now.x;
        pos.y += tl.y - now.y;
        self.set_abs_pos(pos, canvas);
    }

    /// `RotateSelectedSources` : tourne en gardant le coin haut gauche.
    pub fn rotate_by(&mut self, degrees: f32, canvas: Canvas, size: (u32, u32)) {
        let (tl, _) = self.item_box(canvas, size);
        let mut rot = degrees + self.rot;
        if rot >= 360.0 {
            rot -= 360.0;
        } else if rot <= -360.0 {
            rot += 360.0;
        }
        self.rot = rot;
        self.set_item_tl(canvas, size, tl);
    }

    /// `MultiplySelectedItemScale` : miroir horizontal (-1, 1) ou vertical
    /// (1, -1), en gardant le coin haut gauche.
    pub fn multiply_scale(&mut self, mul: Vec2, canvas: Canvas, size: (u32, u32)) {
        let (tl, _) = self.item_box(canvas, size);
        let s = self.canvas_scale(canvas);
        self.set_canvas_scale(v(s.x * mul.x, s.y * mul.y), canvas);
        self.set_item_tl(canvas, size, tl);
    }

    /// `CenterAlignSelectedItems` : ajuster (`ScaleInner`) ou étirer
    /// (`Stretch`) à la taille de la sortie `screen`.
    pub fn align_to_screen(&mut self, bounds_type: BoundsType, screen: Vec2, canvas: Canvas) {
        let info = TransformInfo {
            pos: v(0.0, 0.0),
            rot: 0.0,
            scale: v(1.0, 1.0),
            align: Alignment::TOP_LEFT,
            bounds_type,
            bounds_align: Alignment::CENTER,
            bounds: screen,
            crop_to_bounds: self.crop_to_bounds,
        };
        self.set_info(&info, canvas);
    }

    /// `reset_tr` : transformation et rognage d'origine.
    pub fn reset_transform(&mut self, canvas: Canvas) {
        let info = TransformInfo {
            pos: v(0.0, 0.0),
            rot: 0.0,
            scale: v(1.0, 1.0),
            align: Alignment::TOP_LEFT,
            bounds_type: BoundsType::None,
            bounds_align: Alignment::CENTER,
            bounds: v(0.0, 0.0),
            crop_to_bounds: false,
        };
        self.set_info(&info, canvas);
        self.crop = Crop::default();
    }

    /// `CenterSelectedSceneItems` pour un élément. Rend `false` (rien
    /// changé) pour un élément sans taille, comme OBS.
    pub fn center_on_screen(&mut self, how: Center, screen: Vec2, canvas: Canvas, size: (u32, u32)) -> bool {
        let s = self.canvas_scale(canvas);
        if size.0 as f32 * s.x == 0.0 || size.1 as f32 * s.y == 0.0 {
            return false;
        }
        let (tl, br) = self.item_box(canvas, size);
        let left = tl.x.min(INFINITE);
        let top = tl.y.min(INFINITE);
        let right = br.x.max(0.0);
        let bottom = br.y.max(0.0);
        let center = v((right + left) / 2.0, (top + bottom) / 2.0);
        let half = v(screen.x * 0.5, screen.y * 0.5);
        let offset = v(half.x - center.x, half.y - center.y);
        let mut target = v(tl.x + offset.x, tl.y + offset.y);
        let item_tl = tl;
        match how {
            Center::Vertical => target.x = item_tl.x,
            Center::Horizontal => target.y = item_tl.y,
            Center::Both => {}
        }
        self.set_item_tl(canvas, size, target);
        true
    }

    /// `on_actionPasteTransform_triggered`
    pub fn paste_transform(&mut self, t: &CopiedTransform, canvas: Canvas) {
        self.set_info(&t.info, canvas);
        self.crop = t.crop;
    }

    /// `OBSBasicTransform::onAlignChanged` : change le point d'ancrage en
    /// déplaçant la position pour que l'élément reste en place.
    pub fn change_alignment(&mut self, align: Alignment, canvas: Canvas, source: (u32, u32)) {
        let ratio = |a: Alignment| {
            let mut r = v(0.5, 0.5);
            if a.0 & ITEM_RIGHT != 0 {
                r.x = 1.0;
            }
            if a.0 & ITEM_LEFT != 0 {
                r.x = 0.0;
            }
            if a.0 & ITEM_BOTTOM != 0 {
                r.y = 1.0;
            }
            if a.0 & ITEM_TOP != 0 {
                r.y = 0.0;
            }
            r
        };
        let mut oti = self.info(canvas);
        let c = self.crop;
        let (mut wf, mut hf) =
            (source.0.wrapping_sub(c.left).wrapping_sub(c.right), source.1.wrapping_sub(c.top).wrapping_sub(c.bottom));
        if oti.bounds_type != BoundsType::None {
            wf = oti.bounds.x as u32;
            hf = oti.bounds.y as u32;
        }
        let (cur, flip) = (ratio(oti.align), ratio(align));
        let sx = (cur.x - flip.x) * wf as f32 * oti.scale.x;
        let sy = (cur.y - flip.y) * hf as f32 * oti.scale.y;
        oti.pos = v(oti.pos.x - sx, oti.pos.y - sy);
        oti.align = align;
        self.set_info(&oti, canvas);
    }

    /// `OBSBasicTransform::onBoundsType` (taille de la source connue).
    pub fn change_bounds_type(&mut self, kind: BoundsType, canvas: Canvas, source: (u32, u32)) {
        let last = self.bounds_type;
        let (w, h) = (source.0 as i32, source.1 as i32);
        let mut oti = self.info(canvas);
        let c = self.crop;
        if last == BoundsType::None && kind != BoundsType::None {
            let s = oti.scale;
            oti.bounds =
                v((w - c.left as i32 - c.right as i32) as f32 * s.x, (h - c.top as i32 - c.bottom as i32) as f32 * s.y);
            if w != 0 && h != 0 {
                oti.scale = v(1.0, 1.0);
            }
        } else if kind == BoundsType::None && last != BoundsType::None {
            let draw = self.transform(canvas, source.0, source.1).draw;
            let size = (f64::from(w as f32 * draw.a), f64::from(h as f32 * draw.d));
            if w != 0 && h != 0 {
                oti.scale = v((size.0 / f64::from(w)) as f32, (size.1 / f64::from(h)) as f32);
            }
            let flip = {
                let a = oti.align.0;
                v(
                    if a & ITEM_LEFT != 0 {
                        0.0
                    } else if a & ITEM_RIGHT != 0 {
                        1.0
                    } else {
                        0.5
                    },
                    if a & ITEM_TOP != 0 {
                        0.0
                    } else if a & ITEM_BOTTOM != 0 {
                        1.0
                    } else {
                        0.5
                    },
                )
            };
            let wf = source.0.wrapping_sub(c.left).wrapping_sub(c.right) as f32;
            let hf = source.1.wrapping_sub(c.top).wrapping_sub(c.bottom) as f32;
            let sx = (0.0 - flip.x) * (wf * draw.a);
            let sy = (0.0 - flip.y) * (hf * draw.d);
            oti.pos = v(oti.pos.x - (oti.pos.x - draw.tx) - sx, oti.pos.y - (oti.pos.y - draw.ty) - sy);
        }
        oti.bounds_type = kind;
        self.set_info(&oti, canvas);
    }

    /// `move_items` : ajoute `offset` à la position.
    pub fn move_by(&mut self, offset: Vec2, canvas: Canvas) {
        let mut pos = self.absolute_pos(canvas);
        pos.x += offset.x;
        pos.y += offset.y;
        self.set_abs_pos(pos, canvas);
    }
}

// ------------------------------------------------------------- magnétisme

/// Réglages `[BasicWindow]` de `user.ini` (valeurs par défaut d'OBS).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapping {
    pub enabled: bool,
    pub screen: bool,
    pub sources: bool,
    pub center: bool,
    /// Distance en pixels de l'aperçu (`SnapDistance`).
    pub distance: f32,
}

impl Default for Snapping {
    fn default() -> Self {
        Snapping { enabled: true, screen: true, sources: true, center: false, distance: 5.0 }
    }
}

/// Un guide de magnétisme à dessiner (`SnapGuide`), en pixels de la scène.
pub type Guide = (Vec2, Vec2);

/// `tryEdgeSnapForOffset`
fn try_edge(move_axis: f32, check_axis: f32, clamp: f32, offset: &mut f32) -> bool {
    let dist = f64::from((check_axis - move_axis).abs());
    if dist < f64::from(clamp) && offset.abs() < EPSILON {
        *offset = check_axis - move_axis;
        return true;
    }
    false
}

/// `GetSnapOffset` : bords et centre de la sortie. `clamp` est la distance
/// en pixels de la scène (`SnapDistance / previewScale`).
pub fn snap_offset(tl: Vec2, br: Vec2, screen: Vec2, s: &Snapping, clamp: f32, guides: &mut Vec<Guide>) -> Vec2 {
    let mut off = v(0.0, 0.0);
    if !s.enabled {
        return off;
    }
    let cx = br.x - (br.x - tl.x) / 2.0;
    let cy = br.y - (br.y - tl.y) / 2.0;
    if s.screen {
        if try_edge(tl.x, 0.0, clamp, &mut off.x) {
            guides.push((v(0.0, 0.0), v(0.0, screen.y)));
        }
        if try_edge(br.x, screen.x, clamp, &mut off.x) {
            guides.push((v(screen.x, 0.0), v(screen.x, screen.y)));
        }
        if try_edge(tl.y, 0.0, clamp, &mut off.y) {
            guides.push((v(0.0, 0.0), v(screen.x, 0.0)));
        }
        if try_edge(br.y, screen.y, clamp, &mut off.y) {
            guides.push((v(0.0, screen.y), v(screen.x, screen.y)));
        }
    }
    if s.center {
        if (screen.x - (br.x - tl.x)).abs() > clamp && (screen.x / 2.0 - cx).abs() < clamp {
            off.x = screen.x / 2.0 - cx;
            guides.push((v(screen.x / 2.0, 0.0), v(screen.x / 2.0, screen.y)));
        }
        if (screen.y - (br.y - tl.y)).abs() > clamp && (screen.y / 2.0 - cy).abs() < clamp {
            off.y = screen.y / 2.0 - cy;
            guides.push((v(0.0, screen.y / 2.0), v(screen.x, screen.y / 2.0)));
        }
    }
    off
}

/// `GetSourceSnapOffset` pour une autre source visible, de cadre
/// englobant `(itl, ibr)`.
#[allow(clippy::too_many_arguments)]
fn source_snap(
    tl: Vec2,
    br: Vec2,
    itl: Vec2,
    ibr: Vec2,
    clamp: f32,
    screen: Vec2,
    offset: &mut Vec2,
    guides: &mut Vec<Guide>,
) {
    // QRectF : centre = gauche + largeur / 2, en double.
    let (ml, mt, mw, mh) = (f64::from(tl.x), f64::from(tl.y), f64::from(br.x - tl.x), f64::from(br.y - tl.y));
    let (il, it, iw, ih) = (f64::from(itl.x), f64::from(itl.y), f64::from(ibr.x - itl.x), f64::from(ibr.y - itl.y));
    let (mr, mb, ir, ib) = (ml + mw, mt + mh, il + iw, it + ih);
    let (mcx, mcy, icx, icy) = (ml + mw / 2.0, mt + mh / 2.0, il + iw / 2.0, it + ih / 2.0);
    let (dx, dy) = (mcx - icx, mcy - icy);
    let clamp2 = f64::from(clamp * 2.0);

    let mut item_x = if dx < 0.0 { il } else { ir };
    let mut moving_x = if dx < 0.0 { ml } else { mr };
    let mut item_y = if dy < 0.0 { it } else { ib };
    let mut moving_y = if dy < 0.0 { mt } else { mb };

    if dx.abs() > (mw + iw - clamp2) / 2.0 {
        moving_x = if dx < 0.0 { mr } else { ml };
    } else if mw > iw {
        item_x = if dx > 0.0 { il } else { ir };
        moving_x = if dx > 0.0 { ml } else { mr };
    }
    if dy.abs() > (mh + ih - clamp2) / 2.0 {
        moving_y = if dy < 0.0 { mb } else { mt };
    } else if mh > ih {
        item_y = if dy > 0.0 { it } else { ib };
        moving_y = if dy > 0.0 { mt } else { mb };
    }

    let (item_x, moving_x, item_y, moving_y) = (item_x as f32, moving_x as f32, item_y as f32, moving_y as f32);
    if try_edge(moving_x, item_x, clamp, &mut offset.x) {
        guides.push((v(item_x, 0.0), v(item_x, screen.y)));
    } else if try_edge(mcx as f32, icx as f32, clamp, &mut offset.x) {
        guides.push((v(icx as f32, 0.0), v(icx as f32, screen.y)));
    }
    if try_edge(moving_y, item_y, clamp, &mut offset.y) {
        guides.push((v(0.0, item_y), v(screen.x, item_y)));
    } else if try_edge(mcy as f32, icy as f32, clamp, &mut offset.y) {
        guides.push((v(0.0, icy as f32), v(screen.x, icy as f32)));
    }
}

/// `SnapItemMovement` : corrige le pas de déplacement `offset` d'un cadre
/// englobant `(tl, br)` ; `others` : cadres des autres sources visibles.
#[allow(clippy::too_many_arguments)]
pub fn snap_movement(
    offset: Vec2,
    tl: Vec2,
    br: Vec2,
    others: &[(Vec2, Vec2)],
    screen: Vec2,
    s: &Snapping,
    clamp: f32,
    guides: &mut Vec<Guide>,
) -> Vec2 {
    let tl = v(tl.x + offset.x, tl.y + offset.y);
    let br = v(br.x + offset.x, br.y + offset.y);
    let snap = snap_offset(tl, br, screen, s, clamp, guides);
    if !s.enabled {
        return offset;
    }
    if !s.sources {
        return v(offset.x + snap.x, offset.y + snap.y);
    }
    let mut data = snap;
    for (itl, ibr) in others {
        source_snap(tl, br, *itl, *ibr, clamp, screen, &mut data, guides);
    }
    if data.x.abs() > EPSILON || data.y.abs() > EPSILON {
        v(offset.x + data.x, offset.y + data.y)
    } else {
        v(offset.x + snap.x, offset.y + snap.y)
    }
}

// -------------------------------------------------- poignées de l'aperçu

/// Ce qu'on tient dans l'aperçu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrabKind {
    /// Étirer (ou rogner avec Alt) par une poignée : côtés `ITEM_*`.
    Stretch(u32),
    /// Tourner par la poignée du haut.
    Rotate,
}

/// Début d'un étirement, d'un rognage ou d'une rotation
/// (`GetStretchHandleData`).
#[derive(Clone, Debug, PartialEq)]
pub struct Grab {
    pub kind: GrabKind,
    /// `stretchItemSize`
    pub size: Vec2,
    item_to_screen: Affine2,
    screen_to_item: Affine2,
    start_crop: Crop,
    /// Taille de la source, si on la connaît.
    source: Option<(u32, u32)>,
    rotate_angle: f32,
    rotate_point: Vec2,
    offset_point: Vec2,
}

impl Grab {
    /// `None` quand la taille de l'élément n'est pas connue (source sans
    /// rendu et sans cadre).
    pub fn new(item: &SceneItem, canvas: Canvas, source: Option<(u32, u32)>, kind: GrabKind) -> Option<Grab> {
        let bounded = item.bounds_type != BoundsType::None;
        if source.is_none() && !bounded {
            return None;
        }
        let src = source.unwrap_or((0, 0));
        // GetItemSize
        let size = if bounded {
            item.absolute_bounds(canvas)
        } else {
            let s = item.canvas_scale(canvas);
            let c = item.crop;
            let w = (src.0 as i64 - c.left as i64 - c.right as i64) as i32 as f32;
            let h = (src.1 as i64 - c.top as i64 - c.bottom as i64) as i32 as f32;
            v(w.max(0.0) * s.x, h.max(0.0) * s.y)
        };
        let m = item.box_transform(canvas, src);
        let ul = v(m.tx, m.ty);
        let item_to_screen = Affine2::rotate(item.rot).then(&Affine2::translate(ul.x, ul.y));
        let screen_to_item = Affine2::translate(-ul.x, -ul.y).then(&Affine2::rotate(-item.rot));
        let rotate_point = v(m.tx + m.a / 2.0 + m.c / 2.0, m.ty + m.b / 2.0 + m.d / 2.0);
        let pos = item.absolute_pos(canvas);
        let offset_point = rotate_pos(v(pos.x - rotate_point.x, pos.y - rotate_point.y), -rad(item.rot));
        Some(Grab {
            kind,
            size,
            item_to_screen,
            screen_to_item,
            start_crop: item.crop,
            source,
            rotate_angle: item.rot,
            rotate_point,
            offset_point,
        })
    }

    fn flags(&self) -> u32 {
        match self.kind {
            GrabKind::Stretch(f) => f,
            GrabKind::Rotate => 0,
        }
    }

    /// `ClampAspect`
    fn clamp_aspect(&self, tl: &mut Vec2, br: &mut Vec2, size: &mut Vec2, base: Vec2) {
        let base_aspect = base.x / base.y;
        let aspect = size.x / size.y;
        let flags = self.flags();
        let same_sign = (size.y >= 0.0 && size.x >= 0.0) || (size.y <= 0.0 && size.x <= 0.0);
        let corner = flags & (ITEM_LEFT | ITEM_RIGHT) != 0 && flags & (ITEM_TOP | ITEM_BOTTOM) != 0;
        if corner {
            if aspect < base_aspect {
                size.x = if same_sign { size.y * base_aspect } else { -(size.y * base_aspect) };
            } else {
                size.y = if same_sign { size.x / base_aspect } else { -(size.x / base_aspect) };
            }
        } else if flags == ITEM_TOP || flags == ITEM_BOTTOM {
            size.x = if same_sign { size.y * base_aspect } else { -(size.y * base_aspect) };
        } else if flags == ITEM_LEFT || flags == ITEM_RIGHT {
            size.y = if same_sign { size.x / base_aspect } else { -(size.x / base_aspect) };
        }
        size.x = size.x.round();
        size.y = size.y.round();
        if flags & ITEM_LEFT != 0 {
            tl.x = br.x - size.x;
        } else if flags & ITEM_RIGHT != 0 {
            br.x = tl.x + size.x;
        }
        if flags & ITEM_TOP != 0 {
            tl.y = br.y - size.y;
        } else if flags & ITEM_BOTTOM != 0 {
            br.y = tl.y + size.y;
        }
    }

    /// `SnapStretchingToScreen`
    fn snap_stretching(
        &self,
        tl: &mut Vec2,
        br: &mut Vec2,
        screen: Vec2,
        s: &Snapping,
        clamp: f32,
        guides: &mut Vec<Guide>,
    ) {
        let flags = self.flags();
        let pts = [v(tl.x, tl.y), v(br.x, tl.y), v(tl.x, br.y), v(br.x, br.y)].map(|p| apply(&self.item_to_screen, p));
        let mut btl = pts[0];
        let mut bbr = pts[0];
        for p in &pts[1..] {
            btl = v(btl.x.min(p.x), btl.y.min(p.y));
            bbr = v(bbr.x.max(p.x), bbr.y.max(p.y));
        }
        let mut off = snap_offset(btl, bbr, screen, s, clamp, guides);
        off = v(off.x + pts[0].x, off.y + pts[0].y);
        off = apply(&self.screen_to_item, off);
        off = v(off.x - tl.x, off.y - tl.y);
        if flags & ITEM_LEFT != 0 {
            tl.x += off.x;
        } else if flags & ITEM_RIGHT != 0 {
            br.x += off.x;
        }
        if flags & ITEM_TOP != 0 {
            tl.y += off.y;
        } else if flags & ITEM_BOTTOM != 0 {
            br.y += off.y;
        }
    }

    /// `CalculateStretchPos`
    fn stretch_pos(tl: Vec2, br: Vec2, align: Alignment) -> Vec2 {
        let a = align.0;
        let x = if a & ITEM_LEFT != 0 {
            tl.x
        } else if a & ITEM_RIGHT != 0 {
            br.x
        } else {
            (br.x - tl.x) * 0.5 + tl.x
        };
        let y = if a & ITEM_TOP != 0 {
            tl.y
        } else if a & ITEM_BOTTOM != 0 {
            br.y
        } else {
            (br.y - tl.y) * 0.5 + tl.y
        };
        v(x, y)
    }

    /// `StretchItem` : `pos` en pixels de la scène. Maj : proportions
    /// libres (sans cadre) ou gardées (avec cadre) ; Ctrl : sans magnétisme.
    #[allow(clippy::too_many_arguments)]
    pub fn stretch(
        &self,
        item: &mut SceneItem,
        canvas: Canvas,
        pos: Vec2,
        shift: bool,
        ctrl: bool,
        screen: Vec2,
        s: &Snapping,
        clamp: f32,
        guides: &mut Vec<Guide>,
    ) -> bool {
        let flags = self.flags();
        let (mut tl, mut br) = (v(0.0, 0.0), self.size);
        let p = apply(&self.screen_to_item, pos);
        if flags & ITEM_LEFT != 0 {
            tl.x = p.x;
        } else if flags & ITEM_RIGHT != 0 {
            br.x = p.x;
        }
        if flags & ITEM_TOP != 0 {
            tl.y = p.y;
        } else if flags & ITEM_BOTTOM != 0 {
            br.y = p.y;
        }
        if !ctrl {
            self.snap_stretching(&mut tl, &mut br, screen, s, clamp, guides);
        }
        let bounded = item.bounds_type != BoundsType::None;
        let base = match self.source {
            Some((0, _)) | Some((_, 0)) => return false,
            Some((w, h)) => Some(v(w as f32, h as f32)),
            // Taille de la source inconnue : seul un cadre sans Maj peut
            // être étiré (la taille de la source n'y sert pas).
            None if bounded && !shift => None,
            None => return false,
        };
        let mut size = v(br.x - tl.x, br.y - tl.y);
        if bounded {
            if shift && let Some(b) = base {
                self.clamp_aspect(&mut tl, &mut br, &mut size, b);
            }
            if tl.x > br.x {
                std::mem::swap(&mut tl.x, &mut br.x);
            }
            if tl.y > br.y {
                std::mem::swap(&mut tl.y, &mut br.y);
            }
            size = v(size.x.abs(), size.y.abs());
            item.set_abs_bounds(size, canvas);
        } else {
            let Some(mut b) = base else { return false };
            let c = item.crop;
            b.x -= (c.left + c.right) as f32;
            b.y -= (c.top + c.bottom) as f32;
            if !shift {
                self.clamp_aspect(&mut tl, &mut br, &mut size, b);
            }
            item.set_canvas_scale(v(size.x / b.x, size.y / b.y), canvas);
        }
        let p = apply(&self.item_to_screen, Self::stretch_pos(tl, br, item.align));
        item.set_abs_pos(v(p.x.round(), p.y.round()), canvas);
        true
    }

    /// `CropItem` (Alt + poignée).
    pub fn crop(&self, item: &mut SceneItem, canvas: Canvas, pos: Vec2) {
        let flags = self.flags();
        let bounded = item.bounds_type != BoundsType::None;
        let align = item.align.0;
        let mut tl = v(0.0, 0.0);
        let mut br = self.size;
        let mut p = apply(&self.screen_to_item, pos);
        let sc = self.start_crop;
        let raw = item.canvas_scale(canvas);
        let scale = if bounded { v(raw.x.abs(), raw.y.abs()) } else { raw };
        let max_tl = v(-(sc.left as i32) as f32 * scale.x, -(sc.top as i32) as f32 * scale.y);
        let max_br = v(self.size.x + sc.right as i32 as f32 * scale.x, self.size.y + sc.bottom as i32 as f32 * scale.y);
        let flip_x = scale.x < 0.0 && !bounded;
        let flip_y = scale.y < 0.0 && !bounded;
        let lo = |flip: bool, a: f32, b: f32| if flip { a.max(b) } else { a.min(b) };
        let hi = |flip: bool, a: f32, b: f32| if flip { a.min(b) } else { a.max(b) };
        p.x = lo(flip_x, p.x, max_br.x);
        p.x = hi(flip_x, p.x, max_tl.x);
        p.y = lo(flip_y, p.y, max_br.y);
        p.y = hi(flip_y, p.y, max_tl.y);
        if flags & ITEM_LEFT != 0 {
            let max_x = (f64::from(self.size.x) - 2.0 * f64::from(scale.x)) as f32;
            p.x = lo(flip_x, p.x, max_x);
            tl.x = p.x;
        } else if flags & ITEM_RIGHT != 0 {
            let min_x = (2.0 * f64::from(scale.x)) as f32;
            p.x = hi(flip_x, p.x, min_x);
            br.x = p.x;
        }
        if flags & ITEM_TOP != 0 {
            let max_y = (f64::from(self.size.y) - 2.0 * f64::from(scale.y)) as f32;
            p.y = lo(flip_y, p.y, max_y);
            tl.y = p.y;
        } else if flags & ITEM_BOTTOM != 0 {
            let min_y = (2.0 * f64::from(scale.y)) as f32;
            p.y = hi(flip_y, p.y, min_y);
            br.y = p.y;
        }

        let (ax, ay) = (ITEM_LEFT | ITEM_RIGHT, ITEM_TOP | ITEM_BOTTOM);
        let mut np = v(0.0, 0.0);
        let (align_x, align_y) = (align & ax, align & ay);
        if align_x == (flags & ax) && align_x != 0 {
            np.x = p.x;
        } else if align & ITEM_RIGHT != 0 {
            np.x = self.size.x;
        } else if align & ITEM_LEFT == 0 {
            np.x = self.size.x * 0.5;
        }
        if align_y == (flags & ay) && align_y != 0 {
            np.y = p.y;
        } else if align & ITEM_BOTTOM != 0 {
            np.y = self.size.y;
        } else if align & ITEM_TOP == 0 {
            np.y = self.size.y * 0.5;
        }

        let (mut l, mut t, mut r, mut b) = (sc.left as i32, sc.top as i32, sc.right as i32, sc.bottom as i32);
        if flags & ITEM_LEFT != 0 {
            l += (tl.x / scale.x).round() as i32;
        } else if flags & ITEM_RIGHT != 0 {
            r += ((self.size.x - br.x) / scale.x).round() as i32;
        }
        if flags & ITEM_TOP != 0 {
            t += (tl.y / scale.y).round() as i32;
        } else if flags & ITEM_BOTTOM != 0 {
            b += ((self.size.y - br.y) / scale.y).round() as i32;
        }
        let np = apply(&self.item_to_screen, np);
        item.set_crop_signed(l, t, r, b);
        if !bounded {
            item.set_abs_pos(v(np.x.round(), np.y.round()), canvas);
        }
    }

    /// `RotateItem` : Maj aimante tous les 15°, Ctrl libère, sinon les
    /// multiples de 45° et l'angle de départ attirent à 5° près.
    pub fn rotate(&self, item: &mut SceneItem, canvas: Canvas, pos: Vec2, shift: bool, ctrl: bool) {
        let rp = self.rotate_point;
        let mut angle = ((f64::from(pos.y - rp.y)).atan2(f64::from(pos.x - rp.x)) + f64::from(rad(90.0))) as f32;
        let mut snap = |r: f32, thresh: f32| {
            if (angle - rad(r)).abs() < rad(thresh) {
                angle = rad(r);
            }
        };
        if shift {
            for i in 0..=360 / 15 {
                snap((i * 15 - 90) as f32, 7.5);
            }
        } else if !ctrl {
            snap(self.rotate_angle, 5.0);
            for r in [-90.0, -45.0, 0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0] {
                snap(r, 5.0);
            }
        }
        let p = rotate_pos(self.offset_point, angle);
        item.rot = deg(angle);
        item.set_abs_pos(v(p.x + rp.x, p.y + rp.y), canvas);
    }

    /// Point de pivot (centre du cadre), en pixels de la scène.
    pub fn pivot(&self) -> Vec2 {
        self.rotate_point
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::ItemKind;
    use obs_data::Data;

    const CANVAS: Canvas = Canvas { width: 1920, height: 1080 };
    const SRC: (u32, u32) = (400, 200);

    fn item() -> SceneItem {
        let mut it = SceneItem::from_data(&Data::new(), CANVAS, ItemKind::default());
        it.reset_transform(CANVAS);
        it.set_abs_pos(v(100.0, 50.0), CANVAS);
        it
    }

    fn close(a: Vec2, b: Vec2) -> bool {
        (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01
    }

    #[test]
    fn rotation_garde_le_coin() {
        let mut it = item();
        let (tl, _) = it.item_box(CANVAS, SRC);
        it.rotate_by(90.0, CANVAS, SRC);
        assert_eq!(it.rot, 90.0);
        let (tl2, br2) = it.item_box(CANVAS, SRC);
        assert!(close(tl, tl2), "{tl:?} {tl2:?}");
        // Tourné : 200 de large, 400 de haut.
        assert!(close(v(br2.x - tl2.x, br2.y - tl2.y), v(200.0, 400.0)));
        it.rotate_by(270.0, CANVAS, SRC);
        assert_eq!(it.rot, 0.0);
    }

    #[test]
    fn miroir_garde_le_coin() {
        let mut it = item();
        let (tl, br) = it.item_box(CANVAS, SRC);
        it.multiply_scale(v(-1.0, 1.0), CANVAS, SRC);
        assert!(it.canvas_scale(CANVAS).x < 0.0);
        let (tl2, br2) = it.item_box(CANVAS, SRC);
        assert!(close(tl, tl2) && close(br, br2));
    }

    #[test]
    fn ajuster_etirer_reinitialiser() {
        let mut it = item();
        it.align_to_screen(BoundsType::ScaleInner, v(1920.0, 1080.0), CANVAS);
        assert_eq!(it.bounds_type, BoundsType::ScaleInner);
        assert!(close(it.absolute_bounds(CANVAS), v(1920.0, 1080.0)));
        let (tl, br) = it.item_box(CANVAS, SRC);
        assert!(close(tl, v(0.0, 0.0)) && close(br, v(1920.0, 1080.0)));
        it.crop = Crop { left: 3, top: 0, right: 0, bottom: 0 };
        it.reset_transform(CANVAS);
        assert_eq!(it.bounds_type, BoundsType::None);
        assert_eq!(it.crop, Crop::default());
        assert!(close(it.absolute_pos(CANVAS), v(0.0, 0.0)));
    }

    #[test]
    fn centrer() {
        let mut it = item();
        assert!(it.center_on_screen(Center::Both, v(1920.0, 1080.0), CANVAS, SRC));
        let (tl, _) = it.item_box(CANVAS, SRC);
        assert!(close(tl, v(760.0, 440.0)));
        let mut it = item();
        it.center_on_screen(Center::Horizontal, v(1920.0, 1080.0), CANVAS, SRC);
        assert!(close(it.item_box(CANVAS, SRC).0, v(760.0, 50.0)));
        let mut it = item();
        it.center_on_screen(Center::Vertical, v(1920.0, 1080.0), CANVAS, SRC);
        assert!(close(it.item_box(CANVAS, SRC).0, v(100.0, 440.0)));
        // Sans taille : rien.
        assert!(!item().center_on_screen(Center::Both, v(1920.0, 1080.0), CANVAS, (0, 0)));
    }

    #[test]
    fn etirer_par_le_coin_garde_les_proportions() {
        let mut it = item();
        let g = Grab::new(&it, CANVAS, Some(SRC), GrabKind::Stretch(ITEM_BOTTOM | ITEM_RIGHT)).unwrap();
        let s = Snapping { enabled: false, ..Snapping::default() };
        // Coin bas droit tiré à (900, 300) : largeur 800, hauteur gardée à 400.
        assert!(g.stretch(&mut it, CANVAS, v(900.0, 300.0), false, false, v(1920.0, 1080.0), &s, 5.0, &mut vec![]));
        let sc = it.canvas_scale(CANVAS);
        assert!((sc.x - 2.0).abs() < 1e-4 && (sc.y - 2.0).abs() < 1e-4, "{sc:?}");
        assert!(close(it.absolute_pos(CANVAS), v(100.0, 50.0)));
        // Maj : libre.
        let mut it = item();
        g.stretch(&mut it, CANVAS, v(900.0, 300.0), true, false, v(1920.0, 1080.0), &s, 5.0, &mut vec![]);
        let sc = it.canvas_scale(CANVAS);
        assert!((sc.x - 2.0).abs() < 1e-4 && (sc.y - 1.25).abs() < 1e-4, "{sc:?}");
    }

    #[test]
    fn etirer_par_la_gauche_deplace_la_position() {
        let mut it = item();
        let g = Grab::new(&it, CANVAS, Some(SRC), GrabKind::Stretch(ITEM_LEFT)).unwrap();
        let s = Snapping { enabled: false, ..Snapping::default() };
        g.stretch(&mut it, CANVAS, v(300.0, 150.0), true, false, v(1920.0, 1080.0), &s, 5.0, &mut vec![]);
        assert!(close(it.absolute_pos(CANVAS), v(300.0, 50.0)));
        assert!((it.canvas_scale(CANVAS).x - 0.5).abs() < 1e-4);
    }

    #[test]
    fn magnetisme_des_bords() {
        let s = Snapping::default();
        let mut guides = vec![];
        // Bord gauche à 3 px du bord : collé.
        let off =
            snap_movement(v(3.0, 0.0), v(0.0, 100.0), v(50.0, 150.0), &[], v(1920.0, 1080.0), &s, 5.0, &mut guides);
        assert_eq!(off, v(0.0, 0.0));
        assert_eq!(guides.len(), 1);
        // Trop loin : libre.
        let off =
            snap_movement(v(30.0, 0.0), v(0.0, 100.0), v(50.0, 150.0), &[], v(1920.0, 1080.0), &s, 5.0, &mut vec![]);
        assert_eq!(off, v(30.0, 0.0));
        // Bord d'une autre source.
        let other = [(v(200.0, 100.0), v(300.0, 150.0))];
        let off = snap_movement(
            v(147.0, 0.0),
            v(0.0, 400.0),
            v(50.0, 450.0),
            &other,
            v(1920.0, 1080.0),
            &s,
            5.0,
            &mut vec![],
        );
        assert_eq!(off.x, 150.0);
    }

    #[test]
    fn rognage_par_la_droite() {
        let mut it = item();
        let g = Grab::new(&it, CANVAS, Some(SRC), GrabKind::Stretch(ITEM_RIGHT)).unwrap();
        // Bord droit ramené de 100 px : 100 px de rognage, position fixe.
        g.crop(&mut it, CANVAS, v(400.0, 100.0));
        assert_eq!(it.crop, Crop { left: 0, top: 0, right: 100, bottom: 0 });
        assert!(close(it.absolute_pos(CANVAS), v(100.0, 50.0)));
        let mut it = item();
        let g = Grab::new(&it, CANVAS, Some(SRC), GrabKind::Stretch(ITEM_LEFT)).unwrap();
        g.crop(&mut it, CANVAS, v(150.0, 100.0));
        assert_eq!(it.crop.left, 50);
        assert!(close(it.absolute_pos(CANVAS), v(150.0, 50.0)));
    }

    #[test]
    fn ancrage_et_type_de_cadre() {
        let mut it = item();
        // Ancrage au centre : la position suit le centre, l'élément reste.
        let before = it.item_box(CANVAS, SRC);
        it.change_alignment(Alignment::CENTER, CANVAS, SRC);
        assert!(close(it.absolute_pos(CANVAS), v(300.0, 150.0)));
        let after = it.item_box(CANVAS, SRC);
        assert!(close(before.0, after.0) && close(before.1, after.1));
        // Cadre : prend la taille affichée, échelle 1.
        let mut it = item();
        it.set_canvas_scale(v(0.5, 0.5), CANVAS);
        it.change_bounds_type(BoundsType::ScaleInner, CANVAS, SRC);
        assert!(close(it.absolute_bounds(CANVAS), v(200.0, 100.0)));
        assert!(close(it.canvas_scale(CANVAS), v(1.0, 1.0)));
        // Retour sans cadre : l'échelle du dessin revient.
        it.change_bounds_type(BoundsType::None, CANVAS, SRC);
        assert!(close(it.canvas_scale(CANVAS), v(0.5, 0.5)), "{:?}", it.canvas_scale(CANVAS));
        assert!(close(it.absolute_pos(CANVAS), v(100.0, 50.0)));
    }

    #[test]
    fn rotation_par_la_poignee() {
        let mut it = item();
        let g = Grab::new(&it, CANVAS, Some(SRC), GrabKind::Rotate).unwrap();
        // Centre (300, 150) : souris à droite = 90°.
        assert!(close(g.pivot(), v(300.0, 150.0)));
        g.rotate(&mut it, CANVAS, v(600.0, 152.0), false, false);
        assert!((it.rot - 90.0).abs() < 1e-3, "{}", it.rot);
        // Le centre ne bouge pas.
        let m = it.box_transform(CANVAS, SRC);
        let c = apply(&m, v(0.5, 0.5));
        assert!((c.x - 300.0).abs() < 0.6 && (c.y - 150.0).abs() < 0.6, "{c:?}");
        // Ctrl : pas d'aimant.
        g.rotate(&mut it, CANVAS, v(600.0, 160.0), false, true);
        assert!((it.rot - 90.0).abs() > 0.5);
    }
}
