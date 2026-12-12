//! Stroke Glow Shadow 1.6.1 de FiniteSingularity (`obs-stroke-filter.c`,
//! `obs-glow-filter.c`, `stroke.c`, `glow.c`, `blur/*.c`) : filtres et
//! sources « Contour », « Lueur » et « Ombre ». Le contour mesure la
//! distance au bord de l'image par une diffusion par sauts (« jump flood »,
//! textures `GS_RG32F`) ; la lueur et l'ombre floutent un masque de l'alpha
//! (noyau triangulaire ou Dual Kawase, textures `GS_R16F`). Chaque passe est
//! dessinée avec le `.effect` d'origine, dans une texture gardée. Le rendu
//! est appelé par `video_filters.rs` (filtres) et `video.rs` (sources).

#[cfg(test)]
mod tests;

use crate::composite_blur::{float, source_list, vis};
use crate::shader_filter::{Capture, Rendered};
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, PathType, Properties, PropertyContainer, TextType};
use obs_video::{Blend, Depth, FxTex, Node, TexId};
use std::sync::Arc;

const PLUGIN_INFO: &str = "<a href=\"https://github.com/finitesingularity/obs-stroke-glow-shadow/\">Stroke Glow Shadow</a> (1.6.1) by <a href=\"https://twitch.tv/finitesingularity\">FiniteSingularity</a>";

pub const STROKE_FILTER: &str = "obs_stroke_filter";
pub const GLOW_FILTER: &str = "obs_glow_filter";
pub const SHADOW_FILTER: &str = "obs_shadow_filter";
pub const STROKE_SOURCE: &str = "obs_stroke_source";
pub const GLOW_SOURCE: &str = "obs_glow_source";
pub const SHADOW_SOURCE: &str = "obs_shadow_source";

pub const STROKE_NAME: &str = "Contour";
pub const GLOW_NAME: &str = "Lueur";
pub const SHADOW_NAME: &str = "Ombre";

/// Effet rendu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Stroke,
    /// `FILTER_TYPE_GLOW`
    Glow,
    /// `FILTER_TYPE_SHADOW`
    Shadow,
}

/// Le filtre du module de cet identifiant.
pub fn filter(id: &str) -> Option<Kind> {
    match id {
        STROKE_FILTER => Some(Kind::Stroke),
        GLOW_FILTER => Some(Kind::Glow),
        SHADOW_FILTER => Some(Kind::Shadow),
        _ => None,
    }
}

/// La source du module de cet identifiant.
pub fn source(id: &str) -> Option<Kind> {
    match id {
        STROKE_SOURCE => Some(Kind::Stroke),
        GLOW_SOURCE => Some(Kind::Glow),
        SHADOW_SOURCE => Some(Kind::Shadow),
        _ => None,
    }
}

// `enum padding_type`
const PADDING_NONE: i64 = 0;
const PADDING_AUTO: i64 = 1;
const PADDING_MANUAL: i64 = 2;
// `enum stroke_fill_type`, `enum glow_fill_type`
const FILL_COLOR: i64 = 1;
const FILL_SOURCE: i64 = 2;
const FILL_IMAGE: i64 = 3;
// `enum stroke_position`
const STROKE_OUTER: i64 = 1;
const STROKE_INNER: i64 = 2;
const STROKE_OUTER_CONTOUR: i64 = 3;
const STROKE_INNER_CONTOUR: i64 = 4;
// `enum glow_position`
const GLOW_OUTER: i64 = 1;
const GLOW_INNER: i64 = 2;
// `enum blur_type` (tout autre choix : Dual Kawase)
const BLUR_TRIANGULAR: i64 = 1;
const BLUR_DUAL_KAWASE: i64 = 2;

/// `stroke_filter_defaults`, `glow_filter_defaults`,
/// `shadow_filter_defaults`
pub fn defaults(kind: Kind, s: &mut Data) {
    if kind == Kind::Stroke {
        s.set_default_double("stroke_size", 4.0);
        s.set_default_double("stroke_offset", 0.0);
        s.set_default_int("stroke_fill_type", FILL_COLOR);
        s.set_default_string("stroke_fill_source", "");
        s.set_default_int("stroke_fill_color", 0xFFFF_FFFF);
        s.set_default_int("stroke_offset_quality", 1);
        s.set_default_int("stroke_position", STROKE_OUTER);
        s.set_default_bool("ignore_source_border", true);
        s.set_default_bool("fill", true);
        s.set_default_double("contour_spacing", 10.0);
        s.set_default_double("contour_offset", 0.0);
        s.set_default_double("contour_spacing_power", 1.0);
        s.set_default_double("jump_flood_threshold_outer", 100.0);
        s.set_default_double("jump_flood_threshold_inner", 0.0);
        s.set_default_double("contour_falloff_start", 0.0);
        s.set_default_double("contour_falloff_end", 2000.0);
        return;
    }
    let shadow = kind == Kind::Shadow;
    s.set_default_double("glow_size", 4.0);
    s.set_default_double("glow_intensity", 100.0);
    s.set_default_int("glow_fill_type", FILL_COLOR);
    s.set_default_int("glow_fill_color", if shadow { 0xFF11_1111 } else { 0xFFFF_FFFF });
    s.set_default_int("glow_position", GLOW_OUTER);
    if shadow {
        s.set_default_int("blur_type", BLUR_TRIANGULAR);
    }
    s.set_default_double("glow_offset_angle", if shadow { 45.0 } else { 0.0 });
    s.set_default_double("glow_offset_distance", if shadow { 10.0 } else { 0.0 });
    if shadow {
        s.set_default_bool("ignore_source_border", true);
    }
    s.set_default_double("threshold_outer", 100.0);
    s.set_default_double("threshold_inner", 0.0);
}

/// Source que montre une source du module (`stroke_source`,
/// `glow_source`) ; vide : aucune.
pub fn input_name(kind: Kind, s: &Data) -> &str {
    s.get_string(if kind == Kind::Stroke { "stroke_source" } else { "glow_source" })
}

/// Source de remplissage à rendre (remplissage « Source »).
pub fn fill_name(kind: Kind, s: &Data) -> Option<&str> {
    let (ty, name) = match kind {
        Kind::Stroke => ("stroke_fill_type", "stroke_fill_source"),
        _ => ("glow_fill_type", "glow_fill_source"),
    };
    let name = s.get_string(name);
    (s.get_int(ty) == FILL_SOURCE && !name.is_empty()).then_some(name)
}

/// `vec4_from_rgba`
fn rgba(v: i64) -> [f32; 4] {
    (v as u32).to_le_bytes().map(|b| f32::from(b) / 255.0)
}

/// `vec4_from_rgba_srgb`
fn rgba_linear(v: i64) -> [f32; 4] {
    let l = |u: f32| if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) };
    let [r, g, b, a] = rgba(v);
    [l(r), l(g), l(b), a]
}

/// `stroke_filter_update`
#[derive(Clone, Debug, PartialEq)]
struct Stroke {
    size: f32,
    offset: f32,
    color: [f32; 4],
    fill_type: i64,
    position: i64,
    contour_spacing: f32,
    contour_offset: f32,
    contour_falloff: [f32; 2],
    contour_power: f32,
    threshold: f32,
    /// `pad_l`, `_r`, `_t`, `_b` : les quatre sont égaux.
    pad: u32,
    infill: bool,
}

impl Stroke {
    fn of(s: &Data) -> Self {
        let f = |k: &str| s.get_double(k) as f32;
        let (size, offset) = (f("stroke_size"), f("stroke_offset"));
        let position = s.get_int("stroke_position");
        let padding = s.get_int("stroke_padding");
        let inner = matches!(position, STROKE_INNER | STROKE_INNER_CONTOUR);
        let mut amount = if padding == PADDING_MANUAL { s.get_int("padding_amount") as u32 } else { 0 };
        if padding == PADDING_AUTO && position == STROKE_OUTER {
            amount = size as u32 + offset as u32;
        }
        let threshold = s.get_double(if inner { "jump_flood_threshold_inner" } else { "jump_flood_threshold_outer" });
        Self {
            size,
            offset,
            color: rgba(s.get_int("stroke_fill_color")),
            fill_type: s.get_int("stroke_fill_type"),
            position,
            contour_spacing: f("contour_spacing"),
            contour_offset: f("contour_offset"),
            contour_falloff: [f("contour_falloff_start"), f("contour_falloff_end")],
            contour_power: f("contour_spacing_power"),
            threshold: threshold.clamp(0.01, 99.99) as f32 / 100.0,
            pad: if !s.get_bool("ignore_source_border") && inner {
                1
            } else if matches!(position, STROKE_OUTER | STROKE_OUTER_CONTOUR) {
                amount
            } else {
                0
            },
            infill: s.get_bool("fill"),
        }
    }

    fn inner(&self) -> bool {
        !matches!(self.position, STROKE_OUTER | STROKE_OUTER_CONTOUR)
    }

    fn contour(&self) -> bool {
        matches!(self.position, STROKE_INNER_CONTOUR | STROKE_OUTER_CONTOUR)
    }
}

/// `glow_filter_update`
#[derive(Clone, Debug, PartialEq)]
struct Glow {
    size: f32,
    intensity: f32,
    ignore_border: bool,
    fill: bool,
    triangular: bool,
    color: [f32; 4],
    color_linear: [f32; 4],
    fill_type: i64,
    outer: bool,
    threshold: f32,
    pad: u32,
    /// Décalage de l'ombre, en pixels.
    offset: [f32; 2],
}

impl Glow {
    fn of(kind: Kind, s: &Data) -> Self {
        let size = s.get_double("glow_size") as f32;
        let outer = s.get_int("glow_position") == GLOW_OUTER;
        let padding = s.get_int("glow_padding");
        let distance = s.get_double("glow_offset_distance");
        let shadow = kind == Kind::Shadow;
        let mut amount = if padding == PADDING_MANUAL { s.get_int("padding_amount") as u32 } else { 0 };
        if padding == PADDING_AUTO && outer {
            amount = (f64::from(size) * 3.5 + if shadow { distance } else { 0.0 }) as u32;
        }
        // `RAD`
        let angle = s.get_double("glow_offset_angle") * f64::from(0.017_453_292_f32);
        Self {
            size,
            intensity: s.get_double("glow_intensity") as f32 / 100.0,
            ignore_border: s.get_bool("ignore_source_border"),
            fill: s.get_bool("fill"),
            triangular: s.get_int("blur_type") == BLUR_TRIANGULAR,
            color: rgba(s.get_int("glow_fill_color")),
            color_linear: rgba_linear(s.get_int("glow_fill_color")),
            fill_type: s.get_int("glow_fill_type"),
            outer,
            threshold: s.get_double(if outer { "threshold_outer" } else { "threshold_inner" }) as f32 / 100.0,
            pad: if outer { amount } else { 0 },
            offset: if shadow { [(distance * angle.cos()) as f32, (distance * angle.sin()) as f32] } else { [0.0; 2] },
        }
    }
}

/// Effets du module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Fx {
    Sdf,
    SdfSource,
    Glow,
    GlowSource,
    AlphaBlur,
    KawaseDown,
    KawaseUp,
    Mix,
}

impl Fx {
    /// Texte et nom de fichier du `.effect`.
    fn source(self) -> (&'static str, &'static str) {
        macro_rules! fx {
            ($f:literal) => {
                (include_str!(concat!("../data/stroke-glow-shadow/", $f)), $f)
            };
        }
        match self {
            Fx::Sdf => fx!("jump-flood-sdf.effect"),
            Fx::SdfSource => fx!("jump-flood-sdf-source.effect"),
            Fx::Glow => fx!("glow.effect"),
            Fx::GlowSource => fx!("glow_source.effect"),
            Fx::AlphaBlur => fx!("alpha_blur_1d.effect"),
            Fx::KawaseDown => fx!("dual_kawase_down_sample.effect"),
            Fx::KawaseUp => fx!("dual_kawase_up_sample.effect"),
            Fx::Mix => fx!("mix.effect"),
        }
    }

    /// `load_shader_effect` : compilé une fois ; `None` s'il ne compile
    /// pas (erreurs au journal, comme le module).
    fn effect(self) -> Option<Arc<obs_video::effect::Effect>> {
        type Cache = std::collections::HashMap<Fx, Option<Arc<obs_video::effect::Effect>>>;
        thread_local! {
            static CACHE: std::cell::RefCell<Cache> = Default::default();
        }
        CACHE.with(|c| {
            c.borrow_mut()
                .entry(self)
                .or_insert_with(|| {
                    let (text, file) = self.source();
                    match obs_video::effect::create(text, file, &|_| None) {
                        Ok(e) => Some(Arc::new(e)),
                        Err(e) => {
                            log::warn!("[obs-stroke-glow-shadow] Unable to load {file} file.  Errors:\n{e}");
                            None
                        }
                    }
                })
                .clone()
        })
    }

    /// Clé des pipelines de l'effet.
    fn key(self) -> u64 {
        (1 << 52) | self as u64
    }
}

/// `set_blending_parameters` : mélange coupé, ONE / ZERO.
const NO_BLEND: Blend = Blend::Funcs { enabled: false, src_c: 1, dst_c: 0, src_a: 1, dst_a: 0, op: 0 };
/// Mélange de ce qui dessine la source (`gs_reset_blend_state`).
const OUTPUT_BLEND: Blend = Blend::Funcs { enabled: true, src_c: 4, dst_c: 5, src_a: 1, dst_a: 5, op: 0 };

type Values = Vec<(String, Vec<u8>)>;
type Textures = Vec<(String, FxTex, bool)>;

/// Valeur d'un paramètre (`gs_effect_set_float`, `_vec2`, `_vec4`).
fn val(name: &str, v: &[f32]) -> (String, Vec<u8>) {
    (name.to_owned(), v.iter().flat_map(|f| f.to_le_bytes()).collect())
}

/// Booléen passé en flottant.
fn flag(on: bool) -> [f32; 1] {
    [f32::from(u8::from(on))]
}

/// Texture lue telle quelle (`gs_effect_set_texture`).
fn tex(name: &str, t: &FxTex) -> (String, FxTex, bool) {
    (name.to_owned(), t.clone(), false)
}

fn vec2(s: (u32, u32)) -> [f32; 2] {
    [s.0 as f32, s.1 as f32]
}

/// `gs_effect_loop` d'une technique, `gs_draw_sprite` à la taille `size`.
fn draw(
    fx: Fx,
    tech: &str,
    values: Values,
    textures: Textures,
    size: (u32, u32),
    blend: Blend,
    srgb: bool,
) -> Vec<Node> {
    let Some(effect) = fx.effect() else { return Vec::new() };
    let Some(ti) = effect.techniques.iter().position(|t| t.name == tech) else { return Vec::new() };
    (0..effect.techniques[ti].passes.len())
        .map(|pass| {
            Node::Effect(Box::new(obs_video::EffectNode {
                effect: effect.clone(),
                key: fx.key(),
                technique: ti,
                pass,
                values: values.clone(),
                textures: textures.clone(),
                xf: obs_scene::Affine2::IDENTITY,
                width: size.0 as f32,
                height: size.1 as f32,
                flip: 0,
                blend,
                srgb,
                view_proj: None,
            }))
        })
        .collect()
}

/// Textures gardées d'un effet (`gs_texrender`), prises dans l'ordre des
/// passes : `ids` grandit au besoin.
pub(crate) struct Kept<'a> {
    pub ids: &'a mut Vec<TexId>,
    /// Prochain identifiant libre du moteur.
    pub next: &'a mut TexId,
}

/// Les passes d'une image, dans l'ordre.
struct Passes<'a> {
    kept: Kept<'a>,
    used: usize,
    captures: Vec<Capture>,
}

impl Passes<'_> {
    fn id(&mut self) -> TexId {
        if self.used == self.kept.ids.len() {
            self.kept.ids.push(*self.kept.next);
            *self.kept.next += 1;
        }
        self.used += 1;
        self.kept.ids[self.used - 1]
    }

    /// Une passe rendue dans la texture `id`, à mélange coupé.
    #[allow(clippy::too_many_arguments)]
    fn pass_in(&mut self, id: TexId, fx: Fx, tech: &str, v: Values, t: Textures, size: (u32, u32), d: Depth) -> FxTex {
        self.captures.push((id, size, draw(fx, tech, v, t, size, NO_BLEND, false), d));
        FxTex::Tex(id)
    }

    /// Une passe rendue dans une texture de plus.
    fn pass(&mut self, fx: Fx, tech: &str, v: Values, t: Textures, size: (u32, u32), d: Depth) -> FxTex {
        let id = self.id();
        self.pass_in(id, fx, tech, v, t, size, d)
    }
}

/// Ce que l'effet lit.
pub(crate) struct Input {
    /// Filtre : sa cible (`obs_source_process_filter_begin`) ; sinon la
    /// source montrée, rendue à sa taille.
    pub filter: bool,
    pub image: FxTex,
    /// Taille de l'image.
    pub size: (u32, u32),
    /// Source de remplissage rendue à sa taille ; `None` : introuvable.
    pub fill: Option<FxTex>,
}

/// `stroke_filter_video_render`, `glow_filter_video_render` : taille,
/// dessins et textures à rendre d'abord.
pub(crate) fn render(kind: Kind, s: &Data, input: &Input, kept: Kept) -> Rendered {
    let mut s = s.clone();
    defaults(kind, &mut s);
    let mut p = Passes { kept, used: 0, captures: Vec::new() };
    if input.size.0 == 0 || input.size.1 == 0 {
        return Rendered { size: input.size, nodes: Vec::new(), captures: Vec::new() };
    }
    let (size, nodes) = match kind {
        Kind::Stroke => stroke(&Stroke::of(&s), input, &mut p),
        _ => glow(kind, &Glow::of(kind, &s), input, &mut p),
    };
    Rendered { size, nodes, captures: p.captures }
}

/// `skipRender` : le filtre laisse passer sa cible
/// (`obs_source_skip_video_filter`), en haut à gauche de la taille `size` ;
/// la source ne dessine rien, à la taille de celle qu'elle montre.
fn skip(input: &Input, size: (u32, u32)) -> ((u32, u32), Vec<Node>) {
    match input.image {
        FxTex::Tex(tex) if input.filter => {
            let node = Node::Texture {
                xf: obs_scene::Affine2::IDENTITY,
                width: input.size.0 as f32,
                height: input.size.1 as f32,
                tex,
                blend: Blend::Straight,
                srgb: true,
                point: false,
            };
            (size, vec![node])
        }
        _ => (input.size, Vec::new()),
    }
}

/// `render_padded_input`, `glow_render_padded_input` : l'image avec sa
/// marge, dans `input_texrender`.
fn padded(fx: Fx, input: &Input, pad: u32, p: &mut Passes) -> (FxTex, (u32, u32)) {
    let (sw, sh) = input.size;
    let size = (sw + 2 * pad, sh + 2 * pad);
    let mul = [size.0 as f32 / sw as f32, size.1 as f32 / sh as f32];
    let add = [-(pad as f32) / sw as f32, -(pad as f32) / sh as f32];
    let id = p.id();
    // Un filtre (`OBS_SOURCE_SRGB`) lit et écrit en sRGB linéarisé ; une
    // source copie tel quel.
    let nodes = draw(
        fx,
        "DrawCropPad",
        vec![val("mul_val", &mul), val("add_val", &add)],
        vec![("image".to_owned(), input.image.clone(), input.filter)],
        size,
        NO_BLEND,
        input.filter,
    );
    p.captures.push((id, size, nodes, Depth::Unorm8));
    (FxTex::Tex(id), size)
}

fn stroke(c: &Stroke, input: &Input, p: &mut Passes) -> ((u32, u32), Vec<Node>) {
    let (sw, sh) = input.size;
    let inner = c.inner();
    let out = if inner { input.size } else { (sw + 2 * c.pad, sh + 2 * c.pad) };
    if c.size <= 0.01 {
        return skip(input, out);
    }
    let fx = if input.filter { Fx::Sdf } else { Fx::SdfSource };
    let (image, size) = padded(fx, input, c.pad, p);
    let uv_size = val("uv_size", &vec2(size));
    let threshold = val("threshold", &[c.threshold]);

    // `render_jf_outer_threshold`, `render_jf_inner_threshold`
    let (a, b) = (p.id(), p.id());
    let mut field = p.pass_in(
        a,
        fx,
        if inner { "DrawThresholdInner" } else { "DrawThreshold" },
        vec![threshold.clone(), uv_size.clone()],
        vec![tex("image", &image)],
        size,
        Depth::F32,
    );
    // `render_jf_passes_outer`, `render_jf_passes_inner` : deux textures
    // échangées, le saut divisé par deux à chaque passe.
    let extent = if c.contour() { size.0.max(size.1) as f32 } else { c.offset + c.size };
    let extent = extent as i32 + 1;
    let mut step = 1i32;
    while step < extent {
        step *= 2;
    }
    let mut targets = (b, a);
    while step > 0 {
        field = p.pass_in(
            targets.0,
            fx,
            "DrawJumpFloodStep",
            vec![val("offset", &[step as f32]), uv_size.clone()],
            vec![tex("image", &field)],
            size,
            Depth::F32,
        );
        targets = (targets.1, targets.0);
        step /= 2;
    }

    // `render_jf_distance`
    let mut cycle = (-c.contour_offset % 100.0) / 100.01;
    if cycle < 0.0 {
        cycle += 1.0;
    }
    let mut v = vec![
        threshold,
        uv_size,
        val("stroke_offset", &[c.offset]),
        val("contour_offset", &[cycle * (c.contour_spacing + c.size)]),
        val("contour_spacing", &[c.contour_spacing]),
        val("stroke_extent", &[if c.contour() { c.size } else { c.offset + c.size }]),
        val("contour_falloff_start", &[c.contour_falloff[0]]),
        val("contour_falloff_end", &[c.contour_falloff[1]]),
        val("contour_spacing_power", &[c.contour_power]),
    ];
    if !input.filter {
        v.push(val("infill", &flag(c.infill)));
    }
    let field_name = if inner { "inner_distance_field" } else { "outer_distance_field" };
    let mut t = vec![tex(field_name, &field), tex("overlay", &image)];
    match c.fill_type {
        FILL_COLOR => v.push(val("stroke_fill_color", &c.color)),
        FILL_SOURCE => match &input.fill {
            Some(f) => t.push(tex("stroke_fill_source", f)),
            None => v.push(val("stroke_fill_color", &[0.0; 4])),
        },
        _ => {}
    }
    // Le module compare le type de remplissage (1, 2) au drapeau
    // « couleur » (0, 1) : seule la couleur prend la technique « Color ».
    let tech = format!(
        "Draw{}{}{}",
        if c.contour() { "Contour" } else { "Stroke" },
        if inner { "Inner" } else { "" },
        if c.fill_type == FILL_COLOR { "Color" } else { "Source" }
    );
    let image = p.pass(fx, &tech, v, t, size, Depth::Unorm8);

    // `render_cropped_output`
    let (mul, add) = if inner {
        let (d, pad) = (vec2(size), c.pad as f32);
        ([out.0 as f32 / d[0], out.1 as f32 / d[1]], [pad / d[0], pad / d[1]])
    } else {
        ([1.0; 2], [0.0; 2])
    };
    let nodes = draw(
        fx,
        "DrawOutput",
        vec![val("mul_val", &mul), val("add_val", &add)],
        vec![tex("output_image", &image)],
        out,
        OUTPUT_BLEND,
        input.filter || c.fill_type == FILL_COLOR,
    );
    (out, nodes)
}

/// `alpha_blur` : noyau triangulaire, en largeur puis en hauteur.
fn alpha_blur(c: &Glow, mask: &FxTex, size: (u32, u32), p: &mut Passes) -> FxTex {
    let tech = if c.ignore_border { "IgnoreBorder" } else { "IncludeBorder" };
    let mut pass = |image: &FxTex, step: [f32; 2]| {
        let v = vec![val("radius", &[c.size]), val("texel_step", &step)];
        p.pass(Fx::AlphaBlur, tech, v, vec![tex("image", image)], size, Depth::F16)
    };
    let h = pass(mask, [1.0 / size.0 as f32, 0.0]);
    pass(&h, [0.0, 1.0 / size.1 as f32])
}

/// `dual_kawase_blur` : descentes par moitiés, un palier de plus mêlé
/// selon le reste, puis les remontées.
fn dual_kawase(radius: i32, mask: &FxTex, size: (u32, u32), p: &mut Passes) -> FxTex {
    if radius <= 1 {
        return mask.clone();
    }
    type Img = (FxTex, (u32, u32));
    let at = |divisor: i32| ((size.0 / divisor as u32).max(1), (size.1 / divisor as u32).max(1));
    let step = |s: (u32, u32)| val("texel_step", &[1.0 / s.0 as f32, 1.0 / s.1 as f32]);
    let down = |i: &Img, divisor: i32, p: &mut Passes| -> Img {
        let s = at(divisor);
        (p.pass(Fx::KawaseDown, "Draw", vec![step(s)], vec![tex("image", &i.0)], s, Depth::F16), s)
    };
    let up = |i: &Img, divisor: i32, p: &mut Passes| -> Img {
        let s = at(divisor);
        (p.pass(Fx::KawaseUp, "Draw", vec![step(i.1)], vec![tex("image", &i.0)], s, Depth::F16), s)
    };
    let mut img: Img = (mask.clone(), size);
    let mut last = 1;
    let mut i = 2;
    while i <= radius {
        img = down(&img, i, p);
        last = i;
        i *= 2;
    }
    let residual = radius - last;
    if residual > 0 {
        let next = last * 2;
        let ratio = residual as f32 / (next - last) as f32;
        let base = img.clone();
        let more = down(&img, next, p);
        let more = up(&more, last, p);
        let t = vec![tex("image", &base.0), tex("image2", &more.0)];
        img = (p.pass(Fx::Mix, "Draw", vec![val("ratio", &[ratio])], t, base.1, Depth::F16), base.1);
    }
    let mut i = last / 2;
    while i >= 1 {
        img = up(&img, i, p);
        i /= 2;
    }
    img.0
}

fn glow(kind: Kind, c: &Glow, input: &Input, p: &mut Passes) -> ((u32, u32), Vec<Node>) {
    let out = (input.size.0 + 2 * c.pad, input.size.1 + 2 * c.pad);
    if kind == Kind::Glow && c.size <= 0.01 && !c.fill {
        return skip(input, out);
    }
    let fx = if input.filter { Fx::Glow } else { Fx::GlowSource };
    let (image, size) = padded(fx, input, c.pad, p);
    let threshold = val("threshold", &[c.threshold]);
    // `render_glow_alpha_mask`
    let mask = p.pass(fx, "ThresholdMask", vec![threshold.clone()], vec![tex("image", &image)], size, Depth::F16);
    let mask = if c.triangular { alpha_blur(c, &mask, size, p) } else { dual_kawase(c.size as i32, &mask, size, p) };

    // `render_glow_filter`
    let mut v = vec![
        threshold,
        val("offset", &[c.offset[0] / size.0 as f32, c.offset[1] / size.1 as f32]),
        val("intensity", &[c.intensity]),
    ];
    if !input.filter {
        v.push(val("fill_behind", &flag(c.fill)));
    }
    let mut t = vec![tex("image", &image), tex("glow_mask", &mask)];
    let mut from_source = false;
    match c.fill_type {
        FILL_COLOR => v.push(val("glow_fill_color", if input.filter { &c.color } else { &c.color_linear })),
        FILL_SOURCE => match &input.fill {
            Some(f) => {
                from_source = true;
                t.push(tex("glow_fill_source", f));
            }
            None => v.push(val("glow_fill_color", &[0.0; 4])),
        },
        _ => from_source = true,
    }
    let tech = format!(
        "{}{}",
        if c.outer { "FilterOuterGlow" } else { "FilterInnerGlow" },
        if from_source { "Source" } else { "Color" }
    );
    let image = p.pass(fx, &tech, v, t, size, Depth::F16);

    // `glow_render_cropped_output`
    let mut v = vec![val("mul_val", &[1.0; 2]), val("add_val", &[0.0; 2]), val("dither_size", &vec2(out))];
    if !input.filter {
        let color = c.fill_type == FILL_COLOR;
        v.push(val("content_linear", &flag(color)));
        v.push(val("decode_output", &flag(!color)));
    }
    (out, draw(fx, "DrawOutput", v, vec![tex("output_image", &image)], out, OUTPUT_BLEND, true))
}

fn int_list(p: &mut Properties, key: &str, desc: &str, items: &[(&str, i64)]) {
    if let Some(l) = p.add_list(key, desc, ComboType::List, ComboFormat::Int) {
        for (n, v) in items {
            l.list_add_int(n, *v);
        }
    }
}

/// Fonction appelée quand une propriété change.
fn on_change(p: &mut Properties, key: &str, f: impl Fn(&mut Properties, &Data) + Send + Sync + 'static) {
    if let Some(l) = p.get_mut(key) {
        l.set_modified_callback(move |p, _, s| {
            f(p, s);
            true
        });
    }
}

/// Marge : sa liste et sa taille.
fn padding(p: &mut Properties, key: &'static str) {
    let items = [("Aucune", PADDING_NONE), ("Automatique", PADDING_AUTO), ("Manuelle", PADDING_MANUAL)];
    int_list(p, key, "Marge", &items);
    on_change(p, key, move |p, s| vis(p, "padding_amount", s.get_int(key) == PADDING_MANUAL));
    p.add_int_slider("padding_amount", "Taille de la marge", 0, 4000, 1);
}

/// Remplissage : type, couleur, image et source.
fn fill(p: &mut Properties, prefix: &'static str, sources: &[(String, bool)]) {
    const IMAGES: &str = "Textures (*.bmp *.tga *.png *.jpeg *.jpg *.gif);;";
    let k = |s: &str| format!("{prefix}_fill_{s}");
    int_list(p, &k("type"), "Remplissage", &[("Couleur", FILL_COLOR), ("Source", FILL_SOURCE)]);
    // `setting_fill_type_modified`
    on_change(p, &k("type"), move |p, s| {
        let ty = s.get_int(&format!("{prefix}_fill_type"));
        if matches!(ty, FILL_COLOR | FILL_SOURCE | FILL_IMAGE) {
            for (name, t) in [("color", FILL_COLOR), ("source", FILL_SOURCE), ("image", FILL_IMAGE)] {
                vis(p, &format!("{prefix}_fill_{name}"), ty == t);
            }
        }
    });
    p.add_color_alpha(&k("color"), "Couleur");
    p.add_path(&k("image"), "Image", PathType::File, Some(IMAGES), None);
    source_list(p, &k("source"), "Source", "Aucune", sources);
    p.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
}

const PERCENT: (f64, f64, f64) = (0.0, 100.0, 0.01);
const PIXELS: (f64, f64, f64) = (0.0, 2000.0, 1.0);

/// Propriétés d'un filtre ou d'une source (`is_source`) ; `sources` :
/// sources puis scènes (`obs_enum_sources`, `obs_enum_scenes`).
pub fn properties(kind: Kind, is_source: bool, sources: &[(String, bool)]) -> Properties {
    let mut p = Properties::new();
    if is_source {
        let key = if kind == Kind::Stroke { "stroke_source" } else { "glow_source" };
        source_list(&mut p, key, "Source", "Aucune", sources);
    }
    if kind == Kind::Stroke {
        stroke_properties(&mut p, is_source, sources);
    } else {
        glow_properties(&mut p, kind, is_source, sources);
    }
    p
}

fn stroke_properties(p: &mut Properties, is_source: bool, sources: &[(String, bool)]) {
    let positions = [
        ("Trait extérieur", STROKE_OUTER),
        ("Trait intérieur", STROKE_INNER),
        ("Lignes extérieures", STROKE_OUTER_CONTOUR),
        ("Lignes intérieures", STROKE_INNER_CONTOUR),
    ];
    int_list(p, "stroke_position", "Position", &positions);
    // `setting_stroke_position_modified`
    on_change(p, "stroke_position", move |p, s| {
        let pos = s.get_int("stroke_position");
        if !(STROKE_OUTER..=STROKE_INNER_CONTOUR).contains(&pos) {
            return;
        }
        let inner = matches!(pos, STROKE_INNER | STROKE_INNER_CONTOUR);
        let contour = matches!(pos, STROKE_OUTER_CONTOUR | STROKE_INNER_CONTOUR);
        vis(p, "ignore_source_border", inner);
        vis(p, "jump_flood_threshold_inner", inner);
        vis(p, "jump_flood_threshold_outer", !inner);
        for k in [
            "contour_spacing",
            "contour_offset",
            "contour_spacing_power",
            "contour_falloff_start",
            "contour_falloff_end",
        ] {
            vis(p, k, contour);
        }
        vis(p, "stroke_offset", !contour);
        vis(p, "fill", pos == STROKE_OUTER && is_source);
        vis(p, "stroke_padding", !inner);
        vis(p, "padding_amount", !inner && s.get_int("stroke_padding") == PADDING_MANUAL);
    });
    p.add_bool("ignore_source_border", "Ignorer le bord de la source");
    p.add_bool("fill", "Remplir l'intérieur du trait");
    padding(p, "stroke_padding");
    float(p, "jump_flood_threshold_inner", "Seuil du masque", PERCENT, Some("%"));
    float(p, "jump_flood_threshold_outer", "Seuil du masque", PERCENT, Some("%"));
    float(p, "stroke_size", "Épaisseur du trait", PIXELS, Some("px"));
    float(p, "stroke_offset", "Décalage", PIXELS, Some("px"));
    float(p, "contour_spacing", "Espacement des lignes", PIXELS, Some("px"));
    float(p, "contour_spacing_power", "Puissance de l'espacement", (0.01, 2.0, 0.01), None);
    float(p, "contour_offset", "Cycle des lignes", (-500.0, 500.0, 0.01), Some("%"));
    float(p, "contour_falloff_start", "Début de l'atténuation", PIXELS, Some("px"));
    float(p, "contour_falloff_end", "Fin de l'atténuation", PIXELS, Some("px"));
    fill(p, "stroke", sources);
}

fn glow_properties(p: &mut Properties, kind: Kind, is_source: bool, sources: &[(String, bool)]) {
    let names = if kind == Kind::Glow {
        ["Lueur extérieure", "Lueur intérieure"]
    } else {
        ["Ombre extérieure", "Ombre intérieure"]
    };
    int_list(p, "glow_position", "Position", &[(names[0], GLOW_OUTER), (names[1], GLOW_INNER)]);
    // `setting_glow_position_modified` (`fill` n'existe que pour une source).
    on_change(p, "glow_position", |p, s| {
        let pos = s.get_int("glow_position");
        if !matches!(pos, GLOW_OUTER | GLOW_INNER) {
            return;
        }
        let outer = pos == GLOW_OUTER;
        vis(p, "ignore_source_border", !outer);
        vis(p, "fill", outer);
        vis(p, "glow_padding", outer);
        vis(p, "padding_amount", outer && s.get_int("glow_padding") == PADDING_MANUAL);
        vis(p, "threshold_inner", !outer);
        vis(p, "threshold_outer", outer);
    });
    p.add_bool("ignore_source_border", "Ignorer le bord de la source");
    if is_source {
        p.add_bool("fill", "Remplir l'intérieur");
    }
    padding(p, "glow_padding");
    int_list(p, "blur_type", "Type de flou", &[("Triangulaire", BLUR_TRIANGULAR), ("Dual Kawase", BLUR_DUAL_KAWASE)]);
    float(p, "threshold_inner", "Seuil du masque", PERCENT, Some("%"));
    float(p, "threshold_outer", "Seuil du masque", PERCENT, Some("%"));
    float(p, "glow_size", "Taille", (0.0, 100.0, 1.0), Some("px"));
    float(p, "glow_intensity", "Intensité", (0.0, 400.0, 0.1), Some("%"));
    if kind == Kind::Shadow {
        float(p, "glow_offset_angle", "Angle de la lumière", (-180.0, 180.0, 0.1), Some("°"));
        float(p, "glow_offset_distance", "Distance de l'ombre", (0.0, 50.0, 1.0), Some("px"));
    }
    fill(p, "glow", sources);
}
