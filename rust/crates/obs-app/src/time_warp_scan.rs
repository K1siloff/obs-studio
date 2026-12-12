//! Filtre « Time Warp Scan » d'Exeldro (obs-time-warp-scan 0.1.8,
//! `time-warp-scan.c`) : une ligne traverse la source pendant la durée du
//! balayage ; ce qu'elle a dépassé reste figé (l'image de la cible au moment
//! où la ligne y est passée), le reste montre la cible vivante, ou la
//! cible derrière un balayage transparent. Ligne de couleur, épaisseur,
//! opacité (ou celle du balayage), angle, image de fond qui remplace la
//! cible sous la ligne.
//!
//! Le rendu suit `tws_video_render` à la lettre : trois textures gardées
//! (`bg_line_render`, `line_render` : la cible tournée et décalée dans une
//! bande de `2 × (diagonale + avancée)` pixels ; `scan_render` : le balayage
//! accumulé, vidé seulement au départ), les mêmes piles de matrices
//! (`gs_ortho`, `gs_matrix_translate3f`, `gs_matrix_rotaa4f`) données
//! telles quelles aux dessins, les mêmes mélanges (ONE / ZERO, SRCALPHA /
//! INVSRCALPHA, DSTALPHA / ZERO). Le rendu lui-même est dans
//! `video_filters.rs` (textures du moteur).

use crate::effect_3d::{IDENTITY, Stack, ortho, to_view_proj};
use obs_data::Data;
use obs_properties::{PathType, Properties, PropertyContainer, TextType};
use obs_video::{Blend, EffectNode, FxTex, Node, TexId};

pub const ID: &str = "time_warp_scan_filter";
/// `TimeWarpScan`
pub const NAME: &str = "Time Warp Scan";

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/time-warp-scan.1167/\">Time Warp Scan</a> (0.1.8) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

/// `image_filter`
const IMAGE_FILTER: &str = "Tous les formats (*.bmp *.tga *.png *.jpeg *.jpg *.gif *.psd *.webp);;BMP (*.bmp);;Targa (*.tga);;PNG (*.png);;JPEG (*.jpeg *.jpg);;GIF (*.gif);;PSD (*.psd);;WebP (*.webp);;Tous les fichiers (*.*)";

/// `RAD` de libobs : la constante est un `float`.
const RAD: f32 = 0.017_453_292;

/// `tws_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_int("scan_duration", 10000);
    s.set_default_int("line_width", 3);
    s.set_default_int("line_color", 0xffff_ff55);
    s.set_default_double("line_opacity", 100.0);
}

/// `tws_properties` (libellés de `en-US.ini` mis en français).
pub fn properties() -> Properties {
    let mut ppts = Properties::new();
    if let Some(p) = ppts.add_int("scan_duration", "Durée du balayage", 0, 100_000, 1000) {
        p.int_set_suffix(Some("ms"));
    }
    if let Some(p) = ppts.add_int("line_width", "Épaisseur de la ligne", 0, 100, 1) {
        p.int_set_suffix(Some("px"));
    }
    ppts.add_color("line_color", "Couleur de la ligne");
    ppts.add_bool("dst_line_opacity", "Opacité du balayage pour la ligne");
    if let Some(p) = ppts.add_float_slider("line_opacity", "Opacité de la ligne", 0.0, 100.0, 1.0) {
        p.float_set_suffix(Some("%"));
    }
    if let Some(p) = ppts.add_float_slider("rotation", "Rotation", 0.0, 360.0, 1.0) {
        p.float_set_suffix(Some("°"));
    }
    ppts.add_bool("transparent", "Source d'origine derrière un balayage (en partie) transparent");
    ppts.add_path("image", "Image de fond", PathType::File, Some(IMAGE_FILTER), None);
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// Réglages lus comme `tws_update`.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub scan_duration: u64,
    pub line_width: u32,
    pub line_color: [f32; 4],
    pub dst_line_opacity: bool,
    pub rotation: f32,
    pub transparent: bool,
    pub image: String,
}

impl Params {
    pub fn read(settings: &Data) -> Self {
        let mut s = settings.clone();
        defaults(&mut s);
        let c = s.get_int("line_color") as u32;
        let u8f = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
        let dst_line_opacity = s.get_bool("dst_line_opacity");
        let w = if dst_line_opacity { 1.0 } else { (s.get_double("line_opacity") / 100.0) as f32 };
        Self {
            scan_duration: s.get_int("scan_duration") as u64,
            line_width: s.get_int("line_width") as u32,
            line_color: [u8f(0), u8f(8), u8f(16), w],
            dst_line_opacity,
            rotation: (s.get_double("rotation") % 360.0) as f32,
            transparent: s.get_bool("transparent"),
            image: s.get_string("image").to_owned(),
        }
    }
}

/// `start_x`, `start_y`, `scan_x`, `scan_y`, `cd` de `calc_scan`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scan {
    pub start_x: f64,
    pub start_y: f64,
    pub scan_x: f64,
    pub scan_y: f64,
    pub cd: u32,
}

/// `calc_scan` (mêmes types que le C : sommes en `uint32_t` avant le
/// passage en `double`).
pub fn calc_scan(cx: u32, cy: u32, rotation: f32, line_width: u32) -> Scan {
    if cx == 0 || cy == 0 {
        return Scan { scan_x: 1.0, ..Default::default() };
    }
    let radf = |r: f32| f64::from(r * RAD);
    let radd = |r: f64| r * f64::from(RAD);
    let (fx, fy, lw) = (f64::from(cx), f64::from(cy), f64::from(line_width));
    let moving_x = fy * radf(rotation).cos();
    let moving_y = fx * radf(rotation).sin();
    let mut s = Scan::default();
    if moving_x.abs() > moving_y.abs() {
        if moving_x > 0.0 {
            let t = radd(f64::from(rotation)).tan();
            s.scan_y = f64::from(cy.wrapping_add(line_width)) + fx * t.abs();
            s.start_y = if moving_y > 0.0 { fx * t.abs() + lw } else { lw };
            s.start_x = 0.0;
        } else {
            let t = radd(f64::from(rotation) + 180.0).tan();
            s.scan_y = -(f64::from(cy.wrapping_add(line_width)) + fx * t.abs());
            s.start_y = if moving_y < 0.0 { s.scan_y } else { -f64::from(cy.wrapping_add(line_width)) };
            s.start_x = -fx;
        }
        s.scan_x = 0.0;
        s.cd = (f64::from(cx.wrapping_mul(cx)) + s.scan_y.abs() * s.scan_y.abs()).sqrt().ceil() as u32;
    } else {
        if moving_y < 0.0 {
            let t = radd(f64::from(rotation) + 270.0).tan();
            s.scan_x = f64::from(cx.wrapping_add(line_width)) + fy * t.abs();
            s.start_x = if moving_x > 0.0 { fy * t.abs() + lw } else { lw };
            s.start_y = -fy;
        } else {
            let t = radd(f64::from(rotation) + 90.0).tan();
            s.scan_x = -(fx + fy * t.abs() + lw);
            s.start_x = if moving_x < 0.0 { s.scan_x } else { -f64::from(cx.wrapping_add(line_width)) };
            s.start_y = 0.0;
        }
        s.scan_y = 0.0;
        s.cd = (f64::from(cy.wrapping_mul(cy)) + s.scan_x.abs() * s.scan_x.abs()).sqrt().ceil() as u32;
    }
    s
}

/// Avancée d'une image : `scan_width`, `factor`, `new_line_position`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Advance {
    pub width: u32,
    pub factor: f64,
    pub new_position: f32,
}

/// Début de `tws_video_render` : où la ligne arrive et de combien elle
/// avance.
pub fn advance(scan: &Scan, duration: f64, scan_duration: u64, line_position: f32) -> Advance {
    let frac = duration * 1000.0 / scan_duration as f64;
    let (new_position, factor) = if scan.scan_x.abs() > scan.scan_y.abs() {
        ((scan.scan_x.abs() * frac) as f32, f64::from(line_position) / scan.scan_x.abs())
    } else {
        ((scan.scan_y.abs() * frac) as f32, f64::from(line_position) / scan.scan_y.abs())
    };
    Advance { width: (new_position - line_position).ceil() as u32, factor, new_position }
}

/// État du filtre entre deux images.
#[derive(Debug, Default)]
pub struct State {
    /// `duration` (secondes depuis l'activation).
    pub duration: f64,
    pub line_position: f32,
    /// `processed_frame`
    pub processed: bool,
    /// `scan_render` (rendu au moins une fois).
    pub scan: Option<TexId>,
    /// Paires de textures de `bg_line_render` et `line_render` : la bande
    /// change de taille d'une image à l'autre (avancée de n ou n + 1
    /// pixels), chacune garde sa taille.
    pub bands: [[Option<TexId>; 2]; 2],
    /// Dernière texture prise de chaque paire.
    pub last: [usize; 2],
}

impl State {
    pub fn textures(&self) -> Vec<TexId> {
        self.scan.iter().chain(self.bands.iter().flatten().flatten()).copied().collect()
    }
}

const ONE_ZERO: Blend = Blend::Funcs { enabled: true, src_c: 1, dst_c: 0, src_a: 1, dst_a: 0, op: 0 };
const ALPHA: Blend = Blend::Funcs { enabled: true, src_c: 4, dst_c: 5, src_a: 4, dst_a: 5, op: 0 };
const DST_ALPHA: Blend = Blend::Funcs { enabled: true, src_c: 8, dst_c: 0, src_a: 8, dst_a: 0, op: 0 };

/// `gs_draw_sprite` d'un effet de base (`default.effect` « Draw » avec une
/// texture, `solid.effect` « Solid » avec une couleur) dans une cible
/// `target` (`gs_ortho(0, w, 0, h, -100, 100)`), sous la pile `st`.
fn sprite(
    texture: Option<(FxTex, bool)>,
    color: Option<[f32; 4]>,
    size: (u32, u32),
    target: (u32, u32),
    st: &Stack,
    blend: Blend,
    srgb: bool,
) -> Option<Node> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    let id = if texture.is_some() { 0 } else { 3 };
    let effect = crate::scripting_lua::gfx::base_effect(id)?;
    let technique = effect.techniques.iter().position(|t| t.name == if id == 0 { "Draw" } else { "Solid" })?;
    let proj = ortho(0.0, target.0 as f32, 0.0, target.1 as f32, -100.0, 100.0);
    let values = match color {
        Some(c) => vec![("color".to_owned(), c.iter().flat_map(|f| f.to_le_bytes()).collect())],
        None => Vec::new(),
    };
    Some(Node::Effect(Box::new(EffectNode {
        effect,
        key: crate::scripting_lua::gfx::fx_key(id),
        technique,
        pass: 0,
        values,
        textures: texture.map(|(t, s)| vec![("image".to_owned(), t, s)]).unwrap_or_default(),
        xf: obs_scene::Affine2::IDENTITY,
        width: size.0 as f32,
        height: size.1 as f32,
        flip: 0,
        blend,
        srgb,
        view_proj: Some(to_view_proj(&st.0, &proj)),
    })))
}

/// Pile de `bg_line_render` et `line_render` : la bande centrée sur la
/// ligne, tournée à l'envers, la cible décalée de l'avancée.
fn band_stack(scan: &Scan, a: &Advance, rotation: f32) -> Stack {
    let mut st = Stack(IDENTITY);
    st.translate(scan.cd.wrapping_add(a.width) as f32, 0.0, 0.0);
    st.rotate(0.0, 0.0, -1.0, rotation * RAD);
    st.translate((-a.factor * scan.scan_x + scan.start_x) as f32, (-a.factor * scan.scan_y + scan.start_y) as f32, 0.0);
    st
}

/// Largeur des bandes : `(cd + scan_width) * 2`.
pub fn band_width(scan: &Scan, a: &Advance) -> u32 {
    scan.cd.wrapping_add(a.width).wrapping_mul(2)
}

/// `bg_line_render` : l'image de fond étirée à la taille de la cible, dans
/// une bande de la hauteur de l'avancée.
pub fn background(scan: &Scan, a: &Advance, p: &Params, image: TexId, size: (u32, u32)) -> ((u32, u32), Vec<Node>) {
    let band = (band_width(scan, a), a.width);
    let st = band_stack(scan, a, p.rotation);
    let nodes = sprite(Some((FxTex::Tex(image), false)), None, size, band, &st, ONE_ZERO, false);
    (band, nodes.into_iter().collect())
}

/// `line_render` : la cible (`obs_source_video_render`), dans une bande de
/// la hauteur de l'avancée (balayage transparent) ou de la diagonale.
pub fn line(scan: &Scan, a: &Advance, p: &Params, target: Vec<Node>, size: (u32, u32)) -> ((u32, u32), Vec<Node>) {
    let band = (band_width(scan, a), if p.transparent { a.width } else { scan.cd });
    let st = band_stack(scan, a, p.rotation);
    let input = FxTex::Nodes { width: size.0, height: size.1, nodes: target };
    let nodes = sprite(Some((input, true)), None, size, band, &st, ONE_ZERO, true);
    (band, nodes.into_iter().collect())
}

/// `scan_render` : la bande posée à sa place (avec le fond, puis ce qui
/// suit la ligne effacé), puis la ligne.
pub fn scan(
    scan: &Scan,
    a: &Advance,
    p: &Params,
    background: Option<TexId>,
    line: Option<(TexId, (u32, u32))>,
    size: (u32, u32),
) -> Vec<Node> {
    let mut out = Vec::new();
    let mut st = Stack(IDENTITY);
    st.translate((a.factor * scan.scan_x - scan.start_x) as f32, (a.factor * scan.scan_y - scan.start_y) as f32, 0.0);
    st.rotate(0.0, 0.0, 1.0, p.rotation * RAD);
    st.translate(-(a.width.wrapping_add(scan.cd) as f32), 0.0, 0.0);
    let lw = p.line_width;
    let wide = scan.cd.wrapping_add(lw).wrapping_add(a.width).wrapping_mul(2);
    let mut blend = ONE_ZERO;
    if a.width > 0 {
        if let Some(bg) = background {
            let band = (band_width(scan, a), a.width);
            out.extend(sprite(Some((FxTex::Tex(bg), false)), None, band, size, &st, blend, false));
            let mut pushed = Stack(st.0);
            pushed.translate(-(lw as f32), a.width as f32, 0.0);
            out.extend(sprite(None, Some([0.0; 4]), (wide, scan.cd), size, &pushed, blend, false));
            blend = ALPHA;
        }
        if let Some((tex, band)) = line {
            out.extend(sprite(Some((FxTex::Tex(tex), false)), None, band, size, &st, blend, false));
        }
    }
    st.translate(-(lw as f32), a.width as f32, 0.0);
    let blend = if p.dst_line_opacity { DST_ALPHA } else { ALPHA };
    out.extend(sprite(None, Some(p.line_color), (wide, lw), size, &st, blend, false));
    out
}

impl crate::App {
    /// `tws_enable_hotkey`, `tws_disable_hotkey` (et ceux de Recursion
    /// Effect) : le filtre activé ou désactivé, sans étape d'annulation
    /// (rien s'il l'est déjà).
    pub(crate) fn filter_toggle_hotkey(&mut self, filter: &str, on: bool) -> bool {
        let Ok(l) = &self.loaded else { return false };
        let Some(parent) = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .find(|s| s.filters.iter().any(|f| f.uuid == filter && f.enabled != on))
            .map(|s| s.uuid.clone())
        else {
            return false;
        };
        let Some(doc) = self.doc.as_mut() else { return false };
        doc.edit_source_quiet(&parent, |s| {
            if let Some(f) = s.filters.iter_mut().find(|f| f.uuid == filter) {
                f.enabled = on;
            }
        })
    }
}

/// Matrice d'une pile (pour les essais).
#[cfg(test)]
fn apply(m: &crate::effect_3d::M4, x: f32, y: f32) -> (f32, f32) {
    (x * m[0][0] + y * m[1][0] + m[3][0], x * m[0][1] + y * m[1][1] + m[3][1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `calc_scan` aux quatre directions, valeurs du C.
    #[test]
    fn balayage_selon_l_angle() {
        // 0° : vers le bas.
        let s = calc_scan(100, 100, 0.0, 3);
        assert_eq!((s.start_x, s.start_y, s.scan_x, s.scan_y, s.cd), (0.0, 3.0, 0.0, 103.0, 144));
        // 90° : vers la gauche (la ligne avance de droite à gauche).
        let s = calc_scan(200, 100, 90.0, 3);
        assert_eq!(s.scan_y, 0.0);
        assert!(s.scan_x < 0.0 && (s.scan_x + 203.0).abs() < 1e-3, "{s:?}");
        assert_eq!(s.start_y, 0.0);
        // 180° : vers le haut.
        let s = calc_scan(100, 100, 180.0, 3);
        assert!((s.scan_y + 103.0).abs() < 1e-3 && s.start_x == -100.0, "{s:?}");
        // 270° : vers la droite.
        let s = calc_scan(200, 100, 270.0, 0);
        assert!((s.scan_x - 200.0).abs() < 1e-3 && s.start_y == -100.0 && s.cd == 224, "{s:?}");
        // 30° : en biais, la diagonale couvre l'avancée.
        let s = calc_scan(100, 100, 30.0, 3);
        let t = (30.0f64 * f64::from(RAD)).tan();
        assert!((s.scan_y - (103.0 + 100.0 * t)).abs() < 1e-9 && (s.start_y - (100.0 * t + 3.0)).abs() < 1e-9);
        // Cible vide.
        assert_eq!(calc_scan(0, 10, 0.0, 3).scan_x, 1.0);
    }

    /// Avancée : proportion du temps écoulé, en pixels entiers vers le haut.
    #[test]
    fn avancee_et_reglages() {
        let s = calc_scan(100, 100, 0.0, 3);
        let a = advance(&s, 1.0, 10000, 0.0);
        assert_eq!((a.width, a.factor), (11, 0.0));
        assert!((a.new_position - 10.3).abs() < 1e-5);
        let b = advance(&s, 2.0, 10000, a.new_position);
        assert_eq!(b.width, 11);
        assert!((b.factor - f64::from(a.new_position) / 103.0).abs() < 1e-12);
        let p = Params::read(&Data::from_json("{}").unwrap());
        assert_eq!((p.scan_duration, p.line_width, p.rotation), (10000, 3, 0.0));
        // 0xffffff55 : rouge 0x55, vert et bleu pleins ; opacité 100 %.
        assert_eq!(p.line_color, [0x55 as f32 / 255.0, 1.0, 1.0, 1.0]);
        let p = Params::read(&Data::from_json(r#"{"line_opacity": 50.0, "rotation": 450.0}"#).unwrap());
        assert_eq!((p.line_color[3], p.rotation), (0.5, 90.0));
        let props = properties();
        for k in ["scan_duration", "line_width", "line_color", "dst_line_opacity", "line_opacity", "rotation"] {
            assert!(props.get(k).is_some(), "{k}");
        }
        assert!(props.get("transparent").is_some() && props.get("image").is_some());
    }

    /// Piles de la bande et du balayage : à 0°, une ligne de la cible
    /// revient à sa place dans le balayage.
    #[test]
    fn bande_remise_en_place() {
        let s = calc_scan(100, 100, 0.0, 3);
        let a = advance(&s, 2.0, 10000, 10.3);
        let band = band_stack(&s, &a, 0.0);
        // Point (x, y) de la cible → bande → balayage.
        let (bx, by) = apply(&band.0, 40.0, 50.0);
        let mut st = Stack(IDENTITY);
        st.translate((a.factor * s.scan_x - s.start_x) as f32, (a.factor * s.scan_y - s.start_y) as f32, 0.0);
        st.rotate(0.0, 0.0, 1.0, 0.0);
        st.translate(-(a.width.wrapping_add(s.cd) as f32), 0.0, 0.0);
        let (x, y) = apply(&st.0, bx, by);
        assert!((x - 40.0).abs() < 1e-3 && (y - 50.0).abs() < 1e-3, "{x} {y}");
        let p = Params::read(&Data::from_json("{}").unwrap());
        let nodes = scan(&s, &a, &p, None, Some((1, (band_width(&s, &a), s.cd))), (100, 100));
        assert_eq!(nodes.len(), 2, "bande et ligne");
        let nodes = scan(&s, &a, &p, Some(2), Some((1, (band_width(&s, &a), s.cd))), (100, 100));
        assert_eq!(nodes.len(), 4, "fond, effacement, bande et ligne");
    }
}
