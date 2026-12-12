//! Filtre « 3D Effect » d'Exeldro (3D Effect 0.1.5, `3d-effect.c`) : sa
//! cible est rendue dans une texture de sa taille avec une projection en
//! perspective (champ de vision) ou orthographique, après échelle,
//! position, rotation sur les trois axes et cisaillement ; la texture est
//! ensuite dessinée à la place de la cible (ONE, INVSRCALPHA, en sRGB).
//!
//! Les matrices sont calculées comme la pile de libobs (`gs_perspective`,
//! `device_frustum`, `gs_matrix_*` qui multiplient à gauche, puis
//! `UpdateViewProjMatrix` de Direct3D 11) et données telles quelles au
//! dessin : `default.effect` place les sommets avec ce `ViewProj`.
//! Écarts : la cible est d'abord rendue à plat dans une texture de sa
//! taille, puis cette texture est projetée (le module projette chaque
//! dessin de la cible : identique pour une cible d'un seul dessin, ce qui
//! dépasse de la cible est coupé ici) ; l'interpolation entre deux filtres
//! par la transition de Move n'est pas reprise.

use crate::scripting_lua::gfx::FILTER_INPUT;
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, GroupType, Properties, PropertyContainer, TextType};
use obs_video::{Blend, EffectNode, FxTex, Node};

pub const ID: &str = "3d_effect_filter";
/// `obs_module_text("3DEffect")` (le module n'a pas de traduction
/// française : OBS l'affiche en anglais).
pub const NAME: &str = "3D Effect";

pub const MODE_PERSPECTIVE: i64 = 0;
pub const MODE_ORTHOGRAPHIC: i64 = 1;

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/3d-effect.1692/\">3D Effect</a> (0.1.5) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

pub(crate) type M4 = [[f32; 4]; 4];

/// `effect_3d_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_double("fov", 90.0);
    s.set_default_double("scale_x", 100.0);
    s.set_default_double("scale_y", 100.0);
    s.set_default_double("shear_x", 0.0);
    s.set_default_double("shear_y", 0.0);
}

/// `effect_3d_properties`
pub fn properties() -> Properties {
    let mut ppts = Properties::new();
    if let Some(p) = ppts.add_list("mode", "Mode", ComboType::List, ComboFormat::Int) {
        p.list_add_int("Perspective", MODE_PERSPECTIVE);
        p.list_add_int("Orthographique", MODE_ORTHOGRAPHIC);
    }
    ppts.add_float_slider("fov", "Champ de vision", 0.1, 180.0, 0.01);
    let mut rot = Properties::new();
    for (k, label) in [("rot_x", "Rotation X"), ("rot_y", "Rotation Y"), ("rot_z", "Rotation Z")] {
        if let Some(p) = rot.add_float_slider(k, label, -180.0, 180.0, 0.01) {
            p.float_set_suffix(Some("° Deg"));
        }
    }
    ppts.add_group("rot", "Rotation", GroupType::Normal, rot);
    let mut pos = Properties::new();
    for (k, label) in [("pos_x", "Position X"), ("pos_y", "Position Y"), ("pos_z", "Position Z")] {
        if let Some(p) = pos.add_float(k, label, -100_000.0, 100_000.0, 1.0) {
            p.float_set_suffix(Some(" px"));
        }
    }
    ppts.add_group("pos", "Position", GroupType::Normal, pos);
    let mut scale = Properties::new();
    for (k, label) in [("scale_x", "Échelle X"), ("scale_y", "Échelle Y")] {
        if let Some(p) = scale.add_float(k, label, 0.0, 10_000.0, 1.0) {
            p.float_set_suffix(Some("%"));
        }
    }
    ppts.add_group("scale", "Échelle", GroupType::Normal, scale);
    let mut shear = Properties::new();
    for (k, label) in [("shear_x", "Cisaillement X"), ("shear_y", "Cisaillement Y")] {
        if let Some(p) = shear.add_float_slider(k, label, -200.0, 200.0, 0.01) {
            p.float_set_suffix(Some("%"));
        }
    }
    ppts.add_group("shear", "Cisaillement", GroupType::Normal, shear);
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// `struct effect_3d`, lue par `effect_3d_update`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub mode: i64,
    pub fov: f32,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 2],
    pub shear: [f32; 2],
}

impl Params {
    /// `effect_3d_update` (réglages avec leurs valeurs par défaut).
    pub fn read(s: &Data) -> Self {
        let d = |k: &str| s.get_double(k) as f32;
        Self {
            mode: s.get_int("mode"),
            fov: d("fov"),
            rotation: [d("rot_x"), d("rot_y"), d("rot_z")],
            position: [d("pos_x"), d("pos_y"), d("pos_z")],
            scale: [d("scale_x") / 100.0, d("scale_y") / 100.0],
            shear: [d("shear_x") / 100.0, d("shear_y") / 100.0],
        }
    }
}

/// `matrix4_mul` (vecteurs en ligne : `a` s'applique d'abord).
fn mul(a: &M4, b: &M4) -> M4 {
    let mut r = [[0.0f32; 4]; 4];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j] + a[i][3] * b[3][j];
        }
    }
    r
}

pub(crate) const IDENTITY: M4 =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// Pile de matrices de libobs : chaque opération s'applique aux sommets
/// avant les précédentes (`matrix4_*_i`, `gs_matrix_mul`).
pub(crate) struct Stack(pub(crate) M4);

impl Stack {
    pub(crate) fn pre(&mut self, m: &M4) {
        self.0 = mul(m, &self.0);
    }

    /// `gs_matrix_translate3f` (`matrix4_translate3v_i`).
    pub(crate) fn translate(&mut self, x: f32, y: f32, z: f32) {
        self.pre(&[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]]);
    }

    /// `gs_matrix_scale3f` (`matrix4_scale_i`).
    pub(crate) fn scale(&mut self, x: f32, y: f32, z: f32) {
        self.pre(&[[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    }

    /// `gs_matrix_rotaa4f` : `quat_from_axisang` puis `matrix4_from_quat`.
    pub(crate) fn rotate(&mut self, x: f32, y: f32, z: f32, angle: f32) {
        let half = angle * 0.5;
        let s = half.sin();
        let q = [x * s, y * s, z * s, half.cos()];
        let norm = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
        let k = if norm > 0.0 { 2.0 / norm } else { 0.0 };
        let (xx, yy, zz) = (q[0] * q[0] * k, q[1] * q[1] * k, q[2] * q[2] * k);
        let (xy, xz, yz) = (q[0] * q[1] * k, q[0] * q[2] * k, q[1] * q[2] * k);
        let (wx, wy, wz) = (q[3] * q[0] * k, q[3] * q[1] * k, q[3] * q[2] * k);
        self.pre(&[
            [1.0 - (yy + zz), xy + wz, xz - wy, 0.0],
            [xy - wz, 1.0 - (xx + zz), yz + wx, 0.0],
            [xz + wy, yz - wx, 1.0 - (xx + yy), 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
    }
}

/// `device_ortho` de Direct3D 11.
pub(crate) fn ortho(left: f32, right: f32, top: f32, bottom: f32, near: f32, far: f32) -> M4 {
    let (rml, bmt, fmn) = (right - left, bottom - top, far - near);
    let mut m = [[0.0f32; 4]; 4];
    m[0][0] = 2.0 / rml;
    m[3][0] = (left + right) / -rml;
    m[1][1] = 2.0 / -bmt;
    m[3][1] = (bottom + top) / bmt;
    m[2][2] = 1.0 / fmn;
    m[3][2] = near / -fmn;
    m[3][3] = 1.0;
    m
}

/// `gs_perspective` puis `device_frustum` de Direct3D 11.
fn perspective(angle: f32, aspect: f32, near: f32, far: f32) -> M4 {
    let ymax = near * (angle.to_radians() * 0.5).tan();
    let ymin = -ymax;
    let (left, right, top, bottom) = (ymin * aspect, ymax * aspect, ymin, ymax);
    let (rml, bmt, fmn) = (right - left, bottom - top, far - near);
    let mut m = [[0.0f32; 4]; 4];
    m[0][0] = 2.0 * near / rml;
    m[2][0] = (left + right) / -rml;
    m[1][1] = 2.0 * near / -bmt;
    m[2][1] = (bottom + top) / bmt;
    m[2][2] = far / fmn;
    m[3][2] = (near * far) / -fmn;
    m[2][3] = 1.0;
    m
}

/// `ViewProj` du rendu de la cible dans la texture (`effect_3d_video_render`
/// sans transition de Move) : projection et pile de matrices du module,
/// puis `UpdateViewProjMatrix` (colonne z inversée, produit, transposée).
pub fn view_proj(p: &Params, w: f32, h: f32) -> [f32; 16] {
    let far = (1u32 << 22) as f32;
    let mut st = Stack(IDENTITY);
    let proj = if p.mode == MODE_ORTHOGRAPHIC {
        ortho(-1.0, 1.0, -1.0, 1.0, -far, far)
    } else {
        // `gs_ortho(0, w, 0, h, -100, 100)` est aussitôt remplacé.
        let proj = perspective(p.fov, w / h, 1.0 / far, far);
        st.translate(0.0, 0.0, -1.0);
        st.scale(w / h, 1.0, 1.0);
        proj
    };
    st.scale(p.scale[0], p.scale[1], 1.0);
    st.translate(p.position[0] / w * 2.0, p.position[1] / h * 2.0, p.position[2] / (w + h));
    st.scale(h / w, 1.0, 1.0);
    st.rotate(1.0, 0.0, 0.0, p.rotation[0].to_radians());
    st.rotate(0.0, 1.0, 0.0, p.rotation[1].to_radians());
    st.rotate(0.0, 0.0, 1.0, p.rotation[2].to_radians());
    st.scale(w / h, 1.0, 1.0);
    let mut shear = IDENTITY;
    shear[1][0] = -p.shear[0];
    shear[0][1] = p.shear[1];
    st.pre(&shear);
    st.translate(-1.0, -1.0, 0.0);
    st.scale(2.0 / w, 2.0 / h, 1.0);
    to_view_proj(&st.0, &proj)
}

/// `UpdateViewProjMatrix` de Direct3D 11 : colonne z de la vue inversée,
/// produit par la projection, transposée.
pub(crate) fn to_view_proj(view: &M4, proj: &M4) -> [f32; 16] {
    let mut view = *view;
    for row in &mut view {
        row[2] = -row[2];
    }
    let vp = mul(&view, proj);
    let mut out = [0.0f32; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = vp[i % 4][i / 4];
    }
    out
}

/// Dessin de `default.effect` (« Draw ») : `image` lue en sRGB, cible en
/// sRGB.
fn draw(image: FxTex, size: (u32, u32), blend: Blend, view_proj: Option<[f32; 16]>) -> Option<Node> {
    let effect = crate::scripting_lua::gfx::base_effect(0)?;
    let technique = effect.techniques.iter().position(|t| t.name == "Draw")?;
    Some(Node::Effect(Box::new(EffectNode {
        effect,
        key: crate::scripting_lua::gfx::fx_key(0),
        technique,
        pass: 0,
        values: vec![("multiplier".to_owned(), 1.0f32.to_le_bytes().to_vec())],
        textures: vec![("image".to_owned(), image, true)],
        xf: obs_scene::Affine2::IDENTITY,
        width: size.0 as f32,
        height: size.1 as f32,
        flip: 0,
        blend,
        srgb: true,
        view_proj,
    })))
}

/// `effect_3d_video_render` : la cible (`FILTER_INPUT`) projetée dans une
/// texture de sa taille, mélange coupé (`gs_enable_blending(false)`), puis
/// `effect_3d_draw_frame` : la texture en ONE, INVSRCALPHA.
pub fn render(p: &Params, size: (u32, u32)) -> Vec<Node> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let off = Blend::Funcs { enabled: false, src_c: 1, dst_c: 0, src_a: 1, dst_a: 0, op: 0 };
    let Some(inner) = draw(FxTex::Tex(FILTER_INPUT), size, off, Some(view_proj(p, w, h))) else {
        return Vec::new();
    };
    let tex = FxTex::Nodes { width: size.0, height: size.1, nodes: vec![inner] };
    draw(tex, size, Blend::Premultiplied, None).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(s: &str) -> Params {
        let mut d = Data::from_json(s).unwrap();
        defaults(&mut d);
        Params::read(&d)
    }

    /// Un point de la texture, par le `ViewProj` du shader
    /// (`mul(float4(pos, 1), ViewProj)`), en pixels de la cible.
    fn project(vp: &[f32; 16], x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
        let c = |col: usize| x * vp[col * 4] + y * vp[col * 4 + 1] + vp[col * 4 + 3];
        let (cx, cy, cw) = (c(0), c(1), c(3));
        ((cx / cw + 1.0) * 0.5 * w, (1.0 - cy / cw) * 0.5 * h)
    }

    /// Réglages par défaut (perspective à 90°) : la cible reste à sa place,
    /// coins aux coins.
    #[test]
    fn neutre_comme_le_module() {
        let p = params("{}");
        assert_eq!((p.fov, p.scale, p.mode), (90.0, [1.0, 1.0], MODE_PERSPECTIVE));
        for mode in [MODE_PERSPECTIVE, MODE_ORTHOGRAPHIC] {
            let vp = view_proj(&Params { mode, ..p }, 1280.0, 720.0);
            for (x, y) in [(0.0, 0.0), (1280.0, 0.0), (0.0, 720.0), (1280.0, 720.0), (640.0, 360.0)] {
                let (px, py) = project(&vp, x, y, 1280.0, 720.0);
                assert!((px - x).abs() < 0.05 && (py - y).abs() < 0.05, "mode {mode} : ({x},{y}) -> ({px},{py})");
            }
        }
    }

    /// Échelle 50 % : moitié de la taille, centrée ; position X de 100 px :
    /// décalée de 100 px ; rotation Z de 90° : un quart de tour autour du
    /// centre (en pixels carrés).
    #[test]
    fn echelle_position_rotation() {
        let (w, h) = (1280.0, 720.0);
        let vp = view_proj(&params(r#"{"scale_x": 50, "scale_y": 50}"#), w, h);
        let (x, y) = project(&vp, 0.0, 0.0, w, h);
        assert!((x - 320.0).abs() < 0.05 && (y - 180.0).abs() < 0.05, "({x},{y})");
        let vp = view_proj(&params(r#"{"pos_x": 100, "mode": 1}"#), w, h);
        let (x, y) = project(&vp, 640.0, 360.0, w, h);
        assert!((x - 740.0).abs() < 0.05 && (y - 360.0).abs() < 0.05, "({x},{y})");
        let vp = view_proj(&params(r#"{"rot_z": 90, "mode": 1}"#), w, h);
        let (x, y) = project(&vp, 640.0 + 100.0, 360.0, w, h);
        assert!((x - 640.0).abs() < 0.05 && ((y - 360.0).abs() - 100.0).abs() < 0.05, "({x},{y})");
    }

    /// Proposé dans « Ajouter » d'une source vidéo, avec les réglages du
    /// module (groupes compris).
    #[test]
    fn propose_avec_ses_reglages() {
        let video = crate::props_filters::VIDEO;
        assert!(crate::props_filters::addable(false, video).iter().any(|t| t.id == ID && t.name == NAME));
        let p = properties();
        for k in ["mode", "fov", "rot", "pos", "scale", "shear", "plugin_info"] {
            assert!(p.get(k).is_some(), "{k}");
        }
    }

    /// Rotation Y en perspective : le bord qui s'éloigne rapetisse, celui
    /// qui s'approche grandit (vraie perspective, pas une affine).
    #[test]
    fn perspective_rotation_y() {
        let (w, h) = (1280.0, 720.0);
        let vp = view_proj(&params(r#"{"rot_y": 30}"#), w, h);
        let left = project(&vp, 0.0, 720.0, w, h).1 - project(&vp, 0.0, 0.0, w, h).1;
        let right = project(&vp, 1280.0, 720.0, w, h).1 - project(&vp, 1280.0, 0.0, w, h).1;
        assert!((left - right).abs() > 50.0, "gauche {left}, droite {right}");
        assert!(left.max(right) > 720.0 && left.min(right) < 720.0, "gauche {left}, droite {right}");
    }
}
