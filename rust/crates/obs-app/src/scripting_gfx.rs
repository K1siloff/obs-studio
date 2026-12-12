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
//! Effets : ceux de base sont les fichiers de libobs compilés
//! (`libobs/data/*.effect`), ceux du script viennent de `gs_effect_create`
//! ou `gs_effect_create_from_file` ; chaque `gs_draw_sprite` devient un
//! nœud [`obs_video::EffectNode`] avec la technique, la passe et les
//! valeurs posées à ce moment. `Draw` des effets par défaut, opaque et
//! prémultiplié et `Solid` de l'effet uni restent des nœuds natifs du
//! moteur, au résultat identique.
//!
//! `gs_texrender_*` : ce qui est dessiné entre `begin` et `end` est gardé
//! comme nœuds, rendus à part quand la texture sert à un dessin. Les
//! filtres (`obs_source_process_filter_begin` / `_end`) dessinent la
//! texture [`FILTER_INPUT`], remplacée par leur cible au rendu.

use super::*;
use obs_scene::Affine2;
use obs_video::effect::{self as fxc, Effect, ParamType};
use obs_video::{Blend, EffectNode, FxTex, Node as VNode, TexId};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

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
    /// Identifiants des effets et textures de rendu des scripts (après
    /// ceux des effets de base).
    static NEXT_FX: Cell<i64> = const { Cell::new(100) };
    /// Effets de base compilés une fois (`obs_init_graphics`).
    static BASE: RefCell<HashMap<i64, Option<Arc<Effect>>>> = RefCell::new(HashMap::new());
}

fn next_fx() -> i64 {
    NEXT_FX.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

fn next_tex() -> TexId {
    NEXT_TEX.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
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

/// Types qu'OBS inscrit lui-même (sources, filtres, transitions, scènes).
fn builtin_type(id: &str) -> bool {
    const OTHERS: [&str; 39] = [
        "scene",
        "group",
        "cut_transition",
        "fade_transition",
        "swipe_transition",
        "slide_transition",
        "obs_stinger_transition",
        "fade_to_color_transition",
        "wipe_transition",
        crate::shader_filter::TRANSITION_ID,
        crate::move_transition::ID,
        crate::move_transition::OVERRIDE_FILTER_ID,
        crate::move_filter::SOURCE_ID,
        crate::move_filter::VALUE_ID,
        crate::move_filter::AUDIO_VALUE_ID,
        crate::move_filter::ACTION_ID,
        crate::move_filter::AUDIO_ACTION_ID,
        crate::move_filter::AUDIO_MOVE_ID,
        crate::move_filter::SWAP_ID,
        crate::move_filter::DIRECTSHOW_ID,
        crate::freeze_filter::ID,
        crate::composite_blur::ID,
        crate::effect_3d::ID,
        crate::scale_to_sound::ID,
        crate::time_warp_scan::ID,
        crate::recursion_effect::ID,
        crate::dir_watch_media::ID,
        crate::dynamic_delay::ID,
        crate::replay_source::ID,
        crate::replay_source::FILTER_ID,
        crate::replay_source::FILTER_ASYNC_ID,
        crate::replay_source::FILTER_AUDIO_ID,
        crate::gradient_source::ID,
        crate::stroke_glow::STROKE_FILTER,
        crate::stroke_glow::GLOW_FILTER,
        crate::stroke_glow::SHADOW_FILTER,
        crate::stroke_glow::STROKE_SOURCE,
        crate::stroke_glow::GLOW_SOURCE,
        crate::stroke_glow::SHADOW_SOURCE,
    ];
    crate::doc::ADDABLE.iter().any(|(i, v, _)| *i == id || *v == id)
        || crate::props_filters::builtin(id)
        || OTHERS.contains(&id)
}

/// `obs_register_source_s` : contrôles de libobs avant l'inscription. Une
/// source Lua a toujours `get_width` et `get_height` et jamais
/// `audio_render`, obligatoire pour une source composite : une transition
/// écrite en Lua est refusée, comme dans OBS.
fn libobs_accepts(id: &str, kind: i64, flags: u32) -> bool {
    const AUDIO: u32 = 1 << 1;
    const ASYNC: u32 = 1 << 2;
    const COMPOSITE: u32 = 1 << 6;
    if !(0..=3).contains(&kind) {
        log::warn!("obs_register_source: Tried to register unknown source type: {kind}");
        return false;
    }
    if builtin_type(id) {
        log::warn!("obs_register_source: Source '{id}' already exists!  Duplicate library?");
        return false;
    }
    let mut flags = flags;
    if kind == 2 {
        log::warn!("obs_register_source: get_width ignored registering transition '{id}'");
        log::warn!("obs_register_source: get_height ignored registering transition '{id}'");
        flags |= COMPOSITE;
    }
    if flags & COMPOSITE != 0 {
        if flags & AUDIO != 0 {
            log::warn!("obs_register_source: Source '{id}': Composite sources cannot be audio sources");
            return false;
        }
        if flags & ASYNC != 0 {
            log::warn!("obs_register_source: Source '{id}': Composite sources cannot be async sources");
            return false;
        }
        log::error!("Required value 'audio_render' for '{id}' not found.  obs_register_source failed.");
        return false;
    }
    true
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
    if existing.is_none() && !libobs_accepts(id, kind, flags) {
        return none();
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

/// `gs_effect_t *` : un effet de base (`enum obs_base_effect`, 0 à 9) ou
/// un effet du script (`gs_effect_create`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LEffect(pub i64);

/// `gs_eparam_t *` : effet et nom du paramètre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LParam(pub i64, pub &'static str);

/// `gs_technique_t *` : effet et rang de la technique.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LTech(pub i64, pub usize);

/// `gs_texrender_t *`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LTexRender(pub i64);

handle!(LTex, LEffect, LParam, LTech, LTexRender);

pub const EFFECT_DEFAULT: i64 = 0;
const EFFECT_OPAQUE: i64 = 2;
const EFFECT_SOLID: i64 = 3;
const EFFECT_PREMULTIPLIED: i64 = 7;

/// Texture de la cible d'un filtre de script
/// (`obs_source_process_filter_begin`) : remplacée par le rendu de la
/// cible quand la chaîne de filtres est dessinée.
pub const FILTER_INPUT: TexId = (1 << 48) - 1;

/// Rendu d'une autre source (`obs_source_video_render`) : `SOURCE_REF`
/// plus son rang dans [`Gfx::refs`], remplacé par le rendu de la source.
pub const SOURCE_REF: TexId = 1 << 47;

/// Fichiers des effets de base (`obs_init_graphics`), dans l'ordre de
/// `enum obs_base_effect`.
const BASE_FILES: [&str; 10] = [
    "default.effect",
    "default_rect.effect",
    "opaque.effect",
    "solid.effect",
    "bicubic_scale.effect",
    "lanczos_scale.effect",
    "bilinear_lowres_scale.effect",
    "premultiplied_alpha.effect",
    "repeat.effect",
    "area.effect",
];

/// Texte d'un fichier de `libobs/data` (effets de base et leur
/// `color.effect`).
fn base_text(name: &str) -> Option<&'static str> {
    macro_rules! files {
        ($($f:literal),*) => {
            match name {
                $($f => Some(include_str!(concat!("../../../../libobs/data/", $f))),)*
                _ => None,
            }
        };
    }
    files!(
        "default.effect",
        "default_rect.effect",
        "opaque.effect",
        "solid.effect",
        "bicubic_scale.effect",
        "lanczos_scale.effect",
        "bilinear_lowres_scale.effect",
        "premultiplied_alpha.effect",
        "repeat.effect",
        "area.effect",
        "color.effect"
    )
    .map(|t| t.trim_start_matches('\u{feff}'))
}

fn compile_base(id: i64) -> Option<Arc<Effect>> {
    let file = *BASE_FILES.get(usize::try_from(id).ok()?)?;
    let read = |p: &str| base_text(p).map(str::to_owned);
    match fxc::create(base_text(file)?, file, &read) {
        Ok(e) => Some(Arc::new(e)),
        Err(e) => {
            log::error!("{file} : {e}");
            None
        }
    }
}

/// Effet de base compilé (`obs_get_base_effect`).
pub fn base_effect(id: i64) -> Option<Arc<Effect>> {
    if !(0..=9).contains(&id) {
        return None;
    }
    BASE.with(|b| b.borrow_mut().entry(id).or_insert_with(|| compile_base(id)).clone())
}

/// Clé des pipelines d'un effet dans le moteur.
pub(crate) fn fx_key(id: i64) -> u64 {
    (1 << 56) | id as u64
}

/// Octets d'un paramètre lus en flottants.
fn floats<const N: usize>(v: &[u8]) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = f32::from_le_bytes(v.get(i * 4..i * 4 + 4)?.try_into().ok()?);
    }
    Some(out)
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

/// `struct matrix4` : ses lignes `x`, `y`, `z`, `t` sont des `vec4` du
/// script ; `m.x` rend la ligne elle-même (le pointeur de SWIG), qu'un
/// `vec4_set(m.x, …)` change donc dans la matrice.
#[derive(Clone, Debug)]
pub struct LMat4 {
    rows: [AnyUserData; 4],
}

impl LMat4 {
    /// `new_matrix4` de SWIG : tout à zéro.
    pub(crate) fn new(l: &Lua) -> Result<Self> {
        let r = || l.create_userdata(LVec4::default());
        Ok(Self { rows: [r()?, r()?, r()?, r()?] })
    }

    pub(crate) fn get(&self) -> M4 {
        self.rows.each_ref().map(|r| r.borrow::<LVec4>().map(|v| [v.x, v.y, v.z, v.w]).unwrap_or_default())
    }

    pub(crate) fn set(&self, m: &M4) {
        for (r, row) in self.rows.iter().zip(m) {
            if let Ok(mut v) = r.borrow_mut::<LVec4>() {
                (v.x, v.y, v.z, v.w) = (row[0], row[1], row[2], row[3]);
            }
        }
    }
}

impl UserData for LMat4 {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        for (i, name) in ["x", "y", "z", "t"].into_iter().enumerate() {
            f.add_field_method_get(name, move |_, m| Ok(m.rows[i].clone()));
            f.add_field_method_set(name, move |_, m, v: AnyUserData| {
                let src = *v.borrow::<LVec4>()?;
                *m.rows[i].borrow_mut::<LVec4>()? = src;
                Ok(())
            });
        }
    }
}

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

pub(crate) type M4 = [[f32; 4]; 4];
const IDENT: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn row_mul(r: [f32; 4], m: &M4) -> [f32; 4] {
    let c = |j: usize| r[0] * m[0][j] + r[1] * m[1][j] + r[2] * m[2][j] + r[3] * m[3][j];
    [c(0), c(1), c(2), c(3)]
}

/// `matrix4_mul`
fn mul_4x4(m1: &M4, m2: &M4) -> M4 {
    [row_mul(m1[0], m2), row_mul(m1[1], m2), row_mul(m1[2], m2), row_mul(m1[3], m2)]
}

fn transpose(m: &M4) -> M4 {
    std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]))
}

/// `get_3x3_submatrix` : sans la ligne `i` ni la colonne `j`.
fn submatrix(m: &M4, i: usize, j: usize) -> [f32; 9] {
    let mut d = [0.0; 9];
    let mut k = 0;
    for (ti, row) in m.iter().enumerate() {
        for (tj, v) in row.iter().enumerate() {
            if ti != i && tj != j {
                d[k] = *v;
                k += 1;
            }
        }
    }
    d
}

/// `get_3x3_determinant`
fn det3(m: &[f32; 9]) -> f32 {
    (m[0] * ((m[4] * m[8]) - (m[7] * m[5]))) - (m[1] * ((m[3] * m[8]) - (m[6] * m[5])))
        + (m[2] * ((m[3] * m[7]) - (m[6] * m[4])))
}

/// `matrix4_determinant`
fn determinant(m: &M4) -> f32 {
    let mut result = 0.0f32;
    let mut sign = 1.0f32;
    for n in 0..4 {
        result += m[0][n] * det3(&submatrix(m, 0, n)) * sign;
        sign = -sign;
    }
    result
}

/// `matrix4_inv` : `None` si le déterminant est presque nul.
fn inverse(m: &M4) -> Option<M4> {
    let det = determinant(m);
    if det.abs() < 0.0005 {
        return None;
    }
    // `dstv[j].ptr[i]` : cofacteur (i, j) divisé par le déterminant.
    Some(std::array::from_fn(|j| {
        std::array::from_fn(|i| {
            let sign = 1 - ((i + j) % 2) as i32 * 2;
            det3(&submatrix(m, i, j)) * sign as f32 / det
        })
    }))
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
    mul_4x3(&axisang_matrix(x, y, z, angle), m)
}

/// `matrix4_from_axisang` : `quat_from_axisang` puis `matrix4_from_quat`.
fn axisang_matrix(x: f32, y: f32, z: f32, angle: f32) -> M4 {
    let half = angle * 0.5;
    let s = half.sin();
    let q = [x * s, y * s, z * s, half.cos()];
    let norm = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    let k = if norm > 0.0 { 2.0 / norm } else { 0.0 };
    let (xx, yy, zz) = (q[0] * q[0] * k, q[1] * q[1] * k, q[2] * q[2] * k);
    let (xy, xz, yz) = (q[0] * q[1] * k, q[0] * q[2] * k, q[1] * q[2] * k);
    let (wx, wy, wz) = (q[3] * q[0] * k, q[3] * q[1] * k, q[3] * q[2] * k);
    [
        [1.0 - (yy + zz), xy + wz, xz - wy, 0.0],
        [xy - wz, 1.0 - (xx + zz), yz + wx, 0.0],
        [xz + wy, yz - wx, 1.0 - (xx + yy), 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// Matrice d'un argument (`struct matrix4 *`).
fn mat_arg(a: &A, i: usize) -> Result<Option<M4>> {
    Ok(a.ud::<LMat4>(i, "struct matrix4 *")?.map(|m| m.get()))
}

/// Écrit `m` dans la matrice de l'argument `i` (rien pour `nil`).
fn mat_out(a: &A, i: usize, m: &M4) -> Result<()> {
    if let Some(d) = a.ud::<LMat4>(i, "struct matrix4 *")? {
        d.set(m);
    }
    Ok(())
}

fn vec3_arg(a: &A, i: usize) -> Result<Option<[f32; 3]>> {
    Ok(a.ud::<LVec3>(i, "struct vec3 *")?.map(|v| [v.x, v.y, v.z]))
}

/// Matrice de translation de `matrix4_translate3v` / `4v`.
fn translation(t: [f32; 4]) -> M4 {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], t]
}

fn scaling(v: [f32; 3]) -> M4 {
    [[v[0], 0.0, 0.0, 0.0], [0.0, v[1], 0.0, 0.0], [0.0, 0.0, v[2], 0.0], [0.0, 0.0, 0.0, 1.0]]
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
    /// `enum gs_blend_op_type`
    op: i64,
}

/// `gs_reset_blend_state`
const BLEND_RESET: BlendState = BlendState {
    enabled: true,
    src_c: BLEND_SRCALPHA,
    dst_c: BLEND_INVSRCALPHA,
    src_a: BLEND_ONE,
    dst_a: BLEND_INVSRCALPHA,
    op: 0,
};

/// `struct gs_effect` : valeurs posées (`cur_val`), technique en cours,
/// passe de `gs_effect_loop`.
struct FxState {
    effect: Arc<Effect>,
    key: u64,
    values: HashMap<String, Vec<u8>>,
    /// Textures posées, lues en sRGB ou brutes.
    textures: HashMap<String, (LTex, bool)>,
    /// `cur_technique`
    technique: Option<usize>,
    looping: bool,
    loop_pass: usize,
    /// Valeurs déjà envoyées aux shaders : un paramètre sans valeur ni
    /// défaut garde celle du dessin précédent (`upload_shader_params`).
    last: HashMap<String, Vec<u8>>,
    /// Créé avec un nom de fichier : gardé jusqu'à la fin (`cached`).
    cached: bool,
}

impl FxState {
    fn new(effect: Arc<Effect>, id: i64) -> Self {
        FxState {
            effect,
            key: fx_key(id),
            values: HashMap::new(),
            textures: HashMap::new(),
            technique: None,
            looping: false,
            loop_pass: 0,
            last: HashMap::new(),
            cached: false,
        }
    }
}

/// `gs_texrender_t` : sa texture et ce qui y est dessiné.
struct TexRender {
    tex: TexId,
    size: (u32, u32),
    nodes: Vec<VNode>,
    rendered: bool,
}

/// Cible quittée par `gs_texrender_begin`.
struct Saved {
    nodes: Vec<VNode>,
    target: (u32, u32),
    render: i64,
    drawing: bool,
}

/// Dessins d'un `video_render` et objets graphiques du script.
#[derive(Default)]
pub struct Gfx {
    drawing: bool,
    /// `gs_get_linear_srgb` pendant le rendu (`OBS_SOURCE_SRGB`).
    srgb: bool,
    /// `gs_framebuffer_srgb_enabled`
    fb_srgb: bool,
    nodes: Vec<VNode>,
    mat: Option<M4>,
    stack: Vec<M4>,
    blend: Option<BlendState>,
    blends: Vec<BlendState>,
    /// `gs_get_effect`
    effect: Option<i64>,
    /// Shaders chargés par `gs_technique_begin_pass` : effet, technique,
    /// passe.
    shaders: Option<(i64, usize, usize)>,
    /// Effet ouvert par l'appelant, fermé à la fin du rendu.
    pre_opened: Option<i64>,
    fx: HashMap<i64, FxState>,
    /// Effets créés avec un nom de fichier, du plus récent au plus ancien.
    fx_files: Vec<(String, i64)>,
    renders: HashMap<i64, TexRender>,
    /// Texture de chaque `gs_texrender`.
    render_tex: HashMap<TexId, i64>,
    saved: Vec<Saved>,
    /// `gs_ortho` : gauche, droite, haut, bas.
    proj: [f32; 4],
    projs: Vec<[f32; 4]>,
    /// `gs_set_viewport` : x, y, largeur, hauteur.
    viewport: [f32; 4],
    viewports: Vec<[f32; 4]>,
    /// Taille de la cible de rendu.
    target: (u32, u32),
    /// Filtre en cours de rendu : taille de sa cible.
    filter_input: Option<(u32, u32)>,
    /// Cible du filtre (`obs_filter_get_target`).
    filter_target: Option<String>,
    /// Sources rendues par `obs_source_video_render` pendant ce rendu.
    pub refs: Vec<String>,
    /// Textures à envoyer au moteur et à détruire.
    pub uploads: Vec<(TexId, u32, u32, Vec<u8>)>,
    pub frees: Vec<TexId>,
    /// Textures vivantes du script.
    pub textures: HashSet<TexId>,
}

impl Gfx {
    /// Début d'un `video_render` dans une cible de `size` : matrice,
    /// projection et mélange de départ ; `effect` : effet déjà ouvert par
    /// l'appelant (`obs_source_default_render`) ; `filter` : taille de la
    /// cible du filtre rendu.
    pub fn begin(&mut self, srgb: bool, effect: Option<i64>, size: (u32, u32), filter: Option<(u32, u32)>) {
        self.drawing = true;
        self.srgb = srgb;
        self.fb_srgb = srgb;
        self.nodes.clear();
        self.mat = Some(IDENT);
        self.stack.clear();
        self.blend = Some(BLEND_RESET);
        self.blends.clear();
        self.effect = None;
        self.shaders = None;
        self.saved.clear();
        let (w, h) = (size.0 as f32, size.1 as f32);
        self.proj = [0.0, w, 0.0, h];
        self.projs.clear();
        self.viewport = [0.0, 0.0, w, h];
        self.viewports.clear();
        self.target = size;
        self.filter_input = filter;
        self.filter_target = None;
        self.refs.clear();
        self.pre_opened = None;
        if let Some(e) = effect
            && let Some(t) = self.technique(e, "Draw")
        {
            self.technique_begin(e, t);
            self.begin_pass(e, t, 0);
            self.pre_opened = Some(e);
        }
    }

    pub fn end(&mut self) -> Vec<VNode> {
        if let Some(e) = self.pre_opened.take() {
            self.technique_end(e);
        }
        // `gs_texrender_begin` sans `end` : retour à la cible du rendu.
        if !self.saved.is_empty() {
            self.nodes = self.saved.swap_remove(0).nodes;
            self.saved.clear();
        }
        self.drawing = false;
        self.effect = None;
        self.shaders = None;
        self.filter_input = None;
        std::mem::take(&mut self.nodes)
    }

    fn top(&mut self) -> &mut M4 {
        self.mat.get_or_insert(IDENT)
    }

    /// Projection et fenêtre en cours : unités → pixels de la cible.
    fn to_pixels(&self) -> Affine2 {
        let [l, r, t, b] = self.proj;
        let [vx, vy, vw, vh] = self.viewport;
        let sx = if r != l { vw / (r - l) } else { 1.0 };
        let sy = if b != t { vh / (b - t) } else { 1.0 };
        Affine2 { a: sx, d: sy, tx: vx - l * sx, ty: vy - t * sy, ..Affine2::IDENTITY }
    }

    fn new_texture(&mut self, w: u32, h: u32, rgba: Vec<u8>) -> LTex {
        let id = next_tex();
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

    /// État d'un effet ; ceux de base sont compilés au premier usage.
    fn state(&mut self, e: i64) -> Option<&mut FxState> {
        match self.fx.entry(e) {
            std::collections::hash_map::Entry::Occupied(o) => Some(o.into_mut()),
            std::collections::hash_map::Entry::Vacant(v) => Some(v.insert(FxState::new(base_effect(e)?, e))),
        }
    }

    fn add_effect(&mut self, effect: Effect, file: Option<&str>) -> LEffect {
        let id = next_fx();
        let mut st = FxState::new(Arc::new(effect), id);
        if let Some(f) = file {
            st.cached = true;
            self.fx_files.insert(0, (f.to_owned(), id));
        }
        self.fx.insert(id, st);
        LEffect(id)
    }

    /// `gs_effect_get_technique`
    fn technique(&mut self, e: i64, name: &str) -> Option<usize> {
        self.state(e)?.effect.techniques.iter().position(|t| t.name == name)
    }

    /// `gs_technique_begin` : nombre de passes.
    fn technique_begin(&mut self, e: i64, t: usize) -> usize {
        let Some(st) = self.state(e) else { return 0 };
        let Some(n) = st.effect.techniques.get(t).map(|t| t.passes.len()) else { return 0 };
        st.technique = Some(t);
        self.effect = Some(e);
        n
    }

    /// `gs_technique_end` : shaders retirés, valeurs posées oubliées.
    fn technique_end(&mut self, e: i64) {
        self.shaders = None;
        self.effect = None;
        if let Some(st) = self.fx.get_mut(&e) {
            st.technique = None;
            st.values.clear();
            st.textures.clear();
        }
    }

    /// `gs_technique_begin_pass`
    fn begin_pass(&mut self, e: i64, t: usize, pass: usize) -> bool {
        let Some(st) = self.state(e) else { return false };
        if st.effect.techniques.get(t).is_none_or(|x| pass >= x.passes.len()) {
            return false;
        }
        self.shaders = Some((e, t, pass));
        true
    }

    /// `gs_effect_loop`
    fn effect_loop(&mut self, e: i64, name: &str) -> bool {
        let Some(looping) = self.state(e).map(|s| s.looping) else { return false };
        if !looping {
            if self.effect.is_some() {
                log::warn!("gs_effect_loop: An effect is already active");
                return false;
            }
            let Some(t) = self.technique(e, name) else {
                log::warn!("gs_effect_loop: Technique '{name}' not found.");
                return false;
            };
            self.technique_begin(e, t);
            if let Some(st) = self.fx.get_mut(&e) {
                st.looping = true;
            }
        }
        // `gs_technique_end_pass` : les shaders restent chargés.
        let Some(st) = self.fx.get_mut(&e) else { return false };
        let (tech, pass) = (st.technique, st.loop_pass);
        st.loop_pass += 1;
        if !tech.is_some_and(|t| self.begin_pass(e, t, pass)) {
            if tech.is_some() {
                self.technique_end(e);
            }
            if let Some(st) = self.fx.get_mut(&e) {
                st.looping = false;
                st.loop_pass = 0;
            }
            return false;
        }
        true
    }

    /// `effect_setval_inline`
    fn set_val(&mut self, p: Option<LParam>, v: Option<Vec<u8>>) {
        let Some(p) = p else {
            log::error!("effect_setval_inline: invalid param");
            return;
        };
        let Some(v) = v else {
            log::error!("effect_setval_inline: invalid data");
            return;
        };
        if let Some(st) = self.state(p.0) {
            st.values.insert(p.1.to_owned(), v);
        }
    }

    /// `effect_settexture_internal`
    fn set_tex(&mut self, p: Option<LParam>, t: Option<LTex>, srgb: bool) {
        let Some(p) = p else {
            log::error!("effect_settexture_internal: invalid param");
            return;
        };
        if let Some(st) = self.state(p.0) {
            match t {
                Some(t) => st.textures.insert(p.1.to_owned(), (t, srgb)),
                None => st.textures.remove(p.1),
            };
        }
    }

    fn blend_state(&self) -> BlendState {
        self.blend.unwrap_or(BLEND_RESET)
    }

    /// Mélange d'un nœud natif : celui de `gs_reset_blend_state`, ou ONE /
    /// INVSRCALPHA ; un autre passe par l'effet compilé.
    fn node_blend(&self) -> Option<Blend> {
        let b = self.blend_state();
        if !b.enabled
            || b.op != 0
            || b.dst_c != BLEND_INVSRCALPHA
            || b.src_a != BLEND_ONE
            || b.dst_a != BLEND_INVSRCALPHA
        {
            return None;
        }
        match b.src_c {
            BLEND_SRCALPHA => Some(Blend::Straight),
            BLEND_ONE => Some(Blend::Premultiplied),
            _ => None,
        }
    }

    fn effect_blend(&self) -> Blend {
        let b = self.blend_state();
        Blend::Funcs {
            enabled: b.enabled,
            src_c: b.src_c as u8,
            dst_c: b.dst_c as u8,
            src_a: b.src_a as u8,
            dst_a: b.dst_a as u8,
            op: b.op as u8,
        }
    }

    /// Texture du moteur, ou rendu d'un `gs_texrender`.
    fn fx_tex(&self, t: LTex) -> FxTex {
        match self.render_tex.get(&t.id).and_then(|r| self.renders.get(r)) {
            Some(r) => FxTex::Nodes { width: r.size.0, height: r.size.1, nodes: r.nodes.clone() },
            None => FxTex::Tex(t.id),
        }
    }

    /// Texture que le moteur a telle quelle.
    fn plain(&self, t: &LTex) -> bool {
        t.id != FILTER_INPUT && !self.render_tex.contains_key(&t.id)
    }

    /// `gs_draw_sprite` avec les shaders chargés.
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
        let Some((e, ti, pi)) = self.shaders else { return };
        let view = affine(self.top()).then(&self.to_pixels());
        let node_blend = self.node_blend();
        let Some(st) = self.fx.get(&e) else { return };
        let tech = st.effect.techniques.get(ti).map_or("", |t| t.name.as_str());
        let img = st.textures.get("image").copied();
        let same_srgb = self.fb_srgb == self.srgb && pi == 0;
        let native = match (node_blend, e, tech) {
            (Some(_), EFFECT_SOLID, "Solid") => same_srgb,
            (Some(_), EFFECT_DEFAULT | EFFECT_OPAQUE | EFFECT_PREMULTIPLIED, "Draw") => {
                same_srgb && img.is_some_and(|(t, s)| self.plain(&t) && s == self.srgb)
            }
            _ => false,
        };
        if let (true, Some(blend)) = (native, node_blend) {
            let mut local = Affine2::IDENTITY;
            if flip & 1 != 0 {
                local = Affine2 { a: -1.0, tx: w, ..Affine2::IDENTITY };
            }
            if flip & 2 != 0 {
                local = local.then(&Affine2 { d: -1.0, ty: h, ..Affine2::IDENTITY });
            }
            let xf = local.then(&view);
            let srgb = self.srgb;
            let node = match (e, img) {
                (EFFECT_SOLID, _) => {
                    let color = st
                        .values
                        .get("color")
                        .or_else(|| st.effect.param("color").map(|i| &st.effect.params[i].default))
                        .and_then(|v| floats::<4>(v))
                        .unwrap_or([1.0; 4]);
                    VNode::Solid { xf, width: w, height: h, color, blend, srgb }
                }
                (EFFECT_OPAQUE, Some((img, _))) => VNode::Opaque {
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
                (EFFECT_PREMULTIPLIED, Some((img, _))) if blend == Blend::Premultiplied => {
                    VNode::Texture { xf, width: w, height: h, tex: img.id, blend: Blend::Straight, srgb, point: false }
                }
                (_, Some((img, _))) => {
                    VNode::Texture { xf, width: w, height: h, tex: img.id, blend, srgb, point: false }
                }
                _ => return,
            };
            self.nodes.push(node);
            return;
        }
        let textures: Vec<(String, FxTex, bool)> =
            st.textures.iter().map(|(k, (t, s))| (k.clone(), self.fx_tex(*t), *s)).collect();
        let (blend, srgb) = (self.effect_blend(), self.fb_srgb);
        let Some(st) = self.fx.get_mut(&e) else { return };
        let mut values = Vec::new();
        for p in st.effect.params.iter().filter(|p| p.ty != ParamType::Texture) {
            let v = st
                .values
                .get(&p.name)
                .cloned()
                .or_else(|| (!p.default.is_empty()).then(|| p.default.clone()))
                .or_else(|| st.last.get(&p.name).cloned());
            if let Some(v) = v {
                st.last.insert(p.name.clone(), v.clone());
                values.push((p.name.clone(), v));
            }
        }
        let node = EffectNode {
            effect: st.effect.clone(),
            key: st.key,
            technique: ti,
            pass: pi,
            values,
            textures,
            xf: view,
            width: w,
            height: h,
            flip,
            blend,
            srgb,
            view_proj: None,
        };
        self.nodes.push(VNode::Effect(Box::new(node)));
    }

    /// `gs_texrender_begin` : les dessins suivants vont dans sa texture.
    fn texrender_begin(&mut self, tr: i64, cx: u32, cy: u32) -> bool {
        let Some(r) = self.renders.get_mut(&tr) else { return false };
        if r.rendered || cx == 0 || cy == 0 {
            return false;
        }
        // Nouvelle taille : nouvelle texture, vide ; sinon la cible garde
        // ce qui y était jusqu'à `gs_clear`.
        if r.size != (cx, cy) {
            r.size = (cx, cy);
            r.nodes.clear();
        }
        let mut prev = std::mem::take(&mut r.nodes);
        if prev.len() > 1024 {
            prev.drain(..prev.len() - 1024);
        }
        let outer = std::mem::replace(&mut self.nodes, prev);
        self.saved.push(Saved { nodes: outer, target: self.target, render: tr, drawing: self.drawing });
        self.drawing = true;
        self.viewports.push(self.viewport);
        self.projs.push(self.proj);
        let m = *self.top();
        self.stack.push(m);
        *self.top() = IDENT;
        self.target = (cx, cy);
        self.viewport = [0.0, 0.0, cx as f32, cy as f32];
        true
    }

    /// `gs_texrender_end`
    fn texrender_end(&mut self, tr: i64) {
        let Some(r) = self.renders.get_mut(&tr) else { return };
        r.rendered = true;
        match self.stack.pop() {
            Some(m) => self.mat = Some(m),
            None => log::error!("Tried to pop last matrix on stack"),
        }
        if let Some(p) = self.projs.pop() {
            self.proj = p;
        }
        if let Some(v) = self.viewports.pop() {
            self.viewport = v;
        }
        if let Some(s) = self.saved.pop() {
            let inner = std::mem::replace(&mut self.nodes, s.nodes);
            self.target = s.target;
            self.drawing = s.drawing;
            if let Some(r) = self.renders.get_mut(&s.render) {
                r.nodes = inner;
            }
        }
    }

    /// `gs_clear` de la couleur : la cible est remplie (ou vidée).
    fn clear(&mut self, color: [f32; 4]) {
        self.nodes.clear();
        if color != [0.0; 4] {
            self.nodes.push(VNode::Solid {
                xf: Affine2::IDENTITY,
                width: self.target.0 as f32,
                height: self.target.1 as f32,
                color,
                blend: Blend::Funcs { enabled: false, src_c: 1, dst_c: 0, src_a: 1, dst_a: 0, op: 0 },
                srgb: false,
            });
        }
    }

    /// `obs_source_process_filter_begin` : la cible du filtre est rendue à
    /// part ; une cible vide fait passer le filtre.
    fn filter_begin(&mut self) -> bool {
        let Some((w, h)) = self.filter_input else { return false };
        if w == 0 || h == 0 {
            self.skip_filter();
            return false;
        }
        true
    }

    /// `obs_source_process_filter_tech_end` (`render_filter_tex`).
    fn filter_end(&mut self, e: Option<i64>, width: u32, height: u32, tech: &str) {
        let Some((w, h)) = self.filter_input.filter(|s| s.0 != 0 && s.1 != 0) else { return };
        let Some(e) = e else { return };
        let tex = LTex { id: FILTER_INPUT, w, h };
        let t = self.technique(e, tech);
        let prev = self.fb_srgb;
        self.fb_srgb = self.srgb;
        let srgb = self.srgb;
        let has_image = self.state(e).is_some_and(|st| st.effect.param("image").is_some());
        if has_image {
            self.set_tex(Some(LParam(e, "image")), Some(tex), srgb);
        } else {
            log::error!("effect_settexture_internal: invalid param");
        }
        if let Some(t) = t {
            let passes = self.technique_begin(e, t);
            for i in 0..passes {
                if self.begin_pass(e, t, i) {
                    self.sprite(Some(tex), 0, width, height);
                }
            }
            self.technique_end(e);
        }
        self.fb_srgb = prev;
    }

    /// Cible du filtre rendu (`obs_filter_get_target`).
    pub fn set_filter_target(&mut self, target: Option<String>) {
        self.filter_target = target;
    }

    /// `obs_source_video_render` : la source dessinée avec la matrice en
    /// cours ; la cible du filtre rendu est sa texture d'entrée.
    fn source_render(&mut self, uuid: &str) {
        if !self.drawing {
            return;
        }
        if self.filter_input.is_some() && self.filter_target.as_deref() == Some(uuid) {
            self.skip_filter();
            return;
        }
        let k = match self.refs.iter().position(|r| r == uuid) {
            Some(k) => k,
            None => {
                self.refs.push(uuid.to_owned());
                self.refs.len() - 1
            }
        };
        let xf = affine(self.top()).then(&self.to_pixels());
        self.nodes.push(VNode::Texture {
            xf,
            width: 0.0,
            height: 0.0,
            tex: SOURCE_REF + k as TexId,
            blend: Blend::Straight,
            srgb: self.srgb,
            point: false,
        });
    }

    /// `obs_source_skip_video_filter` : la cible dessinée telle quelle.
    fn skip_filter(&mut self) {
        let Some((w, h)) = self.filter_input else { return };
        if !self.drawing || w == 0 || h == 0 {
            return;
        }
        let xf = affine(self.top()).then(&self.to_pixels());
        self.nodes.push(VNode::Texture {
            xf,
            width: w as f32,
            height: h as f32,
            tex: FILTER_INPUT,
            blend: Blend::Straight,
            srgb: self.srgb,
            point: false,
        });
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
const TQ: &str = "gs_technique_t *";
const RT: &str = "gs_texrender_t *";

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
        ("GS_BLEND_OP_ADD", 0.0),
        ("GS_BLEND_OP_SUBTRACT", 1.0),
        ("GS_BLEND_OP_REVERSE_SUBTRACT", 2.0),
        ("GS_BLEND_OP_MIN", 3.0),
        ("GS_BLEND_OP_MAX", 4.0),
        ("GS_UNKNOWN", 0.0),
        ("GS_A8", 1.0),
        ("GS_R8", 2.0),
        ("GS_RGBA", 3.0),
        ("GS_BGRX", 4.0),
        ("GS_BGRA", 5.0),
        ("GS_R10G10B10A2", 6.0),
        ("GS_RGBA16", 7.0),
        ("GS_R16", 8.0),
        ("GS_RGBA16F", 9.0),
        ("GS_RGBA32F", 10.0),
        ("GS_RG16F", 11.0),
        ("GS_RG32F", 12.0),
        ("GS_R16F", 13.0),
        ("GS_R32F", 14.0),
        ("GS_ZS_NONE", 0.0),
        ("GS_Z16", 1.0),
        ("GS_Z24_S8", 2.0),
        ("GS_Z32F", 3.0),
        ("GS_Z32F_S8X24", 4.0),
        ("GS_CLEAR_COLOR", 1.0),
        ("GS_CLEAR_DEPTH", 2.0),
        ("GS_CLEAR_STENCIL", 4.0),
        ("GS_CS_SRGB", 0.0),
        ("GS_CS_SRGB_16F", 1.0),
        ("GS_CS_709_EXTENDED", 2.0),
        ("GS_CS_709_SCRGB", 3.0),
        ("OBS_SOURCE_TYPE_INPUT", 0.0),
        ("OBS_SOURCE_TYPE_FILTER", 1.0),
        ("OBS_SOURCE_TYPE_TRANSITION", 2.0),
        ("OBS_SOURCE_TYPE_SCENE", 3.0),
        ("OBS_NO_DIRECT_RENDERING", 0.0),
        ("OBS_ALLOW_DIRECT_RENDERING", 1.0),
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
    def!(lua, t, "gs_effect_create", 3, |l, a| {
        let (text, file) = (a.s(0)?, a.s(1)?);
        let Some(text) = text else {
            log::debug!("gs_effect_create: Null 'effect_string' parameter");
            return nil();
        };
        let read = |p: &str| {
            std::fs::read(p)
                .ok()
                .map(|b| String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).into_owned())
        };
        let name = file.as_deref().unwrap_or("").replace(char::from(92), "/");
        match fxc::create(&text, &name, &read) {
            Ok(e) => ok(Some(gfx(l).gfx.add_effect(e, file.as_deref()))),
            Err(e) => {
                if !e.is_empty() {
                    log::warn!("gs_effect_create : {e}");
                }
                ok(None)
            }
        }
    });
    def!(lua, t, "gs_effect_create_from_file", 2, |l, a| {
        let Some(file) = a.s(0)? else {
            log::debug!("gs_effect_create_from_file: Null 'file' parameter");
            return nil();
        };
        let cached = gfx(l).gfx.fx_files.iter().find(|(f, _)| *f == file).map(|x| x.1);
        if let Some(id) = cached {
            return Some(LEffect(id)).into_lua_multi(l);
        }
        match fxc::create_from_file(&file) {
            Ok(e) => ok(Some(gfx(l).gfx.add_effect(e, Some(&file)))),
            Err(e) if e.starts_with("Could not open") => {
                log::error!("Could not load effect file '{file}'");
                ok(None)
            }
            Err(e) => {
                if !e.is_empty() {
                    log::warn!("gs_effect_create : {e}");
                }
                ok(None)
            }
        }
    });
    def!(lua, t, "gs_effect_destroy", 1, |l, a| {
        if let Some(LEffect(e)) = a.ud::<LEffect>(0, ET)? {
            let g = &mut gfx(l).gfx;
            if e >= 100 && g.fx.get(&e).is_some_and(|s| !s.cached) {
                g.fx.remove(&e);
            }
        }
        none()
    });
    def!(lua, t, "gs_effect_get_num_params", 1, |l, a| {
        let e = a.ud::<LEffect>(0, ET)?;
        ok(e.and_then(|e| gfx(l).gfx.state(e.0).map(|s| s.effect.params.len())).unwrap_or(0))
    });
    def!(lua, t, "gs_effect_get_param_by_idx", 2, |l, a| {
        let (e, i) = (a.ud::<LEffect>(0, ET)?, a.i(1)?);
        let name = e.and_then(|e| {
            let mut s = gfx(l);
            let st = s.gfx.state(e.0)?;
            let p = st.effect.params.get(usize::try_from(i).ok()?)?;
            Some(LParam(e.0, intern(&p.name)))
        });
        ok(name)
    });
    for (name, fixed) in [
        ("gs_effect_get_param_by_name", None),
        ("gs_effect_get_viewproj_matrix", Some("ViewProj")),
        ("gs_effect_get_world_matrix", Some("World")),
    ] {
        reg(
            lua,
            t,
            name,
            Some(if fixed.is_some() { (1, 1) } else { (2, 2) }),
            Box::new(move |l, a| {
                let e = a.ud::<LEffect>(0, ET)?;
                let want = match fixed {
                    Some(f) => f.to_owned(),
                    None => a.str(1)?,
                };
                let p = e.and_then(|e| {
                    let mut s = gfx(l);
                    let st = s.gfx.state(e.0)?;
                    st.effect.param(&want).map(|i| LParam(e.0, intern(&st.effect.params[i].name)))
                });
                p.into_lua_multi(l)
            }),
        )?;
    }
    def!(lua, t, "gs_effect_get_technique", 2, |l, a| {
        let (e, name) = (a.ud::<LEffect>(0, ET)?, a.str(1)?);
        ok(e.and_then(|e| gfx(l).gfx.technique(e.0, &name).map(|t| LTech(e.0, t))))
    });
    def!(lua, t, "gs_effect_get_current_technique", 1, |l, a| {
        let e = a.ud::<LEffect>(0, ET)?;
        ok(e.and_then(|e| gfx(l).gfx.fx.get(&e.0).and_then(|s| s.technique).map(|t| LTech(e.0, t))))
    });
    def!(lua, t, "gs_technique_begin", 1, |l, a| {
        let t = a.ud::<LTech>(0, TQ)?;
        ok(t.map_or(0, |t| gfx(l).gfx.technique_begin(t.0, t.1)))
    });
    def!(lua, t, "gs_technique_end", 1, |l, a| {
        if let Some(t) = a.ud::<LTech>(0, TQ)? {
            gfx(l).gfx.technique_end(t.0);
        }
        none()
    });
    def!(lua, t, "gs_technique_begin_pass", 2, |l, a| {
        let (t, i) = (a.ud::<LTech>(0, TQ)?, a.i(1)?);
        let Some(t) = t else { return no() };
        ok(usize::try_from(i).is_ok_and(|i| gfx(l).gfx.begin_pass(t.0, t.1, i)))
    });
    def!(lua, t, "gs_technique_begin_pass_by_name", 2, |l, a| {
        let (t, name) = (a.ud::<LTech>(0, TQ)?, a.str(1)?);
        let Some(t) = t else { return no() };
        let mut s = gfx(l);
        let g = &mut s.gfx;
        let pass = g.state(t.0).and_then(|st| {
            st.effect.techniques.get(t.1)?.passes.iter().position(|p| p.name.as_deref() == Some(name.as_str()))
        });
        ok(pass.is_some_and(|p| g.begin_pass(t.0, t.1, p)))
    });
    // `gs_technique_end_pass` : les shaders restent chargés jusqu'à
    // `gs_technique_end`.
    def!(lua, t, "gs_technique_end_pass", 1, |l, a| {
        let _ = a.ud::<LTech>(0, TQ)?;
        none()
    });
    def!(lua, t, "gs_effect_loop", 2, |l, a| {
        let (e, name) = (a.ud::<LEffect>(0, ET)?, a.str(1)?);
        let Some(LEffect(e)) = e else { return no() };
        ok(gfx(l).gfx.effect_loop(e, &name))
    });
    def!(lua, t, "gs_effect_set_bool", 2, |l, a| {
        let (p, v) = (a.ud::<LParam>(0, PT_)?, a.b(1)?);
        gfx(l).gfx.set_val(p, Some(i32::from(v).to_le_bytes().to_vec()));
        none()
    });
    def!(lua, t, "gs_effect_set_float", 2, |l, a| {
        let (p, v) = (a.ud::<LParam>(0, PT_)?, a.n(1)? as f32);
        gfx(l).gfx.set_val(p, Some(v.to_le_bytes().to_vec()));
        none()
    });
    def!(lua, t, "gs_effect_set_int", 2, |l, a| {
        let (p, v) = (a.ud::<LParam>(0, PT_)?, a.i(1)? as i32);
        gfx(l).gfx.set_val(p, Some(v.to_le_bytes().to_vec()));
        none()
    });
    def!(lua, t, "gs_effect_set_vec2", 2, |l, a| {
        let (p, v) = (a.ud::<LParam>(0, PT_)?, a.ud::<LVec2>(1, "struct vec2 *")?);
        let bytes = v.map(|v| [v.x, v.y].iter().flat_map(|f| f.to_le_bytes()).collect());
        gfx(l).gfx.set_val(p, bytes);
        none()
    });
    def!(lua, t, "gs_effect_set_vec3", 2, |l, a| {
        let (p, v) = (a.ud::<LParam>(0, PT_)?, a.ud::<LVec3>(1, "struct vec3 *")?);
        let bytes = v.map(|v| [v.x, v.y, v.z].iter().flat_map(|f| f.to_le_bytes()).collect());
        gfx(l).gfx.set_val(p, bytes);
        none()
    });
    def!(lua, t, "gs_effect_set_vec4", 2, |l, a| {
        let (p, v) = (a.ud::<LParam>(0, PT_)?, a.ud::<LVec4>(1, "struct vec4 *")?);
        let bytes = v.map(|v| [v.x, v.y, v.z, v.w].iter().flat_map(|f| f.to_le_bytes()).collect());
        gfx(l).gfx.set_val(p, bytes);
        none()
    });
    def!(lua, t, "gs_effect_set_matrix4", 2, |l, a| {
        let (p, m) = (a.ud::<LParam>(0, PT_)?, mat_arg(a, 1)?);
        let bytes = m.map(|m| m.iter().flatten().flat_map(|f| f.to_le_bytes()).collect());
        gfx(l).gfx.set_val(p, bytes);
        none()
    });
    def!(lua, t, "gs_effect_set_color", 2, |l, a| {
        let (p, c) = (a.ud::<LParam>(0, PT_)?, a.n(1)? as u32);
        // `vec4_from_rgba` : octets R, V, B, A du plus faible au plus fort.
        let ch = |s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
        let bytes = [ch(0), ch(8), ch(16), ch(24)].iter().flat_map(|f| f.to_le_bytes()).collect();
        gfx(l).gfx.set_val(p, Some(bytes));
        none()
    });
    def!(lua, t, "gs_effect_set_default", 1, |l, a| {
        let p = a.ud::<LParam>(0, PT_)?;
        let mut s = gfx(l);
        let g = &mut s.gfx;
        let default = p.and_then(|p| {
            let st = g.state(p.0)?;
            let d = &st.effect.params[st.effect.param(p.1)?].default;
            (!d.is_empty()).then(|| d.clone())
        });
        g.set_val(p, default);
        none()
    });
    for (name, srgb) in [("gs_effect_set_texture", false), ("gs_effect_set_texture_srgb", true)] {
        reg(
            lua,
            t,
            name,
            Some((2, 2)),
            Box::new(move |l, a| {
                let (p, tex) = (a.ud::<LParam>(0, PT_)?, a.ud::<LTex>(1, TT)?);
                gfx(l).gfx.set_tex(p, tex, srgb);
                none()
            }),
        )?;
    }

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
        let srgb = g.srgb;
        let previous = g.fb_srgb;
        g.fb_srgb = srgb;
        let image = g.state(effect).and_then(|st| st.effect.param("image")).map(|_| LParam(effect, "image"));
        g.set_tex(image, Some(tex), srgb);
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
        g.fb_srgb = previous;
        none()
    });

    // Textures de rendu.
    def!(lua, t, "gs_texrender_create", 2, |l, a| {
        let _ = (a.i(0)?, a.i(1)?);
        let id = next_fx();
        let tex = next_tex();
        let g = &mut gfx(l).gfx;
        g.renders.insert(id, TexRender { tex, size: (0, 0), nodes: Vec::new(), rendered: false });
        g.render_tex.insert(tex, id);
        ok(LTexRender(id))
    });
    def!(lua, t, "gs_texrender_destroy", 1, |l, a| {
        if let Some(LTexRender(id)) = a.ud::<LTexRender>(0, RT)? {
            let g = &mut gfx(l).gfx;
            if let Some(r) = g.renders.remove(&id) {
                g.render_tex.remove(&r.tex);
            }
        }
        none()
    });
    def!(lua, t, "gs_texrender_reset", 1, |l, a| {
        if let Some(LTexRender(id)) = a.ud::<LTexRender>(0, RT)?
            && let Some(r) = gfx(l).gfx.renders.get_mut(&id)
        {
            r.rendered = false;
        }
        none()
    });
    def!(lua, t, "gs_texrender_begin", 3, |l, a| {
        let (r, cx, cy) = (a.ud::<LTexRender>(0, RT)?, a.n(1)? as u32, a.n(2)? as u32);
        ok(r.is_some_and(|r| gfx(l).gfx.texrender_begin(r.0, cx, cy)))
    });
    def!(lua, t, "gs_texrender_begin_with_color_space", 4, |l, a| {
        let (r, cx, cy) = (a.ud::<LTexRender>(0, RT)?, a.n(1)? as u32, a.n(2)? as u32);
        ok(r.is_some_and(|r| gfx(l).gfx.texrender_begin(r.0, cx, cy)))
    });
    def!(lua, t, "gs_texrender_end", 1, |l, a| {
        if let Some(r) = a.ud::<LTexRender>(0, RT)? {
            gfx(l).gfx.texrender_end(r.0);
        }
        none()
    });
    def!(lua, t, "gs_texrender_get_texture", 1, |l, a| {
        let r = a.ud::<LTexRender>(0, RT)?;
        let s = gfx(l);
        ok(r.and_then(|r| s.gfx.renders.get(&r.0)).filter(|r| r.size != (0, 0)).map(|r| LTex {
            id: r.tex,
            w: r.size.0,
            h: r.size.1,
        }))
    });
    def!(lua, t, "gs_clear", 4, |l, a| {
        let (flags, color) = (a.i(0)?, a.ud::<LVec4>(1, "struct vec4 *")?);
        if flags & 1 != 0 {
            let c = color.map_or([0.0; 4], |c| [c.x, c.y, c.z, c.w]);
            gfx(l).gfx.clear(c);
        }
        none()
    });
    def!(lua, t, "gs_ortho", 6, |l, a| {
        let v = [a.n(0)? as f32, a.n(1)? as f32, a.n(2)? as f32, a.n(3)? as f32];
        gfx(l).gfx.proj = v;
        none()
    });
    def!(lua, t, "gs_projection_push", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        g.projs.push(g.proj);
        none()
    });
    def!(lua, t, "gs_projection_pop", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        if let Some(p) = g.projs.pop() {
            g.proj = p;
        }
        none()
    });
    def!(lua, t, "gs_viewport_push", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        g.viewports.push(g.viewport);
        none()
    });
    def!(lua, t, "gs_viewport_pop", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        if let Some(v) = g.viewports.pop() {
            g.viewport = v;
        }
        none()
    });
    def!(lua, t, "gs_set_viewport", 4, |l, a| {
        let v = [a.n(0)? as f32, a.n(1)? as f32, a.n(2)? as f32, a.n(3)? as f32];
        gfx(l).gfx.viewport = v;
        none()
    });
    def!(lua, t, "gs_enable_framebuffer_srgb", 1, |l, a| {
        let on = a.b(0)?;
        gfx(l).gfx.fb_srgb = on;
        none()
    });
    def!(lua, t, "gs_framebuffer_srgb_enabled", 0, |l, a| ok(gfx(l).gfx.fb_srgb));
    def!(lua, t, "gs_get_linear_srgb", 0, |l, a| ok(gfx(l).gfx.srgb));
    def!(lua, t, "gs_set_linear_srgb", 1, |l, a| {
        let on = a.b(0)?;
        gfx(l).gfx.srgb = on;
        none()
    });

    // Filtres.
    def!(lua, t, "obs_source_process_filter_begin", 3, |l, a| {
        let _ = (a.ud::<LSource>(0, "obs_source_t *")?, a.i(1)?, a.i(2)?);
        ok(gfx(l).gfx.filter_begin())
    });
    def!(lua, t, "obs_source_process_filter_end", 4, |l, a| {
        let (_, e) = (a.ud::<LSource>(0, "obs_source_t *")?, a.ud::<LEffect>(1, ET)?);
        let (w, h) = (a.n(2)? as u32, a.n(3)? as u32);
        gfx(l).gfx.filter_end(e.map(|e| e.0), w, h, "Draw");
        none()
    });
    def!(lua, t, "obs_source_process_filter_tech_end", 5, |l, a| {
        let (_, e) = (a.ud::<LSource>(0, "obs_source_t *")?, a.ud::<LEffect>(1, ET)?);
        let (w, h, tech) = (a.n(2)? as u32, a.n(3)? as u32, a.s(4)?);
        gfx(l).gfx.filter_end(e.map(|e| e.0), w, h, tech.as_deref().unwrap_or("Draw"));
        none()
    });
    def!(lua, t, "obs_source_video_render", 1, |l, a| {
        if let Some(s) = a.ud::<LSource>(0, "obs_source_t *")? {
            gfx(l).gfx.source_render(&s.0);
        }
        none()
    });
    def!(lua, t, "obs_source_skip_video_filter", 1, |l, a| {
        let _ = a.ud::<LSource>(0, "obs_source_t *")?;
        gfx(l).gfx.skip_filter();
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

    def!(lua, t, "gs_matrix_transpose", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        let m = *g.top();
        *g.top() = transpose(&m);
        none()
    });
    def!(lua, t, "gs_matrix_set", 1, |l, a| {
        if let Some(m) = mat_arg(a, 0)? {
            *gfx(l).gfx.top() = m;
        }
        none()
    });
    def!(lua, t, "gs_matrix_get", 1, |l, a| {
        let m = *gfx(l).gfx.top();
        mat_out(a, 0, &m)?;
        none()
    });
    def!(lua, t, "gs_matrix_mul", 1, |l, a| {
        if let Some(m) = mat_arg(a, 0)? {
            let g = &mut gfx(l).gfx;
            let top = *g.top();
            *g.top() = mul_4x4(&m, &top);
        }
        none()
    });

    // `struct matrix4` (`graphics/matrix4.h`).
    def!(lua, t, "matrix4", 0, |l, a| LMat4::new(l));
    def!(lua, t, "matrix4_identity", 1, |l, a| {
        mat_out(a, 0, &IDENT)?;
        none()
    });
    def!(lua, t, "matrix4_copy", 2, |l, a| {
        if let Some(m) = mat_arg(a, 1)? {
            mat_out(a, 0, &m)?;
        }
        none()
    });
    def!(lua, t, "matrix4_mul", 3, |l, a| {
        if let (Some(m1), Some(m2)) = (mat_arg(a, 1)?, mat_arg(a, 2)?) {
            mat_out(a, 0, &mul_4x4(&m1, &m2))?;
        }
        none()
    });
    def!(lua, t, "matrix4_determinant", 1, |l, a| ok(mat_arg(a, 0)?.map_or(0.0, |m| determinant(&m)) as f64));
    def!(lua, t, "matrix4_inv", 2, |l, a| {
        let Some(m) = mat_arg(a, 1)? else { return no() };
        match inverse(&m) {
            Some(d) => {
                mat_out(a, 0, &d)?;
                ok(true)
            }
            None => ok(false),
        }
    });
    def!(lua, t, "matrix4_transpose", 2, |l, a| {
        if let Some(m) = mat_arg(a, 1)? {
            mat_out(a, 0, &transpose(&m))?;
        }
        none()
    });
    def!(lua, t, "matrix4_translate3f", 5, |l, a| {
        let v = [a.n(2)? as f32, a.n(3)? as f32, a.n(4)? as f32, 1.0];
        if let Some(m) = mat_arg(a, 1)? {
            mat_out(a, 0, &mul_4x4(&m, &translation(v)))?;
        }
        none()
    });
    def!(lua, t, "matrix4_translate3v", 3, |l, a| {
        if let (Some(m), Some(v)) = (mat_arg(a, 1)?, vec3_arg(a, 2)?) {
            mat_out(a, 0, &mul_4x4(&m, &translation([v[0], v[1], v[2], 1.0])))?;
        }
        none()
    });
    def!(lua, t, "matrix4_translate4v", 3, |l, a| {
        if let (Some(m), Some(v)) = (mat_arg(a, 1)?, a.ud::<LVec4>(2, "struct vec4 *")?) {
            mat_out(a, 0, &mul_4x4(&m, &translation([v.x, v.y, v.z, v.w])))?;
        }
        none()
    });
    def!(lua, t, "matrix4_rotate_aa4f", 6, |l, a| {
        let r = axisang_matrix(a.n(2)? as f32, a.n(3)? as f32, a.n(4)? as f32, a.n(5)? as f32);
        if let Some(m) = mat_arg(a, 1)? {
            mat_out(a, 0, &mul_4x4(&m, &r))?;
        }
        none()
    });
    def!(lua, t, "matrix4_scale3f", 5, |l, a| {
        let v = [a.n(2)? as f32, a.n(3)? as f32, a.n(4)? as f32];
        if let Some(m) = mat_arg(a, 1)? {
            mat_out(a, 0, &mul_4x4(&m, &scaling(v)))?;
        }
        none()
    });
    def!(lua, t, "matrix4_scale", 3, |l, a| {
        if let (Some(m), Some(v)) = (mat_arg(a, 1)?, vec3_arg(a, 2)?) {
            mat_out(a, 0, &mul_4x4(&m, &scaling(v)))?;
        }
        none()
    });
    def!(lua, t, "matrix4_translate3v_i", 3, |l, a| {
        if let (Some(v), Some(m)) = (vec3_arg(a, 1)?, mat_arg(a, 2)?) {
            mat_out(a, 0, &translate_i(v, &m))?;
        }
        none()
    });
    def!(lua, t, "matrix4_scale_i", 3, |l, a| {
        if let (Some(v), Some(m)) = (vec3_arg(a, 1)?, mat_arg(a, 2)?) {
            mat_out(a, 0, &scale_i(v, &m))?;
        }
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
    // `gs_reset_blend_state` : l'opération ne revient à ADD que si les
    // facteurs changent.
    def!(lua, t, "gs_reset_blend_state", 0, |l, a| {
        let g = &mut gfx(l).gfx;
        let b = g.blend.get_or_insert(BLEND_RESET);
        b.enabled = true;
        if (b.src_c, b.dst_c, b.src_a, b.dst_a) != (BLEND_SRCALPHA, BLEND_INVSRCALPHA, BLEND_ONE, BLEND_INVSRCALPHA) {
            *b = BLEND_RESET;
        }
        none()
    });
    def!(lua, t, "gs_blend_op", 1, |l, a| {
        let op = a.i(0)?;
        gfx(l).gfx.blend.get_or_insert(BLEND_RESET).op = op;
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
