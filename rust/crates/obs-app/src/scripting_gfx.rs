//! Sources écrites en Lua (`obs-scripting-lua-source.c`) et la part de
//! l'API graphique de libobs qu'elles utilisent pour dessiner (`gs_*`,
//! `obs_source_draw`, `gs_image_file_ex_*`).
//!
//! `video_render` n'a pas de GPU sous la main : ses dessins sont notés
//! (matrice de libobs, état de mélange, effet et ses paramètres) puis
//! deviennent des nœuds du moteur vidéo ([`obs_video::Node`]), rendus avec
//! les scènes. Les textures des images partent au moteur au début de
//! l'image suivante (`App::script_gfx_flush`).
//!
//! Effets de base rendus : `OBS_EFFECT_DEFAULT` (« Draw »),
//! `OBS_EFFECT_OPAQUE` (« Draw »), `OBS_EFFECT_SOLID` (« Solid ») et
//! `OBS_EFFECT_PREMULTIPLIED_ALPHA` (« Draw ») ; une autre technique est
//! refusée avec un avertissement au journal du script.

use super::*;
use obs_scene::Affine2;
use obs_video::{Blend, Node as VNode, TexId};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

// ------------------------------------------------------------ types de sources

/// Un type de source défini par un script.
#[derive(Clone, Debug)]
pub struct ScriptType {
    pub id: &'static str,
    pub name: &'static str,
    /// `OBS_SOURCE_TYPE_*`
    pub kind: i64,
    pub flags: u32,
    /// Script qui le définit ; `None` une fois le script déchargé
    /// (`obs_enable_source_type(id, false)`).
    pub owner: Option<u64>,
}

thread_local! {
    /// `first_source_def` : les types restent connus après le
    /// déchargement de leur script, désactivés.
    static TYPES: RefCell<Vec<ScriptType>> = const { RefCell::new(Vec::new()) };
    /// Identifiants des textures des scripts, à part de ceux du moteur.
    static NEXT_TEX: Cell<TexId> = const { Cell::new(1 << 48) };
}

/// `cstrcache_get` : les textes gardés jusqu'à la fin du programme.
pub fn intern(s: &str) -> &'static str {
    static CACHE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(x) = c.iter().find(|x| **x == s) {
        return x;
    }
    let x: &'static str = Box::leak(s.to_owned().into_boxed_str());
    c.push(x);
    x
}

/// Types actifs (script chargé).
pub fn script_types() -> Vec<ScriptType> {
    TYPES.with(|t| t.borrow().iter().filter(|t| t.owner.is_some()).cloned().collect())
}

pub fn script_type(id: &str) -> Option<ScriptType> {
    TYPES.with(|t| t.borrow().iter().find(|t| t.id == id && t.owner.is_some()).cloned())
}

/// `undef_lua_script_sources` : les types du script sont désactivés.
pub fn disable_types(uid: u64) {
    TYPES.with(|t| {
        for x in t.borrow_mut().iter_mut().filter(|x| x.owner == Some(uid)) {
            x.owner = None;
        }
    });
}

/// Rappels lus dans la table à l'inscription (`get_callback_from_table`).
const SOURCE_FUNCS: [&str; 15] = [
    "create",
    "destroy",
    "get_width",
    "get_height",
    "get_properties",
    "update",
    "activate",
    "deactivate",
    "show",
    "hide",
    "video_tick",
    "video_render",
    "save",
    "load",
    "get_defaults",
];

/// `struct obs_lua_source`
#[derive(Clone)]
pub struct SrcDef {
    pub id: &'static str,
    pub name: &'static str,
    pub flags: u32,
    funcs: HashMap<&'static str, Function>,
}

impl SrcDef {
    pub fn f(&self, name: &str) -> Option<Function> {
        self.funcs.get(name).cloned()
    }
}

/// `lua_tointeger` d'un champ de la table.
fn table_int(t: &Table, k: &str) -> Result<i64> {
    Ok(match t.get::<Value>(k)? {
        Value::Integer(n) => n,
        Value::Number(n) => n as i64,
        Value::String(s) => s.to_str().ok().and_then(|s| s.trim().parse::<f64>().ok()).map_or(0, |n| n as i64),
        _ => 0,
    })
}

fn value_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(n) => Some(n.to_string()),
        Value::Number(n) => Some(lua_number_string(*n)),
        _ => None,
    }
}

/// `obs_lua_register_source`
fn register_source(lua: &Lua, a: &A) -> Result<MultiValue> {
    const F: &str = "obs_lua_register_source";
    if a.v.len() != 1 {
        log::warn!("[Lua] Wrong number of parameters for {F}");
        return none();
    }
    let Value::Table(def) = a.at(0).clone() else {
        log::warn!("[Lua] Wrong parameter type for parameter 1 of {F}");
        return none();
    };
    let id = value_string(&def.get::<Value>("id")?).unwrap_or_else(|| {
        log::warn!("[Lua] get_table_string_: no item 'id' of type string");
        String::new()
    });
    if id.is_empty() {
        return none();
    }
    let id = intern(&id);
    let existing = TYPES.with(|t| t.borrow().iter().find(|x| x.id == id).cloned());
    // Redéfinition par un autre script encore chargé : refusée.
    if existing.as_ref().is_some_and(|e| e.owner.is_some()) {
        return none();
    }
    let kind = table_int(&def, "type")?;
    let flags = table_int(&def, "output_flags")? as u32;
    let name = match def.get::<Value>("get_name")? {
        Value::Function(f) => f.call::<Value>(()).ok().and_then(|v| value_string(&v)),
        _ => None,
    }
    .unwrap_or_default();
    if name.is_empty() || flags == 0 {
        return none();
    }
    let mut funcs = HashMap::new();
    for k in SOURCE_FUNCS {
        match def.get::<Value>(k)? {
            Value::Function(f) => {
                funcs.insert(k, f);
            }
            Value::Nil => {}
            _ => log::warn!("[Lua] get_callback_from_table_: item '{k}' is not a function"),
        }
    }
    let name = intern(&name);
    let uid = st(lua).uid;
    // Un type déjà inscrit garde ses drapeaux (`obs_enable_source_type`).
    let flags = existing.as_ref().map_or(flags, |e| e.flags);
    TYPES.with(|t| {
        let mut t = t.borrow_mut();
        match t.iter_mut().find(|x| x.id == id) {
            Some(x) => {
                x.owner = Some(uid);
                x.name = name;
            }
            None => t.push(ScriptType { id, name, kind, flags, owner: Some(uid) }),
        }
    });
    st(lua).sources.push(SrcDef { id, name, flags, funcs });
    none()
}

// ------------------------------------------------------------ poignées

/// `gs_texture_t *`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LTex {
    pub id: TexId,
    pub w: u32,
    pub h: u32,
}

/// `gs_effect_t *` : un effet de base (`enum obs_base_effect`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LEffect(pub i64);

/// `gs_eparam_t *` : paramètre d'un effet de base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LParam(pub i64, pub &'static str);

handle!(LTex, LEffect, LParam);

pub const EFFECT_DEFAULT: i64 = 0;
const EFFECT_OPAQUE: i64 = 2;
const EFFECT_SOLID: i64 = 3;
const EFFECT_PREMULTIPLIED: i64 = 7;

/// Paramètres des effets de base (`default.effect`, `opaque.effect`,
/// `solid.effect`, `premultiplied_alpha.effect`…).
fn effect_param(effect: i64, name: &str) -> Option<&'static str> {
    let params: &[&'static str] = match effect {
        EFFECT_SOLID => &["ViewProj", "color", "randomvals1", "randomvals2", "randomvals3"],
        EFFECT_PREMULTIPLIED => &["ViewProj", "image"],
        0..=9 => &["ViewProj", "image", "multiplier"],
        _ => &[],
    };
    params.iter().find(|p| **p == name).copied()
}

/// Technique rendue par le moteur (une passe chacune).
fn technique_rendered(effect: i64, name: &str) -> bool {
    matches!((effect, name), (EFFECT_DEFAULT | EFFECT_OPAQUE | EFFECT_PREMULTIPLIED, "Draw") | (EFFECT_SOLID, "Solid"))
}

/// `struct vec3`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LVec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// `struct vec4`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LVec4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

macro_rules! vec_fields {
    ($t:ty, $($f:ident),*) => {
        impl UserData for $t {
            fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
                $(
                    f.add_field_method_get(stringify!($f), |_, v| Ok(v.$f));
                    f.add_field_method_set(stringify!($f), |_, v, x: f32| {
                        v.$f = x;
                        Ok(())
                    });
                )*
            }
        }
    };
}
vec_fields!(LVec3, x, y, z);
vec_fields!(LVec4, x, y, z, w);

/// `gs_image_file_ex_t`
#[derive(Default)]
pub struct LImage {
    loaded: bool,
    cx: u32,
    cy: u32,
    texture: Option<LTex>,
    frame_updated: bool,
    /// `texture_data` (image fixe, gardée jusqu'à la création de la texture).
    pixels: Option<Vec<u8>>,
    anim: Option<crate::video::Anim>,
}

impl UserData for LImage {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("loaded", |_, i| Ok(i.loaded));
        f.add_field_method_get("cx", |_, i| Ok(i.cx));
        f.add_field_method_get("cy", |_, i| Ok(i.cy));
        f.add_field_method_get("texture", |_, i| Ok(i.texture));
        f.add_field_method_get("is_animated_gif", |_, i| Ok(i.anim.is_some()));
        f.add_field_method_get("frame_updated", |_, i| Ok(i.frame_updated));
        f.add_field_method_get("cur_frame", |_, i| Ok(i.anim.as_ref().map_or(0, |a| a.cur_frame)));
        f.add_field_method_get("cur_loop", |_, i| Ok(i.anim.as_ref().map_or(0, |a| a.cur_loop)));
    }
}

// ------------------------------------------------------------ dessins

type M4 = [[f32; 4]; 4];
const IDENT: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn row_mul(r: [f32; 4], m: &M4) -> [f32; 4] {
    let c = |j: usize| r[0] * m[0][j] + r[1] * m[1][j] + r[2] * m[2][j] + r[3] * m[3][j];
    [c(0), c(1), c(2), c(3)]
}

/// `matrix4_mul_4x3_only`
fn mul_4x3(m1: &M4, m2: &M4) -> M4 {
    [row_mul(m1[0], m2), row_mul(m1[1], m2), row_mul(m1[2], m2), m2[3]]
}

/// `matrix4_translate3v_i`
fn translate_i(v: [f32; 3], m: &M4) -> M4 {
    [m[0], m[1], m[2], row_mul([v[0], v[1], v[2], 1.0], m)]
}

/// `matrix4_scale_i`
fn scale_i(v: [f32; 3], m: &M4) -> M4 {
    let s = [[v[0], 0.0, 0.0, 0.0], [0.0, v[1], 0.0, 0.0], [0.0, 0.0, v[2], 0.0], [0.0, 0.0, 0.0, 1.0]];
    mul_4x3(&s, m)
}

/// `matrix4_rotate_aa_i` : quaternion de l'axe et de l'angle
/// (`quat_from_axisang`, axe non normalisé) puis `matrix4_from_quat`.
fn rotate_aa_i(x: f32, y: f32, z: f32, angle: f32, m: &M4) -> M4 {
    let half = angle * 0.5;
    let s = half.sin();
    let q = [x * s, y * s, z * s, half.cos()];
    let norm = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    let k = if norm > 0.0 { 2.0 / norm } else { 0.0 };
    let (xx, yy, zz) = (q[0] * q[0] * k, q[1] * q[1] * k, q[2] * q[2] * k);
    let (xy, xz, yz) = (q[0] * q[1] * k, q[0] * q[2] * k, q[1] * q[2] * k);
    let (wx, wy, wz) = (q[3] * q[0] * k, q[3] * q[1] * k, q[3] * q[2] * k);
    let r = [
        [1.0 - (yy + zz), xy + wz, xz - wy, 0.0],
        [xy - wz, 1.0 - (xx + zz), yz + wx, 0.0],
        [xz + wy, yz - wx, 1.0 - (xx + yy), 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    mul_4x3(&r, m)
}

/// Partie plane de la matrice (projection orthographique : `z` n'a pas
/// d'effet sur l'image).
fn affine(m: &M4) -> Affine2 {
    Affine2 { a: m[0][0], b: m[0][1], c: m[1][0], d: m[1][1], tx: m[3][0], ty: m[3][1] }
}

const BLEND_ONE: i64 = 1;
const BLEND_SRCALPHA: i64 = 4;
const BLEND_INVSRCALPHA: i64 = 5;

/// `struct gs_blend_state`
#[derive(Clone, Copy, Debug, PartialEq)]
struct BlendState {
    enabled: bool,
    src_c: i64,
    dst_c: i64,
    src_a: i64,
    dst_a: i64,
}

/// `gs_reset_blend_state`
const BLEND_RESET: BlendState = BlendState {
    enabled: true,
    src_c: BLEND_SRCALPHA,
    dst_c: BLEND_INVSRCALPHA,
    src_a: BLEND_ONE,
    dst_a: BLEND_INVSRCALPHA,
};

/// Dessins d'un `video_render` et textures du script.
#[derive(Default)]
pub struct Gfx {
    drawing: bool,
    /// `gs_get_linear_srgb` pendant le rendu (`OBS_SOURCE_SRGB`).
    srgb: bool,
    nodes: Vec<VNode>,
    mat: Option<M4>,
    stack: Vec<M4>,
    blend: Option<BlendState>,
    blends: Vec<BlendState>,
    /// `gs_get_effect`
    effect: Option<i64>,
    /// Effets dont la passe est ouverte par `gs_effect_loop`.
    looping: HashSet<i64>,
    /// Paramètre « image » de chaque effet.
    images: HashMap<i64, LTex>,
    /// Paramètre « color » de l'effet uni.
    color: [f32; 4],
    /// Textures à envoyer au moteur et à détruire.
    pub uploads: Vec<(TexId, u32, u32, Vec<u8>)>,
    pub frees: Vec<TexId>,
    /// Textures vivantes du script.
    pub textures: HashSet<TexId>,
}

impl Gfx {
    /// Début d'un `video_render` : matrice et mélange de départ ;
    /// `effect` : effet déjà ouvert par l'appelant (source sans
    /// `OBS_SOURCE_CUSTOM_DRAW`, `obs_source_default_render`).
    pub fn begin(&mut self, srgb: bool, effect: Option<i64>) {
        self.drawing = true;
        self.srgb = srgb;
        self.nodes.clear();
        self.mat = Some(IDENT);
        self.stack.clear();
        self.blend = Some(BLEND_RESET);
        self.blends.clear();
        self.effect = effect;
        self.looping.clear();
        self.images.clear();
        self.color = [1.0; 4];
    }

    pub fn end(&mut self) -> Vec<VNode> {
        self.drawing = false;
        self.effect = None;
        self.looping.clear();
        std::mem::take(&mut self.nodes)
    }

    fn top(&mut self) -> &mut M4 {
        self.mat.get_or_insert(IDENT)
    }

    fn new_texture(&mut self, w: u32, h: u32, rgba: Vec<u8>) -> LTex {
        let id = NEXT_TEX.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        self.uploads.push((id, w, h, rgba));
        self.textures.insert(id);
        LTex { id, w, h }
    }

    fn free_texture(&mut self, id: TexId) {
        if self.textures.remove(&id) {
            self.uploads.retain(|u| u.0 != id);
            self.frees.push(id);
        }
    }

    fn node_blend(&self) -> Blend {
        let b = self.blend.unwrap_or(BLEND_RESET);
        if b.src_c == BLEND_ONE && b.dst_c == BLEND_INVSRCALPHA { Blend::Premultiplied } else { Blend::Straight }
    }

    /// `gs_draw_sprite` avec l'effet ouvert.
    fn sprite(&mut self, tex: Option<LTex>, flip: u32, width: u32, height: u32) {
        if !self.drawing {
            return;
        }
        if tex.is_none() && (width == 0 || height == 0) {
            log::error!("A sprite cannot be drawn without a width/height");
            return;
        }
        let w = if width != 0 { width as f32 } else { tex.map_or(0.0, |t| t.w as f32) };
        let h = if height != 0 { height as f32 } else { tex.map_or(0.0, |t| t.h as f32) };
        let Some(effect) = self.effect else { return };
        let mut local = Affine2::IDENTITY;
        if flip & 1 != 0 {
            local = Affine2 { a: -1.0, tx: w, ..Affine2::IDENTITY };
        }
        if flip & 2 != 0 {
            local = local.then(&Affine2 { d: -1.0, ty: h, ..Affine2::IDENTITY });
        }
        let xf = local.then(&affine(self.top()));
        let blend = self.node_blend();
        let node = match effect {
            EFFECT_SOLID => VNode::Solid { xf, width: w, height: h, color: self.color, blend, srgb: self.srgb },
            _ => {
                let Some(img) = self.images.get(&effect).copied() else { return };
                match effect {
                    EFFECT_OPAQUE => VNode::Opaque {
                        xf,
                        width: w,
                        height: h,
                        tex: img.id,
                        multiplier: 1.0,
                        tonemap: false,
                        opaque: true,
                    },
                    // Couleur multipliée par l'alpha puis ONE / INVSRCALPHA :
                    // le mélange d'une texture à alpha droit.
                    EFFECT_PREMULTIPLIED if blend == Blend::Premultiplied => VNode::Texture {
                        xf,
                        width: w,
                        height: h,
                        tex: img.id,
                        blend: Blend::Straight,
                        srgb: self.srgb,
                        point: false,
                    },
                    _ => VNode::Texture { xf, width: w, height: h, tex: img.id, blend, srgb: self.srgb, point: false },
                }
            }
        };
        self.nodes.push(node);
    }
}

/// `false` rendu tôt.
fn no() -> Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![Value::Boolean(false)]))
}

fn gfx(lua: &Lua) -> mlua::AppDataRefMut<'_, St> {
    st(lua)
}

const IT: &str = "gs_image_file_ex_t *";
const TT: &str = "gs_texture_t *";
const ET: &str = "gs_effect_t *";
const PT_: &str = "gs_eparam_t *";

fn image_mut(a: &A, i: usize) -> Result<Option<AnyUserData>> {
    match a.at(i) {
        Value::Nil => Ok(None),
        Value::UserData(u) if u.is::<LImage>() => Ok(Some(u.clone())),
        _ => Err(a.err(i, IT)),
    }
}

/// `gs_image_file_ex_init` : fichier lu et décodé (GIF animé compris).
fn image_init(image: &mut LImage, path: &str, alpha: i64) {
    *image = LImage::default();
    let mode = match alpha {
        1 => crate::video::Alpha::PremultiplySrgb,
        2 => crate::video::Alpha::Premultiply,
        _ => crate::video::Alpha::Straight,
    };
    match crate::video::decode_image(path, mode) {
        Some((size, rgba, anim)) => {
            image.loaded = true;
            (image.cx, image.cy) = size;
            if anim.is_none() {
                image.pixels = Some(rgba);
            }
            image.anim = anim;
        }
        None => log::warn!("gs_image_file_ex_init_internal: Failed to load file '{path}'"),
    }
}

pub fn gfx_fns(lua: &Lua, t: &Table) -> Result<()> {
    reg(lua, t, "obs_register_source", None, Box::new(register_source))?;
    for (k, v) in [
        ("OBS_EFFECT_DEFAULT", 0.0),
        ("OBS_EFFECT_DEFAULT_RECT", 1.0),
        ("OBS_EFFECT_OPAQUE", 2.0),
        ("OBS_EFFECT_SOLID", 3.0),
        ("OBS_EFFECT_BICUBIC", 4.0),
        ("OBS_EFFECT_LANCZOS", 5.0),
        ("OBS_EFFECT_BILINEAR_LOWRES", 6.0),
        ("OBS_EFFECT_PREMULTIPLIED_ALPHA", 7.0),
        ("OBS_EFFECT_REPEAT", 8.0),
        ("OBS_EFFECT_AREA", 9.0),
        ("GS_BLEND_ZERO", 0.0),
        ("GS_BLEND_ONE", 1.0),
        ("GS_BLEND_SRCCOLOR", 2.0),
        ("GS_BLEND_INVSRCCOLOR", 3.0),
        ("GS_BLEND_SRCALPHA", 4.0),
        ("GS_BLEND_INVSRCALPHA", 5.0),
        ("GS_BLEND_DSTCOLOR", 6.0),
        ("GS_BLEND_INVDSTCOLOR", 7.0),
        ("GS_BLEND_DSTALPHA", 8.0),
        ("GS_BLEND_INVDSTALPHA", 9.0),
        ("GS_BLEND_SRCALPHASAT", 10.0),
        ("GS_FLIP_U", 1.0),
        ("GS_FLIP_V", 2.0),
        ("GS_IMAGE_ALPHA_STRAIGHT", 0.0),
        ("GS_IMAGE_ALPHA_PREMULTIPLY_SRGB", 1.0),
        ("GS_IMAGE_ALPHA_PREMULTIPLY", 2.0),
    ] {
        t.raw_set(k, v)?;
    }

    // Contexte graphique : rien à prendre, les dessins sont notés.
    def!(lua, t, "obs_enter_graphics", 0, |l, a| none());
    def!(lua, t, "obs_leave_graphics", 0, |l, a| none());

    // Images.
    def!(lua, t, "gs_image_file_ex", 0, |l, a| ok(LImage::default()));
    def!(lua, t, "gs_image_file_ex_init", 3, |l, a| {
        let (img, path, alpha) = (image_mut(a, 0)?, a.str(1)?, a.i(2)?);
        if let Some(u) = img {
            let old = u.borrow::<LImage>()?.texture;
            if let Some(t) = old {
                gfx(l).gfx.free_texture(t.id);
            }
            image_init(&mut *u.borrow_mut::<LImage>()?, &path, alpha);
        }
        none()
    });
    def!(lua, t, "gs_image_file_ex_free", 1, |l, a| {
        if let Some(u) = image_mut(a, 0)? {
            let mut img = u.borrow_mut::<LImage>()?;
            if let Some(t) = img.texture {
                gfx(l).gfx.free_texture(t.id);
            }
            *img = LImage::default();
        }
        none()
    });
    def!(lua, t, "gs_image_file_ex_init_texture", 1, |l, a| {
        if let Some(u) = image_mut(a, 0)? {
            let mut img = u.borrow_mut::<LImage>()?;
            if !img.loaded {
                return none();
            }
            let rgba = match &img.anim {
                Some(an) => an.current().to_vec(),
                None => img.pixels.take().unwrap_or_default(),
            };
            let (w, h) = (img.cx, img.cy);
            img.texture = Some(gfx(l).gfx.new_texture(w, h, rgba));
        }
        none()
    });
    def!(lua, t, "gs_image_file_ex_tick", 2, |l, a| {
        let (img, elapsed) = (image_mut(a, 0)?, a.n(1)?);
        let Some(u) = img else { return no() };
        let mut img = u.borrow_mut::<LImage>()?;
        let changed = img.anim.as_mut().is_some_and(|an| an.tick(elapsed.max(0.0) as u64));
        img.frame_updated = changed;
        ok(changed)
    });
    def!(lua, t, "gs_image_file_ex_update_texture", 1, |l, a| {
        if let Some(u) = image_mut(a, 0)? {
            let mut img = u.borrow_mut::<LImage>()?;
            if let (Some(tex), Some(an)) = (img.texture, img.anim.as_ref()) {
                if img.frame_updated {
                    gfx(l).gfx.uploads.push((tex.id, tex.w, tex.h, an.current().to_vec()));
                }
                img.frame_updated = false;
            }
        }
        none()
    });
    def!(lua, t, "gs_texture_get_width", 1, |l, a| ok(a.ud::<LTex>(0, TT)?.map_or(0, |t| t.w)));
    def!(lua, t, "gs_texture_get_height", 1, |l, a| ok(a.ud::<LTex>(0, TT)?.map_or(0, |t| t.h)));

    // Effets.
    def!(lua, t, "obs_get_base_effect", 1, |l, a| {
        let n = a.i(0)?;
        ok((0..=9).contains(&n).then_some(LEffect(n)))
    });
    def!(lua, t, "gs_get_effect", 0, |l, a| ok(gfx(l).gfx.effect.map(LEffect)));
    def!(lua, t, "gs_effect_get_param_by_name", 2, |l, a| {
        let (e, name) = (a.ud::<LEffect>(0, ET)?, a.str(1)?);
        ok(e.and_then(|e| effect_param(e.0, &name).map(|p| LParam(e.0, p))))
    });
    def!(lua, t, "gs_effect_loop", 2, |l, a| {
        let (e, name) = (a.ud::<LEffect>(0, ET)?, a.str(1)?);
        let Some(LEffect(e)) = e else { return no() };
        let mut s = gfx(l);
        let g = &mut s.gfx;
        // Passe unique : le deuxième appel la ferme.
        if g.looping.remove(&e) {
            g.effect = None;
            return no();
        }
        if g.effect.is_some() {
            log::warn!("gs_effect_loop: An effect is already active");
            return no();
        }
        if !technique_rendered(e, &name) {
            drop(s);
            log_from(l, LOG_WARNING, &format!("gs_effect_loop : technique « {name} » de cet effet pas encore rendue"));
            return no();
        }
        g.looping.insert(e);
        g.effect = Some(e);
        ok(true)
    });
    for name in ["gs_effect_set_texture", "gs_effect_set_texture_srgb"] {
        reg(
            lua,
            t,
            name,
            Some((2, 2)),
            Box::new(|l, a| {
                let (p, tex) = (a.ud::<LParam>(0, PT_)?, a.ud::<LTex>(1, TT)?);
                if let Some(LParam(e, "image")) = p {
                    let g = &mut gfx(l).gfx;
                    match tex {
                        Some(t) => g.images.insert(e, t),
                        None => g.images.remove(&e),
                    };
                }
                none()
            }),
        )?;
    }
    def!(lua, t, "gs_effect_set_vec4", 2, |l, a| {
        let (p, v) = (a.ud::<LParam>(0, PT_)?, a.ud::<LVec4>(1, "struct vec4 *")?);
        if let (Some(LParam(EFFECT_SOLID, "color")), Some(v)) = (p, v) {
            gfx(l).gfx.color = [v.x, v.y, v.z, v.w];
        }
        none()
    });
    def!(lua, t, "gs_effect_set_color", 2, |l, a| {
        let (p, c) = (a.ud::<LParam>(0, PT_)?, a.n(1)? as u32);
        if let Some(LParam(EFFECT_SOLID, "color")) = p {
            // `vec4_from_rgba` : octets R, V, B, A du plus faible au plus fort.
            let ch = |s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
            gfx(l).gfx.color = [ch(0), ch(8), ch(16), ch(24)];
        }
        none()
    });

    // Dessins.
    def!(lua, t, "gs_draw_sprite", 4, |l, a| {
        let (tex, flip, w, h) = (a.ud::<LTex>(0, TT)?, a.n(1)? as u32, a.n(2)? as u32, a.n(3)? as u32);
        gfx(l).gfx.sprite(tex, flip, w, h);
        none()
    });
    def!(lua, t, "obs_source_draw", 6, |l, a| {
        let tex = a.ud::<LTex>(0, TT)?;
        let (x, y, cx, cy, flip) = (a.n(1)? as i32, a.n(2)? as i32, a.n(3)? as u32, a.n(4)? as u32, a.b(5)?);
        let Some(tex) = tex else {
            log::warn!("obs_source_draw: Null 'texture' parameter");
            return none();
        };
        let mut s = gfx(l);
        let g = &mut s.gfx;
        let Some(effect) = g.effect else {
            log::warn!("obs_source_draw: no active effect!");
            return none();
        };
        if effect_param(effect, "image").is_some() {
            g.images.insert(effect, tex);
        }
        let moved = x != 0 || y != 0;
        if moved {
            let m = *g.top();
            g.stack.push(m);
            *g.top() = translate_i([x as f32, y as f32, 0.0], &m);
        }
        g.sprite(Some(tex), if flip { 2 } else { 0 }, cx, cy);
        if moved && let Some(m) = g.stack.pop() {
            g.mat = Some(m);
        }
        none()
    });

    // Matrices.
    def!(lua, t, "gs_matrix_push", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        let m = *g.top();
        g.stack.push(m);
        none()
    });
    def!(lua, t, "gs_matrix_pop", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        match g.stack.pop() {
            Some(m) => g.mat = Some(m),
            None => log::error!("Tried to pop last matrix on stack"),
        }
        none()
    });
    def!(lua, t, "gs_matrix_identity", 0, |l, a| {
        *gfx(l).gfx.top() = IDENT;
        none()
    });
    def!(lua, t, "gs_matrix_translate3f", 3, |l, a| {
        let v = [a.n(0)? as f32, a.n(1)? as f32, a.n(2)? as f32];
        let g = &mut gfx(l).gfx;
        let m = *g.top();
        *g.top() = translate_i(v, &m);
        none()
    });
    def!(lua, t, "gs_matrix_translate", 1, |l, a| {
        if let Some(v) = a.ud::<LVec3>(0, "struct vec3 *")? {
            let g = &mut gfx(l).gfx;
            let m = *g.top();
            *g.top() = translate_i([v.x, v.y, v.z], &m);
        }
        none()
    });
    def!(lua, t, "gs_matrix_scale3f", 3, |l, a| {
        let v = [a.n(0)? as f32, a.n(1)? as f32, a.n(2)? as f32];
        let g = &mut gfx(l).gfx;
        let m = *g.top();
        *g.top() = scale_i(v, &m);
        none()
    });
    def!(lua, t, "gs_matrix_scale", 1, |l, a| {
        if let Some(v) = a.ud::<LVec3>(0, "struct vec3 *")? {
            let g = &mut gfx(l).gfx;
            let m = *g.top();
            *g.top() = scale_i([v.x, v.y, v.z], &m);
        }
        none()
    });
    def!(lua, t, "gs_matrix_rotaa4f", 4, |l, a| {
        let (x, y, z, r) = (a.n(0)? as f32, a.n(1)? as f32, a.n(2)? as f32, a.n(3)? as f32);
        let g = &mut gfx(l).gfx;
        let m = *g.top();
        *g.top() = rotate_aa_i(x, y, z, r, &m);
        none()
    });

    // Mélange.
    def!(lua, t, "gs_blend_state_push", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        let b = g.blend.unwrap_or(BLEND_RESET);
        g.blends.push(b);
        none()
    });
    def!(lua, t, "gs_blend_state_pop", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        if let Some(b) = g.blends.pop() {
            g.blend = Some(b);
        }
        none()
    });
    def!(lua, t, "gs_reset_blend_state", 0, |l, a| {
        gfx(l).gfx.blend = Some(BLEND_RESET);
        none()
    });
    def!(lua, t, "gs_enable_blending", 1, |l, a| {
        let on = a.b(0)?;
        let g = &mut gfx(l).gfx;
        g.blend.get_or_insert(BLEND_RESET).enabled = on;
        none()
    });
    def!(lua, t, "gs_blend_function", 2, |l, a| {
        let (src, dst) = (a.i(0)?, a.i(1)?);
        let g = &mut gfx(l).gfx;
        let b = g.blend.get_or_insert(BLEND_RESET);
        (b.src_c, b.dst_c, b.src_a, b.dst_a) = (src, dst, src, dst);
        none()
    });
    def!(lua, t, "gs_blend_function_separate", 4, |l, a| {
        let v = (a.i(0)?, a.i(1)?, a.i(2)?, a.i(3)?);
        let g = &mut gfx(l).gfx;
        let b = g.blend.get_or_insert(BLEND_RESET);
        (b.src_c, b.dst_c, b.src_a, b.dst_a) = v;
        none()
    });

    // Vecteurs.
    def!(lua, t, "vec3", 0, |l, a| ok(LVec3::default()));
    def!(lua, t, "vec3_set", 4, |l, a| {
        if let Some(Value::UserData(u)) = a.v.first()
            && let Ok(mut v) = u.borrow_mut::<LVec3>()
        {
            (v.x, v.y, v.z) = (a.n(1)? as f32, a.n(2)? as f32, a.n(3)? as f32);
        }
        none()
    });
    def!(lua, t, "vec4", 0, |l, a| ok(LVec4::default()));
    def!(lua, t, "vec4_set", 5, |l, a| {
        if let Some(Value::UserData(u)) = a.v.first()
            && let Ok(mut v) = u.borrow_mut::<LVec4>()
        {
            (v.x, v.y, v.z, v.w) = (a.n(1)? as f32, a.n(2)? as f32, a.n(3)? as f32, a.n(4)? as f32);
        }
        none()
    });
    def!(lua, t, "vec4_from_rgba", 2, |l, a| {
        let c = a.n(1)? as u32;
        if let Some(Value::UserData(u)) = a.v.first()
            && let Ok(mut v) = u.borrow_mut::<LVec4>()
        {
            let ch = |s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
            (v.x, v.y, v.z, v.w) = (ch(0), ch(8), ch(16), ch(24));
        }
        none()
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices_comme_libobs() {
        // Rotation d'un quart de tour autour du centre d'un carré de 500.
        let mut m = translate_i([250.0, 250.0, 0.0], &IDENT);
        m = rotate_aa_i(0.0, 0.0, 1.0, std::f32::consts::FRAC_PI_2, &m);
        m = translate_i([-250.0, -250.0, 0.0], &m);
        let a = affine(&m);
        let (x, y) = a.apply(250.0, 0.0);
        assert!((x - 500.0).abs() < 1e-3 && (y - 250.0).abs() < 1e-3, "{x} {y}");
        // Échelle puis translation : appliquées dans l'ordre inverse des appels.
        let m = scale_i([2.0, 3.0, 1.0], &translate_i([10.0, 20.0, 0.0], &IDENT));
        let (x, y) = affine(&m).apply(1.0, 1.0);
        assert_eq!((x, y), (12.0, 23.0));
    }
}
