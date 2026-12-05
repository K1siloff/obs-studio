//! Repères de l'aperçu d'OBS : débordement (motif rayé d'`overflow.png`
//! visible hors du canevas), zones sûres EBU R 95 et guides d'espacement de
//! l'élément choisi (`DrawOverflow`, `RenderSafeAreas`,
//! `DrawSpacingHelpers`). Réglés dans Paramètres > Général > Aperçu.

use crate::model::Loaded;
use crate::settings_general::PreviewOptions;
use crate::theme::medium;
use eframe::egui::{self, Align2, Color32, ColorImage, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, Vec2};
use obs_scene::{Affine2, BoundsType, Canvas, Scene, SceneItem};
use std::collections::HashMap;

const OVERFLOW_PNG: &[u8] = include_bytes!("../../../../frontend/data/images/overflow.png");

/// `OUTLINE_COLOR` (0xFFD0D0D0).
const OUTLINE: Color32 = Color32::from_rgb(0xD0, 0xD0, 0xD0);
/// `ACTION_SAFE_PERCENT`, `GRAPHICS_SAFE_PERCENT`, `FOURBYTHREE_SAFE_PERCENT`.
const ACTION_SAFE: f32 = 0.035;
const GRAPHICS_SAFE: f32 = 0.05;
const FOUR_BY_THREE_SAFE: f32 = 0.1625;
/// `LINE_LENGTH`
const LINE_LENGTH: f32 = 0.1;
/// `HANDLE_RADIUS`, `SPACER_LABEL_MARGIN`, `HELPER_ROT_BREAKPOINT`.
const HANDLE_RADIUS: f32 = 4.0;
const LABEL_MARGIN: f32 = 6.0;
const ROT_BREAKPOINT: f32 = 45.0;

/// Le motif d'OBS, répété (`OBS_EFFECT_REPEAT`).
pub fn overflow_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let img = image::load_from_memory(OVERFLOW_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    let opts = egui::TextureOptions { wrap_mode: egui::TextureWrapMode::Repeat, ..egui::TextureOptions::LINEAR };
    Some(ctx.load_texture("obs-overflow", color, opts))
}

/// Un cadre qui montre son débordement : cadre dans le canevas principal et
/// répétitions du motif (`boxTransform.x.x / 96`, `y.y / 96`).
pub struct Overflow {
    pub frame: Affine2,
    pub repeat: (f32, f32),
}

/// `DrawSelectedOverflow` sur les éléments d'une scène (groupes compris).
#[allow(clippy::too_many_arguments)]
pub fn overflow_frames(
    l: &Loaded,
    scene: &Scene,
    canvas: Canvas,
    parent: Affine2,
    selected: Option<&str>,
    sizes: &HashMap<String, (u32, u32)>,
    o: PreviewOptions,
    depth: usize,
    out: &mut Vec<Overflow>,
) {
    for item in &scene.items {
        if item.locked {
            continue;
        }
        let Some(src) = l.source(&item.source_uuid) else { continue };
        if !crate::item_render::has_video(&src.id) {
            continue;
        }
        if !o.overflow_invisible && !item.visible {
            continue;
        }
        let (w, h) = sizes.get(&src.uuid).copied().unwrap_or((0, 0));
        let t = item.transform(canvas, w, h);
        if item.is_group
            && depth < 8
            && let Some((_, inner)) = l.scene_or_group(&item.name)
        {
            let inner_canvas = inner.canvas(l.base);
            overflow_frames(l, inner, inner_canvas, t.draw.then(&parent), selected, sizes, o, depth + 1, out);
        }
        if !o.overflow_always && selected != Some(src.uuid.as_str()) {
            continue;
        }
        // Un cadre aplati ne s'inverse pas (`matrix4_inv`) : rien à montrer.
        let frame = t.frame.then(&parent);
        if (frame.a * frame.d - frame.b * frame.c).abs() < 1e-6 {
            continue;
        }
        out.push(Overflow { frame, repeat: (t.frame.a / 96.0, t.frame.d / 96.0) });
    }
}

/// Le motif sur chaque cadre ; le canevas, dessiné par-dessus, ne laisse
/// voir que ce qui dépasse.
pub fn overflow_shape(tex: &TextureHandle, frames: &[Overflow], screen: &Affine2) -> Shape {
    let mut shapes = Vec::with_capacity(frames.len());
    for f in frames {
        let m = f.frame.then(screen);
        let (sx, sy) = f.repeat;
        let mut mesh = Mesh::with_texture(tex.id());
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let (px, py) = m.apply(x, y);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: Pos2::new(px, py),
                uv: Pos2::new(x * sx, y * sy),
                color: Color32::WHITE,
            });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        shapes.push(Shape::mesh(mesh));
    }
    Shape::Vec(shapes)
}

/// `RenderSafeAreas` : marges d'action (3,5 %) et de titres (5 %), zone 4:3
/// et trois traits au milieu des bords gauche, haut et droit.
pub fn safe_areas(painter: &egui::Painter, canvas: Rect, ppp: f32) {
    let stroke = Stroke::new(1.0 / ppp, OUTLINE);
    let at = |x: f32, y: f32| canvas.min + Vec2::new(x * canvas.width(), y * canvas.height());
    for (x, y) in [(ACTION_SAFE, ACTION_SAFE), (GRAPHICS_SAFE, GRAPHICS_SAFE), (FOUR_BY_THREE_SAFE, GRAPHICS_SAFE)] {
        painter.add(Shape::closed_line(vec![at(x, y), at(x, 1.0 - y), at(1.0 - x, 1.0 - y), at(1.0 - x, y)], stroke));
    }
    for seg in [
        [at(0.0, 0.5), at(LINE_LENGTH, 0.5)],
        [at(0.5, 0.0), at(0.5, LINE_LENGTH)],
        [at(1.0, 0.5), at(1.0 - LINE_LENGTH, 0.5)],
    ] {
        painter.line_segment(seg, stroke);
    }
}

/// Un guide d'espacement : départ et arrivée (coordonnées rapportées à la
/// vue, comme OBS), sens, et la distance affichée en pixels du canevas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacer {
    pub start: (f32, f32),
    pub end: (f32, f32),
    pub horizontal: bool,
    pub px: i32,
}

/// Les quatre guides de `DrawSpacingHelpers` (haut, bas, gauche, droite)
/// pour le cadre `frame` d'un élément ; `group_rot` : rotation du groupe
/// parent. `scale` : échelle de l'aperçu (`previewScale`).
pub fn spacers(item: &SceneItem, frame: &Affine2, group_rot: f32, base: (u32, u32), scale: f32) -> Vec<Spacer> {
    let (mut left, mut right, mut top, mut bottom) = ((0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0));
    let unbounded = item.bounds_type == BoundsType::None;
    if item.scale.x < 0.0 && unbounded {
        std::mem::swap(&mut left, &mut right);
    }
    if item.scale.y < 0.0 && unbounded {
        std::mem::swap(&mut top, &mut bottom);
    }
    let rot = item.rot + group_rot;
    if rot >= ROT_BREAKPOINT {
        let mut i = ROT_BREAKPOINT;
        while i <= 360.0 && rot >= i {
            (top, right, bottom, left) = (left, top, right, bottom);
            i += 90.0;
        }
    } else if rot <= -ROT_BREAKPOINT {
        let mut i = -ROT_BREAKPOINT;
        while i >= -360.0 && rot <= i {
            (top, right, bottom, left) = (right, bottom, left, top);
            i -= 90.0;
        }
    }
    let (bw, bh) = (base.0 as f32, base.1 as f32);
    // `previewCX` est entier ; OBS divise par lui puis multiplie par
    // `previewScale`.
    let (vx, vy) = ((scale * bw) as i32 as f32, (scale * bh) as i32 as f32);
    let norm = |(x, y): (f32, f32)| (x / vx * scale, y / vy * scale);
    let side = |p: (f32, f32)| frame.apply(p.0, p.1);
    let (l, r, t, b) = (side(left), side(right), side(top), side(bottom));
    let (b, r) = ((b.0, bh - b.1), (bw - r.0, r.1));
    let (l, r, t, b) = (norm(l), norm(r), norm(t), norm(b));
    let lines = [
        ((t.0, 0.0), (t.0, t.1), false),
        ((b.0, 1.0 - b.1), (b.0, 1.0), false),
        ((0.0, l.1), (l.0, l.1), true),
        ((1.0 - r.0, r.1), (1.0, r.1), true),
    ];
    lines
        .into_iter()
        .filter_map(|(start, end, horizontal)| {
            // Hors de l'aperçu : rien (`RenderSpacingHelper`).
            if !((horizontal && end.0 >= start.0) || (!horizontal && end.1 >= start.1)) {
                return None;
            }
            let length = ((end.0 - start.0).powi(2) + (end.1 - start.1).powi(2)).sqrt();
            let px = if horizontal { length * bw } else { length * bh };
            (px > 0.0).then_some(Spacer { start, end, horizontal, px: px as i32 })
        })
        .collect()
}

/// Dessine les guides : trait de la couleur de sélection, étiquette
/// « N px » en gras blanc cerné de noir.
pub fn draw_spacers(painter: &egui::Painter, spacers: &[Spacer], canvas: Rect, color: Color32) {
    let at = |(x, y): (f32, f32)| canvas.min + Vec2::new(x * canvas.width(), y * canvas.height());
    for s in spacers {
        let (a, b) = (at(s.start), at(s.end));
        painter.line_segment([a, b], Stroke::new(HANDLE_RADIUS / 2.0, color));
        let text = format!("{} px", s.px);
        let galley = painter.layout_no_wrap(text.clone(), medium(16.0), Color32::WHITE);
        let size = galley.size();
        let min = if s.horizontal {
            Pos2::new(b.x - (b.x - a.x) / 2.0 - size.x / 2.0, b.y - LABEL_MARGIN - size.y / 2.0 - HANDLE_RADIUS)
        } else {
            Pos2::new(b.x + LABEL_MARGIN, b.y - (b.y - a.y) / 2.0 - size.y / 2.0)
        };
        // Contour de 3 pixels (`outline_size`).
        for (dx, dy) in
            [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)]
        {
            painter.text(min + Vec2::new(dx, dy), Align2::LEFT_TOP, &text, medium(16.0), Color32::BLACK);
        }
        painter.galley(min, galley, Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(pos: (f32, f32), rot: f32, scale: (f32, f32)) -> SceneItem {
        let canvas = Canvas { width: 1920, height: 1080 };
        let mut it = SceneItem::from_data(&obs_data::Data::new(), canvas, obs_scene::item::ItemKind::default());
        it.pos.x = pos.0;
        it.pos.y = pos.1;
        it.rot = rot;
        it.scale.x = scale.0;
        it.scale.y = scale.1;
        it
    }

    #[test]
    fn guides_d_espacement_comme_obs() {
        // Cadre 400x200 placé en (100, 50) sur un canevas 1920x1080.
        let it = item((100.0, 50.0), 0.0, (1.0, 1.0));
        let frame = Affine2 { a: 400.0, b: 0.0, c: 0.0, d: 200.0, tx: 100.0, ty: 50.0 };
        let s = spacers(&it, &frame, 0.0, (1920, 1080), 1.0);
        let px: Vec<i32> = s.iter().map(|s| s.px).collect();
        assert_eq!(px, [50, 830, 100, 1420]);
        assert!(!s[0].horizontal && s[2].horizontal);
        // Collé au bord gauche : pas de guide de ce côté.
        let frame = Affine2 { tx: 0.0, ..frame };
        assert_eq!(spacers(&it, &frame, 0.0, (1920, 1080), 1.0).len(), 3);
        // Retourné horizontalement : gauche et droite s'échangent.
        let flipped = item((500.0, 50.0), 0.0, (-1.0, 1.0));
        let frame = Affine2 { a: -400.0, b: 0.0, c: 0.0, d: 200.0, tx: 500.0, ty: 50.0 };
        let s = spacers(&flipped, &frame, 0.0, (1920, 1080), 1.0);
        assert_eq!(s.iter().map(|s| s.px).collect::<Vec<_>>(), [50, 830, 100, 1420]);
        // Tourné de 90° : les côtés tournent avec lui.
        let turned = item((300.0, 50.0), 90.0, (1.0, 1.0));
        let frame = Affine2 { a: 0.0, b: 400.0, c: -200.0, d: 0.0, tx: 300.0, ty: 50.0 };
        let s = spacers(&turned, &frame, 0.0, (1920, 1080), 1.0);
        assert_eq!(s.iter().map(|s| s.px).collect::<Vec<_>>(), [50, 630, 100, 1620]);
    }

    #[test]
    fn motif_de_debordement_lisible() {
        let img = image::load_from_memory(OVERFLOW_PNG).unwrap();
        assert_eq!((img.width(), img.height()), (32, 32));
    }
}
