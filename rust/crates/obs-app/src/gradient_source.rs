//! Source « Gradient » d'Exeldro (Gradient Source 0.3.3,
//! `gradient-source.c`) : un dégradé de une à neuf étapes (couleur,
//! opacité et point milieu de chacune), tourné d'un angle, mêlé en valeurs
//! sRGB ou en lumière linéaire. Comme `gradient_update`, il est dessiné une
//! fois par changement de réglages dans une texture RGBA (deux demi-fonds
//! unis, puis une ligne de 2 pixels de haut par pixel de balayage, tournée,
//! en ONE, ZERO), que la source affiche ensuite. Le rendu est dans
//! `video.rs`.

use crate::effect_3d::{IDENTITY, Stack};
use obs_data::Data;
use obs_properties::{Properties, PropertyContainer, TextType};
use obs_scene::Affine2;
use obs_video::{Blend, Node};

pub const ID: &str = "gradient_source";
/// `obs_module_text("Gradient")` (pas de traduction française dans le
/// module).
pub const NAME: &str = "Gradient";

pub const MAX_STEPS: i64 = 9;

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/gradient-source.1172/\">Gradient Source</a> (0.3.3) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

/// `RAD` de libobs : la constante est un `float`.
const RAD: f32 = 0.017_453_292_519_943_295_769_236_907_684_8;

/// `gradient_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_int("width", 1920);
    s.set_default_int("height", 1080);
    s.set_default_double("rotation", 270.0);
    s.set_default_int("from_color", 0xFFD1_D1D1);
    s.set_default_double("from_opacity", 100.0);
    s.set_default_int("steps", 1);
    for i in 1..=MAX_STEPS {
        s.set_default_double(&format!("midpoint_{i}"), 50.0);
        s.set_default_int(&format!("to_color_{i}"), 0xFF00_0000);
        s.set_default_double(&format!("to_opacity_{i}"), 100.0);
    }
}

/// `gradient_properties`, puis `gradient_steps_modified` (appelé à la
/// création des propriétés et quand « Étapes » change) : un point milieu,
/// une couleur et une opacité par étape, l'information du module à la fin.
pub fn properties(s: &Data) -> Properties {
    let mut ppts = Properties::new();
    ppts.add_int("width", "Largeur", 0, 4096, 1);
    ppts.add_int("height", "Hauteur", 0, 4096, 1);
    if let Some(p) = ppts.add_float_slider("rotation", "Rotation", 0.0, 360.0, 1.0) {
        p.float_set_suffix(Some("°"));
    }
    ppts.add_bool("srgb", "sRGB");
    ppts.add_int("steps", "Étapes", 1, MAX_STEPS as i32, 1);
    ppts.add_color("from_color", "Couleur de départ");
    if let Some(p) = ppts.add_float_slider("from_opacity", "Opacité", 0.0, 100.0, 1.0) {
        p.float_set_suffix(Some("%"));
    }
    for i in 1..=s.get_int("steps").clamp(0, MAX_STEPS) {
        if let Some(p) = ppts.add_float_slider(&format!("midpoint_{i}"), "Point milieu", 0.0, 100.0, 1.0) {
            p.float_set_suffix(Some("%"));
        }
        ppts.add_color(&format!("to_color_{i}"), "Couleur d'arrivée");
        if let Some(p) = ppts.add_float_slider(&format!("to_opacity_{i}"), "Opacité", 0.0, 100.0, 1.0) {
            p.float_set_suffix(Some("%"));
        }
    }
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// Anciens réglages d'une seule étape repris comme `gradient_update` :
/// `midpoint`, `to_color` (lu en réel comme le module) et `to_opacity`
/// deviennent ceux de l'étape 1. Vrai si quelque chose a changé.
pub fn migrate(s: &mut Data) -> bool {
    let mut changed = false;
    for (old, new) in [("midpoint", "midpoint_1"), ("to_color", "to_color_1"), ("to_opacity", "to_opacity_1")] {
        if s.has_user_value(old) {
            let v = s.get_double(old);
            s.set_double(new, v);
            s.unset_user_value(old);
            changed = true;
        }
    }
    changed
}

/// `vec4_from_rgba`
fn rgba(c: i64) -> [f32; 4] {
    let c = c as u32;
    [
        (c & 0xFF) as f32 / 255.0,
        ((c >> 8) & 0xFF) as f32 / 255.0,
        ((c >> 16) & 0xFF) as f32 / 255.0,
        (c >> 24) as f32 / 255.0,
    ]
}

/// `gs_float3_srgb_nonlinear_to_linear`
fn to_linear(mut c: [f32; 4]) -> [f32; 4] {
    for u in &mut c[..3] {
        *u = if *u <= 0.04045 { *u / 12.92 } else { ((*u + 0.055) / 1.055).powf(2.4) };
    }
    c
}

/// `gs_float3_srgb_linear_to_nonlinear`
fn to_nonlinear(mut c: [f32; 4]) -> [f32; 4] {
    for u in &mut c[..3] {
        *u = if *u <= 0.003_130_8 { 12.92 * *u } else { 1.055 * u.powf(1.0 / 2.4) - 0.055 };
    }
    c
}

/// Partie plane d'une matrice de la pile (projection orthographique).
fn affine(m: &crate::effect_3d::M4) -> Affine2 {
    Affine2 { a: m[0][0], b: m[0][1], c: m[1][0], d: m[1][1], tx: m[3][0], ty: m[3][1] }
}

/// `gs_draw_sprite(0, 0, w, h)` de `solid.effect` en ONE, ZERO, valeurs
/// écrites telles quelles (pas de sRGB).
fn sprite(xf: Affine2, w: u32, h: u32, color: [f32; 4]) -> Node {
    let blend = Blend::Funcs { enabled: true, src_c: 1, dst_c: 0, src_a: 1, dst_a: 0, op: 0 };
    Node::Solid { xf, width: w as f32, height: h as f32, color, blend, srgb: false }
}

/// `gradient_update` : taille de la texture et ses dessins.
pub fn render(settings: &Data) -> (u32, u32, Vec<Node>) {
    let mut s = settings.clone();
    defaults(&mut s);
    migrate(&mut s);
    let (cx, cy) = (s.get_int("width") as u32, s.get_int("height") as u32);
    let (fcx, fcy) = (f64::from(cx), f64::from(cy));
    let mut from = rgba(s.get_int("from_color"));
    from[3] = (s.get_double("from_opacity") / 100.0) as f32;
    let mut from_srgb = to_linear(from);
    let srgb = s.get_bool("srgb");
    let rotation = s.get_double("rotation") % 360.0;
    let rad = |deg: f64| deg * f64::from(RAD);
    let mut nodes = Vec::new();
    let moving_x = fcy * rad(rotation).cos();
    let moving_y = fcx * rad(rotation).sin();
    let (mut start_x, mut start_y, mut scan_x, mut scan_y) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let steps = s.get_int("steps").max(1) as i32;
    let midpoint = if steps == 1 { s.get_double("midpoint_1") / 100.0 } else { 0.5 };
    let mut to = rgba(s.get_int(&format!("to_color_{steps}")));
    to[3] = (s.get_double(&format!("to_opacity_{steps}")) / 100.0) as f32;
    // Deux demi-fonds unis (couleur de départ, couleur de la dernière
    // étape), du côté où le dégradé commence.
    let at = |x: f32, y: f32| Affine2 { tx: x, ty: y, ..Affine2::IDENTITY };
    let cd = if moving_x.abs() > moving_y.abs() {
        if moving_x > 0.0 {
            // vers le bas
            let t = rad(rotation).tan();
            scan_y = fcy + fcx * t.abs();
            if moving_y > 0.0 {
                start_y = fcx * t.abs();
            }
            nodes.push(sprite(Affine2::IDENTITY, cx, (fcy * midpoint) as u32, from));
            nodes.push(sprite(at(0.0, (fcy * midpoint) as f32), cx, (fcy * (1.0 - midpoint)) as u32, to));
        } else {
            // vers le haut
            let t = rad(rotation + 180.0).tan();
            scan_y = -(fcy + fcx * t.abs());
            start_y = if moving_y < 0.0 { scan_y } else { -fcy };
            start_x = -fcx;
            nodes.push(sprite(Affine2::IDENTITY, cx, (fcy * (1.0 - midpoint)) as u32, to));
            // `cy / midpoint` : tel quel dans le module.
            nodes.push(sprite(at(0.0, (fcy * (1.0 - midpoint)) as f32), cx, (fcy / midpoint) as u32, from));
        }
        (fcx * fcx + scan_y.abs() * scan_y.abs()).sqrt().ceil()
    } else {
        if moving_y < 0.0 {
            // vers la droite
            let t = rad(rotation + 270.0).tan();
            scan_x = fcx + fcy * t.abs();
            if moving_x > 0.0 {
                start_x = fcy * t.abs();
            }
            start_y = -fcy;
            nodes.push(sprite(Affine2::IDENTITY, (fcx * midpoint) as u32, cy, from));
            nodes.push(sprite(at((fcx * midpoint) as f32, 0.0), (fcx * (1.0 - midpoint)) as u32, cy, to));
        } else {
            // vers la gauche
            let t = rad(rotation + 90.0).tan();
            scan_x = -(fcx + fcy * t.abs());
            start_x = if moving_x < 0.0 { scan_x } else { -fcx };
            nodes.push(sprite(Affine2::IDENTITY, (fcx * (1.0 - midpoint)) as u32, cy, to));
            nodes.push(sprite(at((fcx * (1.0 - midpoint)) as f32, 0.0), (fcx * midpoint) as u32, cy, from));
        }
        (fcy * fcy + scan_x.abs() * scan_x.abs()).sqrt().ceil()
    };
    let len = if scan_x.abs() > scan_y.abs() {
        (scan_x.abs() / f64::from(steps)) as f32
    } else {
        (scan_y.abs() / f64::from(steps)) as f32
    };
    let line_w = (cd * 2.0) as u32;
    let angle = rad(rotation) as f32;
    for step in 1..=steps {
        let mut to = rgba(s.get_int(&format!("to_color_{step}")));
        to[3] = (s.get_double(&format!("to_opacity_{step}")) / 100.0) as f32;
        let to_srgb = to_linear(to);
        let mid = s.get_double(&format!("midpoint_{step}")) as f32 / 100.0;
        let mut i = 0.0f32;
        while i <= len {
            let mut factor = i / len;
            let along = f64::from((step as f32 - 1.0 + factor) / steps as f32);
            let mut st = Stack(IDENTITY);
            st.translate((along * scan_x - start_x) as f32, (along * scan_y - start_y) as f32, 0.0);
            factor =
                if factor > mid { 0.5 + (factor - mid) / (1.0 - mid) / 2.0 } else { 0.5 - (mid - factor) / mid / 2.0 };
            st.rotate(0.0, 0.0, 1.0, angle);
            st.translate((-cd) as f32, 0.0, 0.0);
            let mix = |a: [f32; 4], b: [f32; 4]| {
                [
                    a[0] * (1.0 - factor) + b[0] * factor,
                    a[1] * (1.0 - factor) + b[1] * factor,
                    a[2] * (1.0 - factor) + b[2] * factor,
                    a[3] * (1.0 - factor) + b[3] * factor,
                ]
            };
            let color = if srgb { to_nonlinear(mix(from_srgb, to_srgb)) } else { mix(from, to) };
            nodes.push(sprite(affine(&st.0), line_w, 2, color));
            i += 1.0;
        }
        from = to;
        from_srgb = to_srgb;
    }
    (cx, cy, nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(n: &Node) -> (Affine2, f32, f32, [f32; 4]) {
        match n {
            Node::Solid { xf, width, height, color, .. } => (*xf, *width, *height, *color),
            _ => panic!("{n:?}"),
        }
    }

    /// Réglages par défaut (270°, gris D1 vers noir, milieu 50 %) : moitié
    /// gauche grise, moitié droite noire, puis une ligne par colonne de
    /// 1920 à 0, couleur du gris au noir.
    #[test]
    fn defaut_comme_le_module() {
        let (w, h, nodes) = render(&Data::new());
        assert_eq!((w, h), (1920, 1080));
        let (xf, bw, bh, c) = solid(&nodes[0]);
        assert_eq!((xf.tx, bw, bh), (0.0, 960.0, 1080.0));
        assert!((c[0] - 209.0 / 255.0).abs() < 1e-6 && c[3] == 1.0);
        let (xf, bw, _, c) = solid(&nodes[1]);
        assert_eq!((xf.tx, bw, c), (960.0, 960.0, [0.0, 0.0, 0.0, 1.0]));
        // 270° : balayage vers la droite sur toute la largeur.
        let lines = &nodes[2..];
        assert_eq!(lines.len(), 1921);
        let (first, w0, h0, c0) = solid(&lines[0]);
        assert_eq!((w0, h0), (2.0 * (1080.0f64 * 1080.0 + 1920.0 * 1920.0).sqrt().ceil() as f32, 2.0));
        assert!((c0[0] - 209.0 / 255.0).abs() < 1e-6, "{c0:?}");
        let (_, _, _, cl) = solid(lines.last().unwrap());
        assert!(cl[0].abs() < 1e-6, "{cl:?}");
        // Ligne du milieu : moitié du chemin, couleur à mi-chemin.
        let (_, _, _, cm) = solid(&lines[960]);
        assert!((cm[0] - 209.0 / 255.0 / 2.0).abs() < 1e-3, "{cm:?}");
        // Tournée d'un quart de tour : verticale (a ≈ 0, b = -1 ou 1).
        assert!(first.a.abs() < 1e-6 && (first.b.abs() - 1.0).abs() < 1e-6, "{first:?}");
    }

    /// Mélange sRGB : la couleur du milieu est mêlée en lumière linéaire
    /// puis remise en valeurs sRGB (plus claire que la moyenne des valeurs).
    #[test]
    fn melange_srgb() {
        let s = Data::from_json(r#"{"srgb": true, "from_color": 4294967295}"#).unwrap();
        let (_, _, nodes) = render(&s);
        let (_, _, _, c) = solid(&nodes[2 + 960]);
        assert!((c[0] - 0.7353569).abs() < 1e-3, "{c:?}");
    }

    /// Plusieurs étapes : une passe par étape, chacune de sa couleur de
    /// départ (la précédente) à la sienne ; propriétés d'autant d'étapes.
    #[test]
    fn etapes_et_proprietes() {
        let s = Data::from_json(
            r#"{"steps": 2, "from_color": 4278190335, "to_color_1": 4278255360, "to_color_2": 4294901760}"#,
        )
        .unwrap();
        let (_, _, nodes) = render(&s);
        let lines = &nodes[2..];
        assert_eq!(lines.len(), 2 * 961);
        // Fin de la première étape : vert ; fin de la seconde : bleu.
        let (_, _, _, a) = solid(&lines[960]);
        let (_, _, _, b) = solid(lines.last().unwrap());
        assert!(a[1] > 0.99 && a[0] < 0.01, "{a:?}");
        assert!(b[2] > 0.99 && b[1] < 0.01, "{b:?}");
        let p = properties(&s);
        assert!(p.get("to_color_2").is_some() && p.get("to_color_3").is_none());
        let mut old = Data::from_json(r#"{"midpoint": 30.0, "to_opacity": 40.0}"#).unwrap();
        assert!(migrate(&mut old));
        assert_eq!((old.get_double("midpoint_1"), old.get_double("to_opacity_1")), (30.0, 40.0));
        assert!(!old.has_user_value("midpoint"));
    }
}
