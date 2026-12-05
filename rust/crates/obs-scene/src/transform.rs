//! Transformation d'un élément de scène (`update_item_transform` et
//! `calculate_bounds_data` d'`obs-scene.c`) : où et à quelle taille la
//! source est dessinée dans le canevas, et le cadre de sélection.
//!
//! Les matrices de libobs sont des 4×4 appliquées à des vecteurs ligne ;
//! dans le plan, elles se réduisent à une transformation affine
//! ([`Affine2`]) composée dans le même ordre : échelle, origine, rotation,
//! position.

use crate::item::{SceneItem, size_to_absolute};
use crate::scene::Canvas;
use crate::types::{Alignment, BoundsType, Crop};
use obs_data::Vec2;

const LEFT: u32 = Alignment::LEFT.0;
const RIGHT: u32 = Alignment::RIGHT.0;
const TOP: u32 = Alignment::TOP.0;
const BOTTOM: u32 = Alignment::BOTTOM.0;

/// Transformation affine du plan : `p' = (x·a + y·c + tx, x·b + y·d + ty)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2 {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Affine2 {
    pub const IDENTITY: Affine2 = Affine2 { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.a + y * self.c + self.tx, x * self.b + y * self.d + self.ty)
    }

    /// `self` puis `then` (produit de matrices dans l'ordre de libobs).
    pub fn then(&self, then: &Affine2) -> Affine2 {
        Affine2 {
            a: self.a * then.a + self.b * then.c,
            b: self.a * then.b + self.b * then.d,
            c: self.c * then.a + self.d * then.c,
            d: self.c * then.b + self.d * then.d,
            tx: self.tx * then.a + self.ty * then.c + then.tx,
            ty: self.tx * then.b + self.ty * then.d + then.ty,
        }
    }

    pub(crate) fn scale(x: f32, y: f32) -> Self {
        Affine2 { a: x, d: y, ..Self::IDENTITY }
    }

    pub(crate) fn translate(x: f32, y: f32) -> Self {
        Affine2 { tx: x, ty: y, ..Self::IDENTITY }
    }

    /// Rotation autour de l'axe z, en degrés (sens horaire à l'écran).
    pub(crate) fn rotate(deg: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Affine2 { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
    }

    /// Les quatre coins de `[0, w] × [0, h]` : haut gauche, haut droit,
    /// bas droit, bas gauche.
    pub fn corners(&self, w: f32, h: f32) -> [(f32, f32); 4] {
        [self.apply(0.0, 0.0), self.apply(w, 0.0), self.apply(w, h), self.apply(0.0, h)]
    }
}

/// Résultat d'`update_item_transform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemTransform {
    /// Pixels de la source, après rognage, vers le canevas.
    pub draw: Affine2,
    /// Carré unité vers le canevas : le cadre de sélection.
    pub frame: Affine2,
    /// Taille de la source après rognage (celle de sa texture).
    pub size: (u32, u32),
    /// Rognage de la source tout compris (élément et cadre).
    pub crop: Crop,
    pub output_scale: Vec2,
    pub box_scale: Vec2,
}

/// `add_alignment`
fn add_alignment(v: &mut Vec2, align: Alignment, cx: i32, cy: i32) {
    if align.0 & RIGHT != 0 {
        v.x += cx as f32;
    } else if align.0 & LEFT == 0 {
        v.x += (cx / 2) as f32;
    }
    if align.0 & BOTTOM != 0 {
        v.y += cy as f32;
    } else if align.0 & TOP == 0 {
        v.y += (cy / 2) as f32;
    }
}

/// `calc_cx` / `calc_cy`
fn cropped(size: u32, a: u32, b: u32) -> u32 {
    let c = a + b;
    if c > size { 2 } else { size - c }
}

impl SceneItem {
    fn crops_to_bounds(&self) -> bool {
        self.crop_to_bounds
            && matches!(self.bounds_type, BoundsType::ScaleOuter | BoundsType::ScaleToHeight | BoundsType::ScaleToWidth)
    }

    /// `update_item_transform` pour une source de `width × height` pixels,
    /// dans une scène de taille `canvas`.
    pub fn transform(&self, canvas: Canvas, width: u32, height: u32) -> ItemTransform {
        let mut bounds_crop = Crop::default();
        let mut cx = cropped(width, self.crop.left, self.crop.right);
        let mut cy = cropped(height, self.crop.top, self.crop.bottom);
        let (w0, h0) = (cx, cy);

        let mut origin = Vec2::new(0.0, 0.0);
        let mut scale = self.canvas_scale(canvas);
        let position = self.absolute_pos(canvas);

        if self.bounds_type != BoundsType::None {
            self.bounds_data(canvas, &mut origin, &mut scale, &mut cx, &mut cy, &mut bounds_crop);
        } else {
            cx = (cx as f32 * scale.x) as u32;
            cy = (cy as f32 * scale.y) as u32;
        }
        add_alignment(&mut origin, self.align, cx as i32, cy as i32);

        let draw = Affine2::scale(scale.x, scale.y)
            .then(&Affine2::translate(-origin.x, -origin.y))
            .then(&Affine2::rotate(self.rot))
            .then(&Affine2::translate(position.x, position.y));
        let output_scale = scale;

        let box_scale = if self.bounds_type != BoundsType::None {
            self.absolute_bounds(canvas)
        } else {
            Vec2::new(scale.x * w0 as f32, scale.y * h0 as f32)
        };
        let mut base_origin = Vec2::new(0.0, 0.0);
        add_alignment(&mut base_origin, self.align, box_scale.x as i32, box_scale.y as i32);
        let frame = Affine2::scale(box_scale.x, box_scale.y)
            .then(&Affine2::translate(-base_origin.x, -base_origin.y))
            .then(&Affine2::rotate(self.rot))
            .then(&Affine2::translate(position.x, position.y));

        let crop = Crop {
            left: self.crop.left + bounds_crop.left,
            top: self.crop.top + bounds_crop.top,
            right: self.crop.right + bounds_crop.right,
            bottom: self.crop.bottom + bounds_crop.bottom,
        };
        let size = (cropped(width, crop.left, crop.right), cropped(height, crop.top, crop.bottom));
        ItemTransform { draw, frame, size, crop, output_scale, box_scale }
    }

    /// `calculate_bounds_data`
    fn bounds_data(
        &self,
        canvas: Canvas,
        origin: &mut Vec2,
        scale: &mut Vec2,
        cx: &mut u32,
        cy: &mut u32,
        bounds_crop: &mut Crop,
    ) {
        let bounds = size_to_absolute(self.bounds, canvas, !self.is_group && !self.in_group);
        let mut width = *cx as f32 * scale.x.abs();
        let mut height = *cy as f32 * scale.y.abs();
        let item_aspect = width / height;
        let bounds_aspect = bounds.x / bounds.y;
        let mut bounds_type = self.bounds_type;

        if self.bounds_type == BoundsType::MaxOnly && (width > bounds.x || height > bounds.y) {
            bounds_type = BoundsType::ScaleInner;
        }

        match bounds_type {
            BoundsType::ScaleInner | BoundsType::ScaleOuter => {
                let mut use_width = bounds_aspect < item_aspect;
                if self.bounds_type == BoundsType::ScaleOuter {
                    use_width = !use_width;
                }
                let mul = if use_width { bounds.x / width } else { bounds.y / height };
                *scale = Vec2::new(scale.x * mul, scale.y * mul);
            }
            BoundsType::ScaleToWidth => {
                let mul = bounds.x / width;
                *scale = Vec2::new(scale.x * mul, scale.y * mul);
            }
            BoundsType::ScaleToHeight => {
                let mul = bounds.y / height;
                *scale = Vec2::new(scale.x * mul, scale.y * mul);
            }
            BoundsType::Stretch => {
                scale.x = (bounds.x / *cx as f32).copysign(scale.x);
                scale.y = (bounds.y / *cy as f32).copysign(scale.y);
            }
            _ => {}
        }

        width = *cx as f32 * scale.x;
        height = *cy as f32 * scale.y;
        let width_diff = bounds.x - width.abs();
        let height_diff = bounds.y - height.abs();
        *cx = bounds.x as u32;
        *cy = bounds.y as u32;

        add_alignment(origin, self.bounds_align, -width_diff as i32, -height_diff as i32);

        if self.crops_to_bounds() && (width_diff < -0.1 || height_diff < -0.1) {
            let crop_width = width_diff < -0.1;
            let crop_flipped = if crop_width { width < 0.0 } else { height < 0.0 };
            let crop_diff = if crop_width { width_diff } else { height_diff };
            let crop_scale = if crop_width { scale.x } else { scale.y };
            let mut crop_origin = if crop_width { origin.x } else { origin.y };
            let mask = if crop_width { LEFT | RIGHT } else { TOP | BOTTOM };
            let crop_align = self.bounds_align.0 & mask;
            let overdraw = (crop_diff / crop_scale).abs();
            let overdraw_tl = if crop_align & (TOP | LEFT) != 0 {
                0.0
            } else if crop_align & (BOTTOM | RIGHT) != 0 {
                overdraw
            } else {
                overdraw / 2.0
            };
            let overdraw_br = overdraw - overdraw_tl;
            let (crop_br, crop_tl);
            if crop_flipped {
                if crop_align == 0 {
                    crop_origin *= 2.0;
                } else if crop_align & (TOP | LEFT) != 0 {
                    crop_origin -= crop_diff;
                }
                crop_br = overdraw_tl.round() as i32;
                crop_tl = overdraw_br.round() as i32;
            } else {
                crop_origin = 0.0;
                crop_br = overdraw_br.round() as i32;
                crop_tl = overdraw_tl.round() as i32;
            }
            let (br, tl) = (crop_br.max(0) as u32, crop_tl.max(0) as u32);
            if crop_width {
                bounds_crop.right = br;
                bounds_crop.left = tl;
                origin.x = crop_origin;
            } else {
                bounds_crop.bottom = br;
                bounds_crop.top = tl;
                origin.y = crop_origin;
            }
        }

        origin.x += if width < 0.0 { width } else { 0.0 };
        origin.y += if height < 0.0 { height } else { 0.0 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{ItemKind, pos_from_absolute, size_from_absolute};
    use obs_data::Data;

    fn item(canvas: Canvas) -> SceneItem {
        let mut it = SceneItem::from_data(&Data::new(), canvas, ItemKind::default());
        it.scale_ref = Vec2::new(canvas.width as f32, canvas.height as f32);
        it.align = Alignment::TOP_LEFT;
        it
    }

    #[test]
    fn element_simple_et_cadre() {
        let canvas = Canvas::new(1920, 1080);
        let mut it = item(canvas);
        it.pos = pos_from_absolute(Vec2::new(100.0, 50.0), canvas);
        it.scale = Vec2::new(0.5, 0.5);
        let t = it.transform(canvas, 800, 600);
        assert_eq!(t.size, (800, 600));
        assert_eq!(t.draw.corners(800.0, 600.0), [(100.0, 50.0), (500.0, 50.0), (500.0, 350.0), (100.0, 350.0)]);
        assert_eq!(t.frame.corners(1.0, 1.0)[2], (500.0, 350.0));
    }

    #[test]
    fn cadre_ajuste_au_centre() {
        let canvas = Canvas::new(1920, 1080);
        let mut it = item(canvas);
        it.pos = pos_from_absolute(Vec2::new(0.0, 0.0), canvas);
        it.bounds_type = BoundsType::ScaleInner;
        it.bounds_align = Alignment::CENTER;
        it.bounds = size_from_absolute(Vec2::new(1920.0, 1080.0), canvas);
        let t = it.transform(canvas, 1000, 1000);
        // Une source carrée tient en hauteur (1080) et se centre en largeur.
        let c = t.draw.corners(1000.0, 1000.0);
        assert_eq!(c[0], (420.0, 0.0));
        assert_eq!(c[2], (1500.0, 1080.0));
    }

    #[test]
    fn rognage_et_rotation() {
        let canvas = Canvas::new(1920, 1080);
        let mut it = item(canvas);
        it.crop = Crop { left: 100, top: 0, right: 100, bottom: 0 };
        it.rot = 90.0;
        let t = it.transform(canvas, 400, 200);
        assert_eq!(t.size, (200, 200));
        let (x, y) = t.draw.apply(200.0, 0.0);
        assert!(x.abs() < 1e-3 && (y - 200.0).abs() < 1e-3, "{x} {y}");
    }
}
