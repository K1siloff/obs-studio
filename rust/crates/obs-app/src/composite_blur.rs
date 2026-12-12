//! Filtre « Composite Blur » de FiniteSingularity (Composite Blur 1.6.1,
//! `obs-composite-blur-filter.c`, `blur/*.c`) : flou gaussien (zone,
//! directionnel, zoom, mouvement, vectoriel), boîte (zone, directionnel,
//! zoom, tilt-shift), Dual Kawase, pixellisation (sept pavages, lissage,
//! rotation, Voronoï animé) et temporel ; une source d'arrière-plan composée
//! sous la cible avant le flou ; masque de l'effet (rognage, rectangle,
//! cercle, source, image) qui mêle la cible et le résultat. Chaque passe est
//! dessinée avec le `.effect` d'origine du module (chemin Direct3D), dans une
//! texture `GS_RGBA` à mélange coupé, puis `render_output.effect` dessine le
//! résultat. Le rendu est appelé par `video_filters.rs`.

mod kernel;
#[cfg(test)]
mod tests;

use crate::App;
use crate::shader_filter::Rendered;
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, GroupType, ListValue, PathType, Properties, PropertyContainer, TextType};
use obs_video::{Blend, Depth, FxTex, Node, TexId};
use std::sync::Arc;

pub const ID: &str = "obs_composite_blur";
/// `composite_blur_name`
pub const NAME: &str = "Composite Blur";

const PLUGIN_INFO: &str = "<a href=\"https://github.com/finitesingularity/obs-composite-blur/\">Composite Blur</a> (1.6.1) by <a href=\"https://twitch.tv/finitesingularity\">FiniteSingularity</a>";

/// Valeur par défaut : rien n'est dessiné (seuls les tests la nomment).
#[cfg(test)]
pub const ALGO_NONE: i64 = 0;
pub const ALGO_GAUSSIAN: i64 = 1;
pub const ALGO_BOX: i64 = 2;
pub const ALGO_DUAL_KAWASE: i64 = 3;
pub const ALGO_PIXELATE: i64 = 4;
pub const ALGO_TEMPORAL: i64 = 5;

#[cfg(test)]
pub const TYPE_NONE: i64 = 0;
pub const TYPE_AREA: i64 = 1;
pub const TYPE_DIRECTIONAL: i64 = 2;
pub const TYPE_ZOOM: i64 = 3;
pub const TYPE_MOTION: i64 = 4;
pub const TYPE_TILTSHIFT: i64 = 5;
pub const TYPE_VECTOR: i64 = 6;

pub const PIXELATE_SQUARE: i64 = 0;
pub const PIXELATE_HEXAGONAL: i64 = 1;
pub const PIXELATE_TRIAKIS: i64 = 2;
pub const PIXELATE_CIRCLE: i64 = 3;
pub const PIXELATE_TRIANGLE: i64 = 4;
pub const PIXELATE_VORONOI: i64 = 5;
pub const PIXELATE_RHOMBOID: i64 = 6;

pub const MASK_NONE: i64 = 0;
pub const MASK_CROP: i64 = 1;
pub const MASK_RECT: i64 = 2;
pub const MASK_CIRCLE: i64 = 3;
pub const MASK_SOURCE: i64 = 4;
pub const MASK_IMAGE: i64 = 5;

const MASK_FILTER_ALPHA: i64 = 0;
const MASK_FILTER_GRAYSCALE: i64 = 1;
const MASK_FILTER_LUMINOSITY: i64 = 2;
const MASK_FILTER_SLIDERS: i64 = 3;

const GRADIENT_SOBEL: i64 = 0;
const GRADIENT_FORWARD_DIFF: i64 = 1;
const GRADIENT_CENTRAL_LIMIT_DIFF: i64 = 2;

const CHANNEL_LUMINANCE: i64 = 4;
const CHANNEL_SATURATION: i64 = 5;

/// `MIN_GAUSSIAN_BLUR_RADIUS`, `MIN_BOX_BLUR_RADIUS`
const MIN_BLUR_RADIUS: f32 = 0.01;
/// `MIN_PIXELATE_BLUR_SIZE`
const MIN_PIXELATE_SIZE: f32 = 1.01;

/// `obs_module_text("CompositeBlurFilter.Background.None")` : valeur par
/// défaut des deux sources (le module la cherche comme un nom de source).
const NONE_TEXT: &str = "None";

/// `composite_blur_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_double("radius", 10.0);
    s.set_default_string("background", NONE_TEXT);
    s.set_default_int("passes", 1);
    s.set_default_int("kawase_passes", 10);
    s.set_default_string("effect_mask_source_source", NONE_TEXT);
    s.set_default_double("effect_mask_source_filter_multiplier", 1.0);
    s.set_default_double("pixelate_origin_x", -1.0e9);
    s.set_default_double("pixelate_origin_y", -1.0e9);
    s.set_default_double("pixelate_animation_speed", 50.0);
    s.set_default_double("effect_mask_circle_center_x", 50.0);
    s.set_default_double("effect_mask_circle_center_y", 50.0);
    s.set_default_double("effect_mask_circle_radius", 40.0);
    s.set_default_double("effect_mask_rect_center_x", 50.0);
    s.set_default_double("effect_mask_rect_center_y", 50.0);
    s.set_default_double("effect_mask_rect_width", 50.0);
    s.set_default_double("effect_mask_rect_height", 50.0);
    s.set_default_double("effect_mask_crop_top", 20.0);
    s.set_default_double("effect_mask_crop_bottom", 20.0);
    s.set_default_double("effect_mask_crop_left", 20.0);
    s.set_default_double("effect_mask_crop_right", 20.0);
    s.set_default_string("vector_source", "");
    s.set_default_double("temporal_current_weight", 0.95);
    s.set_default_double("temporal_clear_threshold", 5.0);
}

/// Réglages lus comme `composite_blur_update` (réglages avec leurs valeurs
/// par défaut).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    pub algo: i64,
    pub kind: i64,
    pub pixelate_type: i64,
    temporal_current_weight: f32,
    temporal_clear_threshold: f32,
    pixelate_smoothing_pct: f32,
    /// `pixelate_tessel_center` (pas encore posé : moins d'un milliard).
    pixelate_origin: [f32; 2],
    pixelate_animate: bool,
    pixelate_animation_speed: f32,
    pixelate_time: f32,
    /// cos θ, sin θ, cos −θ, sin −θ
    pixelate_trig: [f32; 4],
    pub mask_type: i64,
    crop: [f32; 4],
    crop_corner_radius: f32,
    crop_feathering: f32,
    crop_invert: bool,
    /// `mask_source_filter_*` (rouge, vert, bleu, alpha)
    mask_weights: [f32; 4],
    pub mask_source: String,
    pub mask_image: String,
    mask_multiplier: f32,
    mask_invert: bool,
    circle: [f32; 4],
    circle_invert: bool,
    rect: [f32; 6],
    rect_invert: bool,
    pub radius: f32,
    passes: i32,
    kawase_passes: f32,
    center: [f32; 2],
    inactive_radius: f32,
    angle: f32,
    tilt_shift: [f32; 3],
    vector_channel: i64,
    vector_amount: f32,
    vector_smoothing: f32,
    vector_gradient: i64,
    pub vector_source: String,
    pub background: String,
}

impl Settings {
    pub(crate) fn of(s: &Data) -> Self {
        let f = |k: &str| s.get_double(k) as f32;
        let theta = std::f64::consts::PI * f64::from(f("pixelate_rotation")) / 180.0;
        let filter = s.get_int("effect_mask_source_filter_list");
        let mask_weights = match filter {
            MASK_FILTER_ALPHA => [0.0, 0.0, 0.0, 1.0],
            MASK_FILTER_GRAYSCALE => [0.33334, 0.33333, 0.33333, 0.0],
            MASK_FILTER_LUMINOSITY => [0.299, 0.587, 0.114, 0.0],
            MASK_FILTER_SLIDERS => [
                f("effect_mask_source_filter_red"),
                f("effect_mask_source_filter_green"),
                f("effect_mask_source_filter_blue"),
                f("effect_mask_source_filter_alpha"),
            ],
            // Valeur inconnue : poids laissés à zéro (`bzalloc`).
            _ => [0.0; 4],
        };
        Self {
            algo: s.get_int("blur_algorithm"),
            kind: s.get_int("blur_type"),
            pixelate_type: s.get_int("pixelate_type"),
            temporal_current_weight: 1.0 - f("temporal_current_weight") * 0.94,
            temporal_clear_threshold: f("temporal_clear_threshold") / 100.0,
            pixelate_smoothing_pct: f("pixelate_smoothing_pct"),
            pixelate_origin: [f("pixelate_origin_x"), f("pixelate_origin_y")],
            pixelate_animate: s.get_bool("pixelate_animate"),
            pixelate_animation_speed: f("pixelate_animation_speed") / 100.0,
            pixelate_time: f("pixelate_time"),
            pixelate_trig: [theta.cos() as f32, theta.sin() as f32, (-theta).cos() as f32, (-theta).sin() as f32],
            mask_type: s.get_int("effect_mask"),
            crop: [
                f("effect_mask_crop_top"),
                f("effect_mask_crop_bottom"),
                f("effect_mask_crop_left"),
                f("effect_mask_crop_right"),
            ],
            crop_corner_radius: f("effect_mask_crop_corner_radius"),
            crop_feathering: f("effect_mask_crop_feathering"),
            crop_invert: s.get_bool("effect_mask_crop_invert"),
            mask_weights,
            mask_source: s.get_string("effect_mask_source_source").to_owned(),
            mask_image: s.get_string("effect_mask_source_file").to_owned(),
            mask_multiplier: f("effect_mask_source_filter_multiplier"),
            mask_invert: s.get_bool("effect_mask_source_invert"),
            circle: [
                f("effect_mask_circle_center_x"),
                f("effect_mask_circle_center_y"),
                f("effect_mask_circle_radius"),
                f("effect_mask_circle_feathering"),
            ],
            circle_invert: s.get_bool("effect_mask_circle_invert"),
            rect: [
                f("effect_mask_rect_center_x"),
                f("effect_mask_rect_center_y"),
                f("effect_mask_rect_width"),
                f("effect_mask_rect_height"),
                f("effect_mask_rect_corner_radius"),
                f("effect_mask_rect_feathering"),
            ],
            rect_invert: s.get_bool("effect_mask_rect_invert"),
            radius: f("radius"),
            passes: s.get_int("passes") as i32,
            kawase_passes: f("kawase_passes"),
            center: [f("center_x"), f("center_y")],
            inactive_radius: f("inactive_radius"),
            angle: f("angle"),
            tilt_shift: [f("tilt_shift_center"), f("tilt_shift_width"), f("tilt_shift_angle")],
            vector_channel: s.get_int("vector_blur_channel"),
            vector_amount: f("vector_blur_amount"),
            vector_smoothing: f("vector_blur_smoothing"),
            vector_gradient: s.get_int("vector_gradient_type"),
            vector_source: s.get_string("vector_source").to_owned(),
            background: s.get_string("background").to_owned(),
        }
    }

    /// `composite_blur_video_tick` : origine de la pixellisation et centre
    /// du zoom posés au milieu de la cible tant qu'ils ne l'ont pas été.
    pub(crate) fn origin_unset(&self) -> bool {
        self.pixelate_origin[0] < -1.0e8
    }
}

/// Noyau gaussien échantillonné (`sample_kernel`) : poids et décalages
/// (128 chacun, complétés de zéros), nombre utile.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kernel {
    pub weights: Vec<f32>,
    pub offsets: Vec<f32>,
    pub size: usize,
}

/// `sample_kernel` : poids discrets d'un rayon (×3) pris dans la table,
/// regroupés par deux pour l'échantillonnage linéaire.
pub(crate) fn sample_kernel(radius: f32) -> Kernel {
    const MAX_SIZE: usize = 128;
    const MAX_RADIUS: f32 = 250.0;
    let table = |i: usize| kernel::KERNEL.get(i).copied().unwrap_or(0.0);
    let radius = (f64::from(radius * 3.0).min(f64::from(MAX_RADIUS)).max(0.0)) as f32;
    let bins_per_pixel = (2.0 * kernel::SIZE as f32 - 1.0) / (1.0 + 2.0 * radius);
    let mut current_bin = 0usize;
    let mut fractional_bin = 0.5f32;
    let ceil_radius =
        if radius - (f64::from(radius).floor() as f32) < 0.001 { radius } else { f64::from(radius).ceil() as f32 };
    let fractional_extra = 1.0 - (ceil_radius - radius);
    let mut d_weights = Vec::new();
    for i in 0..=(ceil_radius as i32) {
        let fractional_pixel = if i < ceil_radius as i32 || fractional_extra < 0.002 { 1.0 } else { fractional_extra };
        let bpp_mult = if i == 0 { 0.5f32 } else { 1.0 };
        let mut weight = 1.0 / bpp_mult * fractional_bin * table(current_bin);
        let mut remaining_bins = bpp_mult * fractional_pixel * bins_per_pixel - fractional_bin;
        while f64::from(remaining_bins).floor() as i32 > 0 {
            current_bin += 1;
            weight += 1.0 / bpp_mult * table(current_bin);
            remaining_bins -= 1.0;
        }
        current_bin += 1;
        if remaining_bins > 1.0e-6 {
            weight += 1.0 / bpp_mult * table(current_bin) * remaining_bins;
            fractional_bin = 1.0 - remaining_bins;
        } else {
            fractional_bin = 1.0;
        }
        if !(0.0..=1.0001).contains(&weight) {
            log::warn!("   === BAD WEIGHT VALUE FOR GAUSSIAN === [{}] {weight:.6}", d_weights.len() + 1);
            weight = 0.0;
        }
        d_weights.push(weight);
    }
    let d_offsets: Vec<f32> = (0..=(ceil_radius as i32)).map(|i| i as f32).collect();
    let mut weights = vec![d_weights[0]];
    let mut offsets = vec![d_offsets[0]];
    let mut i = 1;
    while i + 1 < d_weights.len() {
        let weight = d_weights[i] + d_weights[i + 1];
        weights.push(weight);
        offsets.push((d_offsets[i] * d_weights[i] + d_offsets[i + 1] * d_weights[i + 1]) / weight);
        i += 2;
    }
    if d_weights.len() % 2 == 0 {
        weights.push(d_weights[d_weights.len() - 1]);
        offsets.push(d_offsets[d_offsets.len() - 1]);
    }
    let size = weights.len();
    weights.resize(MAX_SIZE, 0.0);
    offsets.resize(MAX_SIZE, 0.0);
    Kernel { weights, offsets, size }
}

/// Ce que le filtre garde entre deux images.
#[derive(Clone, Debug)]
pub(crate) struct State {
    /// `radius_last`, `last_vector_blur_amount`
    radius_last: f32,
    vector_last: f32,
    kernel: Option<Kernel>,
    /// `time` (animation du Voronoï)
    pub time: f32,
    /// Texture gardée du palier de Dual Kawase que lisent le mélange et la
    /// descente suivante (`base_render`).
    pub scratch: Option<TexId>,
}

impl Default for State {
    fn default() -> Self {
        Self { radius_last: -1.0, vector_last: 0.0, kernel: None, time: 0.0, scratch: None }
    }
}

impl State {
    /// `update_gaussian` : noyau refait quand le rayon ou la quantité du flou
    /// vectoriel changent (le dernier changé l'emporte).
    fn update_gaussian(&mut self, c: &Settings) {
        if c.radius != self.radius_last {
            self.radius_last = c.radius;
            self.kernel = Some(sample_kernel(c.radius));
        }
        if c.vector_amount != self.vector_last {
            self.vector_last = c.vector_amount;
            self.kernel = Some(sample_kernel(c.vector_amount.abs()));
        }
    }

    /// `composite_blur_video_tick` : temps de l'animation.
    pub(crate) fn tick(&mut self, c: &Settings, seconds: f32) {
        if c.pixelate_animate {
            self.time += seconds * c.pixelate_animation_speed;
        } else {
            self.time = c.pixelate_time;
        }
    }
}

/// Effets du module (chemin Direct3D).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Fx {
    Box1d,
    BoxRadial,
    BoxTiltShift,
    Composite,
    KawaseDown,
    KawaseUp,
    MaskCircle,
    MaskCrop,
    MaskSource,
    Gaussian1d,
    GaussianMotion,
    GaussianRadial,
    GaussianVector,
    /// `gradient_map.effect` : `<SAMPLE_FUNCTION>` du canal (0 :
    /// `sample_channel`, 1 : `luminance`, 2 : `saturation`).
    Gradient(u8),
    Mix,
    Pixelate(u8),
    Output,
    Temporal,
}

impl Fx {
    fn index(self) -> u64 {
        match self {
            Fx::Box1d => 0,
            Fx::BoxRadial => 1,
            Fx::BoxTiltShift => 2,
            Fx::Composite => 3,
            Fx::KawaseDown => 4,
            Fx::KawaseUp => 5,
            Fx::MaskCircle => 6,
            Fx::MaskCrop => 7,
            Fx::MaskSource => 8,
            Fx::Gaussian1d => 9,
            Fx::GaussianMotion => 10,
            Fx::GaussianRadial => 11,
            Fx::GaussianVector => 12,
            Fx::Mix => 13,
            Fx::Output => 14,
            Fx::Temporal => 15,
            Fx::Gradient(k) => 16 + u64::from(k),
            Fx::Pixelate(k) => 32 + u64::from(k),
        }
    }

    /// Texte et nom de fichier du `.effect`.
    fn source(self) -> (String, &'static str) {
        macro_rules! fx {
            ($f:literal) => {
                (include_str!(concat!("../data/composite-blur/", $f)).to_owned(), $f)
            };
        }
        match self {
            Fx::Box1d => fx!("box_1d.effect"),
            Fx::BoxRadial => fx!("box_radial.effect"),
            Fx::BoxTiltShift => fx!("box_tiltshift.effect"),
            Fx::Composite => fx!("composite.effect"),
            Fx::KawaseDown => fx!("dual_kawase_down_sample.effect"),
            Fx::KawaseUp => fx!("dual_kawase_up_sample.effect"),
            Fx::MaskCircle => fx!("effect_mask_circle.effect"),
            Fx::MaskCrop => fx!("effect_mask_crop.effect"),
            Fx::MaskSource => fx!("effect_mask_source.effect"),
            Fx::Gaussian1d => fx!("gaussian_1d.effect"),
            Fx::GaussianMotion => fx!("gaussian_motion.effect"),
            Fx::GaussianRadial => fx!("gaussian_radial.effect"),
            Fx::GaussianVector => fx!("gaussian_vector.effect"),
            Fx::Mix => fx!("mix.effect"),
            Fx::Output => fx!("render_output.effect"),
            Fx::Temporal => fx!("temporal_blur.effect"),
            // `load_gradient_shader_effect` : `dstr_replace` du marqueur.
            Fx::Gradient(k) => {
                let (text, file) = fx!("gradient_map.effect");
                let f = match k {
                    1 => "luminance",
                    2 => "saturation",
                    _ => "sample_channel",
                };
                (sobel_d3d(&text.replace("<SAMPLE_FUNCTION>", f)), file)
            }
            Fx::Pixelate(k) => match i64::from(k) {
                PIXELATE_HEXAGONAL => fx!("pixelate_hexagonal.effect"),
                PIXELATE_CIRCLE => fx!("pixelate_circle.effect"),
                PIXELATE_TRIANGLE => fx!("pixelate_triangle.effect"),
                PIXELATE_VORONOI => fx!("pixelate_voronoi.effect"),
                PIXELATE_RHOMBOID => fx!("pixelate_rhomboid.effect"),
                PIXELATE_TRIAKIS => fx!("pixelate_triakis.effect"),
                _ => fx!("pixelate_square.effect"),
            },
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
                    let read = |p: &str| {
                        p.ends_with("noise_fns.effect")
                            .then(|| include_str!("../data/composite-blur/noise_fns.effect").to_owned())
                    };
                    match obs_video::effect::create(&text, file, &read) {
                        Ok(e) => Some(Arc::new(e)),
                        Err(e) => {
                            log::warn!("[obs-composite-blur] Unable to load {file} file.  Errors:\n{e}");
                            None
                        }
                    }
                })
                .clone()
        })
    }

    /// Clé des pipelines de l'effet.
    fn key(self) -> u64 {
        (1 << 53) | self.index()
    }
}

/// `sobel_gradient` écrit pour Direct3D : une matrice remplie de neuf
/// nombres (`float3x3 A = { … }`, par lignes) et `mul` de deux vecteurs (un
/// produit scalaire), que la traduction OpenGL d'OBS ne sait pas rendre.
/// Remplacés par ce que Direct3D calcule : Gx = (l0 − l2)·(1, 2, 1),
/// Gy = (l0 + 2 l1 + l2)·(1, 0, −1), lignes l0 à l2 de la matrice.
fn sobel_d3d(text: &str) -> String {
    const LAST: &str = "float Gy = mul(mul(b2, A), b1);";
    let (Some(a), Some(b)) = (text.find("float3x3 A ="), text.find(LAST)) else { return text.to_owned() };
    format!(
        "{}float Gx = (tl - bl) + 2.0 * (tm - bm) + (tr - br);\n\tfloat Gy = (tl + 2.0 * ml + bl) - (tr + 2.0 * mr + br);{}",
        &text[..a],
        &text[b + LAST.len()..]
    )
}

/// `set_blending_parameters` : mélange coupé, ONE / ZERO.
const NO_BLEND: Blend = Blend::Funcs { enabled: false, src_c: 1, dst_c: 0, src_a: 1, dst_a: 0, op: 0 };
/// `draw_output_to_source` : SRCALPHA, INVSRCALPHA / ONE, INVSRCALPHA.
const OUTPUT_BLEND: Blend = Blend::Funcs { enabled: true, src_c: 4, dst_c: 5, src_a: 1, dst_a: 5, op: 0 };

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn i32b(v: i32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Une texture du rendu et sa taille.
#[derive(Clone)]
struct Img {
    tex: FxTex,
    size: (u32, u32),
}

/// Valeurs posées d'une passe.
type Values = Vec<(String, Vec<u8>)>;

fn val(name: &str, v: Vec<u8>) -> (String, Vec<u8>) {
    (name.to_owned(), v)
}

/// Une passe (`gs_effect_loop` de la technique, `gs_draw_sprite` à la
/// taille `size`) : ses dessins.
fn draw(
    fx: Fx,
    tech: &str,
    values: Values,
    textures: Vec<(String, FxTex, bool)>,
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

/// Une passe rendue dans une texture `GS_RGBA` (`gs_texrender_begin` à
/// mélange coupé), lue telle quelle par la suivante.
fn pass(fx: Fx, tech: &str, values: Values, textures: Vec<(String, FxTex, bool)>, size: (u32, u32)) -> Img {
    let size = (size.0.max(1), size.1.max(1));
    Img {
        tex: FxTex::Nodes {
            width: size.0,
            height: size.1,
            nodes: draw(fx, tech, values, textures, size, NO_BLEND, false),
        },
        size,
    }
}

fn image(i: &Img) -> (String, FxTex, bool) {
    ("image".to_owned(), i.tex.clone(), false)
}

/// Textures que le rendu lit en plus de sa cible.
pub(crate) struct Io {
    /// Texture gardée où la cible sans alpha prémultiplié est rendue
    /// (`input_texrender`).
    pub input: TexId,
    /// Source d'arrière-plan rendue à sa taille (`get_background`).
    pub background: Option<FxTex>,
    /// Masque de source ou d'image (`alpha_source`) ; `None` : source
    /// introuvable ou image illisible.
    pub mask: Option<FxTex>,
    /// Carte du flou vectoriel (`vector_blur_source`).
    pub vector: Option<FxTex>,
    /// Flou temporel : sortie de l'image précédente (aucune encore), texture
    /// où la sortie de celle-ci est gardée.
    pub temporal: Option<(Option<TexId>, TexId)>,
    /// Texture gardée du palier de base de Dual Kawase.
    pub scratch: Option<TexId>,
}

/// Une passe de plus à rendre dans une texture gardée, avant la sortie.
type Capture = crate::shader_filter::Capture;

/// Le rendu d'une image : état, réglages, cibles.
struct Ctx<'a> {
    c: &'a Settings,
    w: u32,
    h: u32,
    input: Img,
    background: Option<FxTex>,
    /// Carte du flou vectoriel (`vector_source`), à sa taille.
    vector: Option<FxTex>,
    /// Textures à rendre avant la sortie, dans l'ordre.
    captures: std::cell::RefCell<Vec<Capture>>,
    /// Texture du palier de base de Dual Kawase, pas encore prise.
    scratch: std::cell::Cell<Option<TexId>>,
}

impl Ctx<'_> {
    fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    /// `blend_composite` : avec une source d'arrière-plan, la cible du filtre
    /// (`obs_source_process_filter_end`, rendue de nouveau, alpha
    /// prémultiplié) posée sur le fond par `composite.effect` ; sinon
    /// `texture` telle quelle.
    fn composite(&self, texture: Img) -> Img {
        use crate::scripting_lua::gfx::FILTER_INPUT;
        let Some(bg) = &self.background else { return texture };
        let size = self.size();
        let nodes = draw(
            Fx::Composite,
            "Draw",
            Vec::new(),
            vec![("image".into(), FxTex::Tex(FILTER_INPUT), true), ("background".into(), bg.clone(), true)],
            size,
            NO_BLEND,
            true,
        );
        Img { tex: FxTex::Nodes { width: size.0, height: size.1, nodes }, size }
    }

    fn kernel_values(k: &Kernel) -> Values {
        vec![val("weight", f32s(&k.weights)), val("offset", f32s(&k.offsets)), val("kernel_size", i32b(k.size as i32))]
    }

    /// `render_video_gaussian`
    fn gaussian(&self, st: &State) -> Option<Img> {
        let c = self.c;
        let (w, h) = (self.w as f32, self.h as f32);
        let k = st.kernel.clone().unwrap_or_else(|| sample_kernel(0.0));
        let input = self.input.clone();
        if c.kind == TYPE_VECTOR {
            return Some(self.gaussian_vector(&k));
        }
        if !matches!(c.kind, TYPE_AREA | TYPE_DIRECTIONAL | TYPE_ZOOM | TYPE_MOTION) {
            return None;
        }
        if c.radius < MIN_BLUR_RADIUS {
            return Some(input);
        }
        let tex = self.composite(input);
        let kv = Self::kernel_values(&k);
        Some(match c.kind {
            TYPE_AREA => {
                let mut v = kv.clone();
                v.push(val("texel_step", f32s(&[1.0 / w, 0.0])));
                let tex = pass(Fx::Gaussian1d, "Draw", v, vec![image(&tex)], self.size());
                let mut v = kv;
                v.push(val("texel_step", f32s(&[0.0, 1.0 / h])));
                pass(Fx::Gaussian1d, "Draw", v, vec![image(&tex)], self.size())
            }
            TYPE_DIRECTIONAL | TYPE_MOTION => {
                // `-data->angle * (M_PI / 180.0f)` en double, rangé en float.
                let rads = (-f64::from(c.angle) * (std::f64::consts::PI / 180.0)) as f32;
                let mut v = kv;
                v.push(val("texel_step", f32s(&[f64::from(rads).cos() as f32 / w, f64::from(rads).sin() as f32 / h])));
                let fx = if c.kind == TYPE_MOTION { Fx::GaussianMotion } else { Fx::Gaussian1d };
                pass(fx, "Draw", v, vec![image(&tex)], self.size())
            }
            _ => {
                let mut v = kv;
                v.push(val("radial_center", f32s(&c.center)));
                v.push(val("inactive_radius", f32s(&[c.inactive_radius])));
                v.push(val("uv_size", f32s(&[w, h])));
                pass(Fx::GaussianRadial, "Draw", v, vec![image(&tex)], self.size())
            }
        })
    }

    /// `gaussian_vector_blur` : gradient de la carte (ou de la cible),
    /// lissé par Dual Kawase, puis flou le long du gradient.
    fn gaussian_vector(&self, k: &Kernel) -> Img {
        let c = self.c;
        let (w, h) = (self.w as f32, self.h as f32);
        let variant = match c.vector_channel {
            CHANNEL_LUMINANCE => 1,
            CHANNEL_SATURATION => 2,
            _ => 0,
        };
        let tech = match c.vector_gradient {
            GRADIENT_SOBEL => "DrawSobelGrad",
            GRADIENT_CENTRAL_LIMIT_DIFF => "DrawCentralDiffGrad",
            _ => "DrawForwardDiffGrad",
        };
        let _ = GRADIENT_FORWARD_DIFF;
        // La carte choisie, sinon l'entrée du filtre.
        let source = match &self.vector {
            Some(t) => Img { tex: t.clone(), size: self.size() },
            None => self.input.clone(),
        };
        let gradient = pass(
            Fx::Gradient(variant),
            tech,
            vec![val("channel", i32b(c.vector_channel as i32)), val("uv_size", f32s(&[w, h]))],
            vec![image(&source)],
            self.size(),
        );
        // `gaussian_vector_smooth_gradient` : Kawase de `smoothing + 1`.
        let smoothed = self.dual_kawase(gradient, c.vector_smoothing + 1.0);
        if c.vector_amount.abs() < MIN_BLUR_RADIUS {
            return self.input.clone();
        }
        let tex = self.composite(self.input.clone());
        let mut v = Self::kernel_values(k);
        v.push(val("blur_radius", f32s(&[c.vector_amount])));
        v.push(val("uv_size", f32s(&[w, h])));
        pass(Fx::GaussianVector, "Draw", v, vec![image(&tex), ("gradient".into(), smoothed.tex, false)], self.size())
    }

    /// `render_video_box`
    fn boxed(&self) -> Option<Img> {
        let c = self.c;
        let (w, h) = (self.w as f32, self.h as f32);
        if !matches!(c.kind, TYPE_AREA | TYPE_DIRECTIONAL | TYPE_ZOOM | TYPE_TILTSHIFT) {
            return None;
        }
        let radius = c.radius;
        if radius < MIN_BLUR_RADIUS {
            return Some(self.input.clone());
        }
        let mut tex = self.composite(self.input.clone());
        // `box_area_blur` passe au moins une fois ; les autres font
        // `passes` passes (au moins une ici : la curseur commence à 1).
        let passes = c.passes.max(1);
        let r = val("radius", f32s(&[radius]));
        for _ in 0..passes {
            tex = match c.kind {
                TYPE_AREA => {
                    let t = pass(
                        Fx::Box1d,
                        "Draw",
                        vec![r.clone(), val("texel_step", f32s(&[1.0 / w, 0.0]))],
                        vec![image(&tex)],
                        self.size(),
                    );
                    pass(
                        Fx::Box1d,
                        "Draw",
                        vec![r.clone(), val("texel_step", f32s(&[0.0, 1.0 / h]))],
                        vec![image(&t)],
                        self.size(),
                    )
                }
                TYPE_DIRECTIONAL => {
                    let rads = -c.angle * (std::f32::consts::PI / 180.0);
                    let step = [f64::from(rads).cos() as f32 / w, f64::from(rads).sin() as f32 / h];
                    pass(
                        Fx::Box1d,
                        "Draw",
                        vec![r.clone(), val("texel_step", f32s(&step))],
                        vec![image(&tex)],
                        self.size(),
                    )
                }
                TYPE_ZOOM => pass(
                    Fx::BoxRadial,
                    "Draw",
                    vec![r.clone(), val("radial_center", f32s(&c.center)), val("uv_size", f32s(&[w, h]))],
                    vec![image(&tex)],
                    self.size(),
                ),
                _ => {
                    let [center, width, angle] = c.tilt_shift;
                    let focus = vec![
                        r.clone(),
                        val("focus_center", f32s(&[1.0 - center])),
                        val("focus_width", f32s(&[width / 2.0])),
                        val("focus_angle", f32s(&[(f64::from(angle) * (std::f64::consts::PI / 180.0)) as f32])),
                        val("uv_size", f32s(&[w, h])),
                    ];
                    let mut v = focus.clone();
                    v.push(val("texel_step", f32s(&[1.0 / w, 0.0])));
                    let t = pass(Fx::BoxTiltShift, "Draw", v, vec![image(&tex)], self.size());
                    let mut v = focus;
                    v.push(val("texel_step", f32s(&[0.0, 1.0 / h])));
                    pass(Fx::BoxTiltShift, "Draw", v, vec![image(&t)], self.size())
                }
            };
        }
        Some(tex)
    }

    /// Image lue deux fois : rendue une fois dans la texture gardée (s'il
    /// en reste une et qu'elle n'est pas déjà une texture).
    fn kept(&self, img: Img) -> Img {
        if let FxTex::Nodes { nodes, .. } = &img.tex
            && let Some(id) = self.scratch.take()
        {
            self.captures.borrow_mut().push((id, img.size, nodes.clone(), Depth::Unorm8));
            return Img { tex: FxTex::Tex(id), size: img.size };
        }
        img
    }

    /// `dual_kawase_blur` de `texture` (l'entrée du filtre, ou le gradient
    /// du flou vectoriel) sur `kawase_passes`.
    fn dual_kawase(&self, texture: Img, kawase_passes: f32) -> Img {
        if kawase_passes <= 0.01 {
            return texture;
        }
        let (w, h) = (self.w, self.h);
        let down = |t: &Img, divisor: u32| -> Img {
            let size = ((w / divisor).max(1), (h / divisor).max(1));
            let step = [1.0 / size.0 as f32, 1.0 / size.1 as f32];
            pass(Fx::KawaseDown, "Draw", vec![val("texel_step", f32s(&step))], vec![image(t)], size)
        };
        let up = |t: &Img, divisor: u32| -> Img {
            let step = [1.0 / t.size.0 as f32, 1.0 / t.size.1 as f32];
            pass(Fx::KawaseUp, "Draw", vec![val("texel_step", f32s(&step))], vec![image(t)], (w / divisor, h / divisor))
        };
        // Sans palier (moins de 2), l'entrée est lue par le mélange et par
        // la descente : rendue une fois.
        let texture = if kawase_passes < 2.0 { self.kept(texture) } else { texture };
        let base_input = texture.clone();
        let mut tex = self.composite(texture);
        let mut last_pass = 0u32;
        let mut i = 2u32;
        while i as f32 <= kawase_passes {
            tex = down(&tex, i);
            last_pass = i;
            i *= 2;
        }
        // Sans palier, le mélange part de l'entrée (le module échange
        // `render` et `input_texrender`) ; sinon du dernier palier, lu aussi
        // par la descente suivante : rendu une fois dans une texture gardée.
        let residual = if last_pass > 0 { kawase_passes - last_pass as f32 } else { kawase_passes };
        if last_pass > 0 && residual > 0.0 {
            tex = self.kept(tex);
        }
        let base = if last_pass == 0 { base_input } else { tex.clone() };
        let last_pass = last_pass.max(1);
        if residual > 0.0 {
            let next_pass = last_pass * 2;
            let ratio = residual / (next_pass - last_pass) as f32;
            let t = down(&tex, next_pass);
            let t = up(&t, last_pass);
            tex = pass(
                Fx::Mix,
                "Draw",
                vec![val("ratio", f32s(&[ratio]))],
                vec![image(&base), ("image2".into(), t.tex, false)],
                base.size,
            );
        }
        let mut i = last_pass / 2;
        while i >= 1 {
            tex = up(&tex, i);
            i /= 2;
        }
        tex
    }

    /// `pixelate_square_blur` : entrée lissée par Dual Kawase (lissage en
    /// pourcentage de la taille), puis le pavage.
    fn pixelate(&self, st: &State) -> Img {
        let c = self.c;
        let radius = c.radius.max(1.0);
        let smoothed = self.dual_kawase(self.input.clone(), c.pixelate_smoothing_pct / 100.0 * radius);
        if radius < MIN_PIXELATE_SIZE {
            return smoothed;
        }
        let tex = self.composite(smoothed);
        let [cos_t, sin_t, cos_r, sin_r] = c.pixelate_trig;
        let origin = if c.origin_unset() { [self.w as f32 / 2.0, self.h as f32 / 2.0] } else { c.pixelate_origin };
        let mut v = vec![
            val("pixel_size", f32s(&[radius])),
            val("uv_size", f32s(&[self.w as f32, self.h as f32])),
            val("tess_origin", f32s(&origin)),
            val("cos_theta", f32s(&[cos_t])),
            val("cos_rtheta", f32s(&[cos_r])),
            val("sin_theta", f32s(&[sin_t])),
            val("sin_rtheta", f32s(&[sin_r])),
        ];
        if c.pixelate_type == PIXELATE_VORONOI {
            v.push(val("time", f32s(&[st.time])));
        }
        let kind = c.pixelate_type.clamp(0, 6) as u8;
        pass(Fx::Pixelate(kind), "Draw", v, vec![image(&tex)], self.size())
    }

    /// `temporal_blur` : mêlé à la sortie de l'image précédente.
    fn temporal(&self, io: &Io) -> Option<Img> {
        let c = self.c;
        let (read, write) = io.temporal?;
        let tex = self.composite(self.input.clone());
        let prior = read.map_or_else(|| tex.tex.clone(), FxTex::Tex);
        let nodes = draw(
            Fx::Temporal,
            "Draw",
            vec![
                val("current_weight", f32s(&[c.temporal_current_weight])),
                val("clear_threshold", f32s(&[c.temporal_clear_threshold])),
            ],
            vec![image(&tex), ("prior_image".into(), prior, false)],
            self.size(),
            NO_BLEND,
            false,
        );
        self.captures.borrow_mut().push((write, self.size(), nodes, Depth::Unorm8));
        Some(Img { tex: FxTex::Tex(write), size: self.size() })
    }

    /// `apply_effect_mask` : la cible et le résultat mêlés par le masque.
    fn mask(&self, filtered: Img, io: &Io) -> Img {
        let c = self.c;
        let (w, h) = (self.w as f32, self.h as f32);
        let min = w.min(h);
        let textures = |extra: Vec<(String, FxTex, bool)>| {
            let mut t = vec![image(&self.input), ("filtered_image".into(), filtered.tex.clone(), false)];
            t.extend(extra);
            t
        };
        match c.mask_type {
            MASK_CROP | MASK_RECT => {
                let (left, right, top, bot, corner, feathering, inv) = if c.mask_type == MASK_CROP {
                    let [t, b, l, r] = c.crop;
                    (l / 100.0, r / 100.0, t / 100.0, b / 100.0, c.crop_corner_radius, c.crop_feathering, c.crop_invert)
                } else {
                    let [cx, cy, rw, rh, corner, feathering] = c.rect;
                    (
                        (cx - rw / 2.0) / 100.0,
                        (100.0 - cx - rw / 2.0) / 100.0,
                        (cy - rh / 2.0) / 100.0,
                        (100.0 - cy - rh / 2.0) / 100.0,
                        corner,
                        feathering,
                        c.rect_invert,
                    )
                };
                let scale = [1.0 / (1.0 - right - left).max(1.0e-6), 1.0 / (1.0 - bot - top).max(1.0e-6)];
                let box_ar = [(1.0 - right - left) * w / min, (1.0 - bot - top) * h / min];
                let offset = [
                    if 1.0 - right - left > 0.0 { left } else { -1000.0 },
                    if 1.0 - bot - top > 0.0 { top } else { -1000.0 },
                ];
                let v = vec![
                    val("scale", f32s(&scale)),
                    val("box_aspect_ratio", f32s(&box_ar)),
                    val("offset", f32s(&offset)),
                    val("inv", i32b(i32::from(inv))),
                    val("corner_radius", f32s(&[corner / 100.0 * box_ar[0].min(box_ar[1])])),
                    val("feathering", f32s(&[feathering / 100.0])),
                ];
                pass(Fx::MaskCrop, "Draw", v, textures(Vec::new()), self.size())
            }
            MASK_CIRCLE => {
                let [cx, cy, radius, feathering] = c.circle;
                let v = vec![
                    val("center", f32s(&[cx / 100.0, cy / 100.0])),
                    val("uv_scale", f32s(&[w / min, h / min])),
                    val("inv", i32b(i32::from(c.circle_invert))),
                    val("circle_radius", f32s(&[radius / 100.0])),
                    val("feathering", f32s(&[feathering / 100.0])),
                ];
                pass(Fx::MaskCircle, "Draw", v, textures(Vec::new()), self.size())
            }
            MASK_SOURCE | MASK_IMAGE => {
                // Source introuvable : pas de masque ; image illisible :
                // masque vide.
                let alpha = match (&io.mask, c.mask_type) {
                    (Some(t), _) => t.clone(),
                    (None, MASK_SOURCE) => return filtered,
                    (None, _) => FxTex::Nodes { width: 1, height: 1, nodes: Vec::new() },
                };
                let v = vec![
                    val("inv", i32b(i32::from(c.mask_invert))),
                    val("rgba_weights", f32s(&c.mask_weights)),
                    val("multiplier", f32s(&[c.mask_multiplier])),
                ];
                pass(Fx::MaskSource, "Draw", v, textures(vec![("alpha_source".into(), alpha, false)]), self.size())
            }
            _ => filtered,
        }
    }
}

/// `composite_blur_video_render` : taille de sortie (celle de la cible),
/// dessins et textures gardées à rendre d'abord. `None` : la cible est
/// vide (`obs_source_skip_video_filter`). Sans algorithme (réglage absent),
/// rien n'est dessiné, comme le module.
pub(crate) fn render(st: &mut State, s: &Data, size: (u32, u32), io: &Io) -> Option<Rendered> {
    use crate::scripting_lua::gfx::{EFFECT_DEFAULT, FILTER_INPUT, base_effect, fx_key};
    let (w, h) = size;
    if w == 0 || h == 0 {
        return None;
    }
    let mut s = s.clone();
    defaults(&mut s);
    let c = Settings::of(&s);
    if c.algo == ALGO_GAUSSIAN {
        st.update_gaussian(&c);
    }
    let mut c = c;
    if c.origin_unset() {
        c.center = [w as f32 / 2.0, h as f32 / 2.0];
    }
    // `get_input_source` : la cible sans alpha prémultiplié, gardée.
    let base = base_effect(EFFECT_DEFAULT)?;
    let ti = base.techniques.iter().position(|t| t.name == "DrawAlphaDivide")?;
    let input_nodes: Vec<Node> = (0..base.techniques[ti].passes.len())
        .map(|pass| {
            Node::Effect(Box::new(obs_video::EffectNode {
                effect: base.clone(),
                key: fx_key(EFFECT_DEFAULT),
                technique: ti,
                pass,
                values: Vec::new(),
                textures: vec![("image".into(), FxTex::Tex(FILTER_INPUT), true)],
                xf: obs_scene::Affine2::IDENTITY,
                width: w as f32,
                height: h as f32,
                flip: 0,
                blend: NO_BLEND,
                srgb: true,
                view_proj: None,
            }))
        })
        .collect();
    let mut captures: Vec<Capture> = Vec::new();
    let mut nodes = Vec::new();
    if matches!(c.algo, ALGO_GAUSSIAN | ALGO_BOX | ALGO_DUAL_KAWASE | ALGO_PIXELATE | ALGO_TEMPORAL) {
        captures.push((io.input, size, input_nodes, Depth::Unorm8));
        let ctx = Ctx {
            c: &c,
            w,
            h,
            input: Img { tex: FxTex::Tex(io.input), size },
            background: io.background.clone(),
            vector: io.vector.clone(),
            captures: Default::default(),
            scratch: std::cell::Cell::new(io.scratch),
        };
        let out = match c.algo {
            ALGO_GAUSSIAN => ctx.gaussian(st),
            ALGO_BOX => ctx.boxed(),
            ALGO_DUAL_KAWASE => Some(ctx.dual_kawase(ctx.input.clone(), c.kawase_passes)),
            ALGO_PIXELATE => Some(ctx.pixelate(st)),
            _ => ctx.temporal(io),
        };
        // Rien de rendu (type sans passe) : sortie vide.
        let out = out.unwrap_or(Img { tex: FxTex::Nodes { width: w, height: h, nodes: Vec::new() }, size });
        let out = if c.mask_type != MASK_NONE { ctx.mask(out, io) } else { out };
        captures.extend(ctx.captures.take());
        nodes = draw(
            Fx::Output,
            "Draw",
            Vec::new(),
            vec![("output_image".into(), out.tex, false)],
            size,
            OUTPUT_BLEND,
            true,
        );
    }
    Some(Rendered { size, nodes, captures })
}

/// `add_source_to_list` : chaque nom inséré avant le premier qui ne le
/// précède pas (`strcmp`), sources puis scènes.
fn sorted_sources(sources: &[(String, bool)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (name, _) in sources {
        let idx = out.iter().position(|n| name.as_bytes() <= n.as_bytes()).unwrap_or(out.len());
        out.insert(idx, name.clone());
    }
    out
}

/// Liste modifiable des sources et scènes, `none` en tête (valeur vide).
pub(crate) fn source_list(p: &mut Properties, key: &str, desc: &str, none: &str, sources: &[(String, bool)]) {
    if let Some(l) = p.add_list(key, desc, ComboType::Editable, ComboFormat::String) {
        for n in sorted_sources(sources) {
            l.list_add_string(&n, &n);
        }
        l.list_insert(0, Some(none), ListValue::String(Some("".into())));
    }
}

/// `setting_visibility` : visible et actif.
pub(crate) fn vis(props: &mut Properties, name: &str, on: bool) {
    if let Some(p) = props.get_mut(name) {
        p.set_enabled(on);
        p.set_visible(on);
    }
}

pub(crate) fn float(
    p: &mut Properties,
    key: &str,
    desc: &str,
    (min, max, step): (f64, f64, f64),
    suffix: Option<&str>,
) {
    if let Some(f) = p.add_float_slider(key, desc, min, max, step) {
        f.float_set_suffix(suffix);
    }
}

const LABEL_RADIUS: &str = "Rayon du flou";

/// Types de flou proposés par chaque algorithme (`set_*_blur_types`).
fn blur_types(props: &mut Properties, list: &[(&str, i64)]) {
    if let Some(p) = props.get_mut("blur_type") {
        p.list_clear();
        for (name, v) in list {
            p.list_add_int(name, *v);
        }
    }
}

const TYPES_GAUSSIAN: [(&str, i64); 5] = [
    ("Zone", TYPE_AREA),
    ("Directionnel", TYPE_DIRECTIONAL),
    ("Zoom", TYPE_ZOOM),
    ("Mouvement", TYPE_MOTION),
    ("Vectoriel", TYPE_VECTOR),
];
const TYPES_BOX: [(&str, i64); 4] =
    [("Zone", TYPE_AREA), ("Directionnel", TYPE_DIRECTIONAL), ("Zoom", TYPE_ZOOM), ("Tilt-shift", TYPE_TILTSHIFT)];

/// `set_blur_radius_settings`
fn radius_settings(props: &mut Properties, name: &str, min: f64, max: f64, step: f64) {
    if let Some(p) = props.get_mut("radius") {
        p.set_description(Some(name));
        p.float_set_limits(min, max, step);
    }
}

/// `settings_blur_area`, `_directional`, `_zoom`, `_tilt_shift`,
/// `_vector` : (rayon, angle, centre, tilt-shift, vectoriel).
fn type_visibility(props: &mut Properties, radius: bool, shown: [bool; 4]) {
    vis(props, "radius", radius);
    vis(props, "angle", shown[0]);
    vis(props, "center_coordinate", shown[1]);
    vis(props, "background", true);
    vis(props, "tilt_shift_bounds", shown[2]);
    vis(props, "vector_group", shown[3]);
}

fn settings_blur_area(props: &mut Properties, s: &Data) -> bool {
    type_visibility(props, s.get_int("blur_algorithm") != ALGO_DUAL_KAWASE, [false; 4]);
    true
}

/// `setting_blur_types_modified`
fn blur_type_modified(props: &mut Properties, s: &Data) -> bool {
    match s.get_int("blur_type") {
        TYPE_AREA => return settings_blur_area(props, s),
        TYPE_DIRECTIONAL | TYPE_MOTION => type_visibility(props, true, [true, false, false, false]),
        TYPE_ZOOM => type_visibility(props, true, [false, true, false, false]),
        TYPE_TILTSHIFT => type_visibility(props, true, [false, false, true, false]),
        TYPE_VECTOR => type_visibility(props, false, [false, false, false, true]),
        _ => {}
    }
    true
}

/// `setting_pixelate_animate_modified`
fn pixelate_animate_modified(props: &mut Properties, s: &Data) -> bool {
    if s.get_int("pixelate_type") == PIXELATE_VORONOI {
        let animate = s.get_bool("pixelate_animate");
        vis(props, "pixelate_time", !animate);
        vis(props, "pixelate_animation_speed", animate);
    } else {
        vis(props, "pixelate_animate", false);
        vis(props, "pixelate_time", false);
        vis(props, "pixelate_animation_speed", false);
    }
    true
}

const PIXELATE_KEYS: [&str; 8] = [
    "pixelate_type",
    "pixelate_smoothing_pct",
    "pixelate_rotation",
    "pixelate_origin_x",
    "pixelate_origin_y",
    "pixelate_animate",
    "pixelate_time",
    "pixelate_animation_speed",
];

/// `setting_blur_algorithm_modified`
fn blur_algorithm_modified(props: &mut Properties, s: &mut Data) -> bool {
    let algo = s.get_int("blur_algorithm");
    // (rayon, quantité et seuil temporels, passes, passes Kawase, type)
    let shown = match algo {
        ALGO_GAUSSIAN => [true, false, false, false, true],
        ALGO_BOX => [true, false, true, false, true],
        ALGO_DUAL_KAWASE => [false, false, false, true, false],
        ALGO_PIXELATE => [true, false, false, false, false],
        ALGO_TEMPORAL => [false, true, false, false, false],
        _ => return true,
    };
    vis(props, "radius", shown[0]);
    vis(props, "temporal_current_weight", shown[1]);
    vis(props, "temporal_clear_threshold", shown[1]);
    vis(props, "passes", shown[2]);
    vis(props, "kawase_passes", shown[3]);
    vis(props, "blur_type", shown[4]);
    for k in PIXELATE_KEYS {
        vis(props, k, algo == ALGO_PIXELATE);
    }
    match algo {
        ALGO_GAUSSIAN => {
            radius_settings(props, LABEL_RADIUS, 0.0, 80.01, 0.1);
            blur_types(props, &TYPES_GAUSSIAN);
        }
        ALGO_BOX => {
            radius_settings(props, LABEL_RADIUS, 0.0, 100.01, 0.1);
            blur_types(props, &TYPES_BOX);
        }
        ALGO_DUAL_KAWASE => {
            blur_types(props, &[("Zone", TYPE_AREA)]);
            s.set_int("blur_type", TYPE_AREA);
            settings_blur_area(props, s);
        }
        ALGO_PIXELATE => {
            radius_settings(props, "Taille des pixels", 1.0, 1024.01, 0.1);
            blur_types(props, &[("Zone", TYPE_AREA)]);
            s.set_int("blur_type", TYPE_AREA);
            settings_blur_area(props, s);
            pixelate_animate_modified(props, s);
        }
        _ => {}
    }
    true
}

/// `setting_effect_mask_modified`
fn effect_mask_modified(props: &mut Properties, s: &Data) -> bool {
    let t = s.get_int("effect_mask");
    vis(props, "effect_mask_crop", t == MASK_CROP);
    vis(props, "effect_mask_source", t == MASK_SOURCE || t == MASK_IMAGE);
    vis(props, "effect_mask_circle", t == MASK_CIRCLE);
    vis(props, "effect_mask_rect", t == MASK_RECT);
    if t == MASK_SOURCE || t == MASK_IMAGE {
        vis(props, "effect_mask_source_file", t == MASK_IMAGE);
        vis(props, "effect_mask_source_source", t == MASK_SOURCE);
        let d = if t == MASK_SOURCE { "Paramètres du masque source" } else { "Paramètres du masque image" };
        if let Some(p) = props.get_mut("effect_mask_source") {
            p.set_description(Some(d));
        }
    }
    true
}

/// `setting_effect_mask_source_filter_modified`
fn mask_source_filter_modified(props: &mut Properties, s: &Data) -> bool {
    let sliders = s.get_int("effect_mask_source_filter_list") == MASK_FILTER_SLIDERS;
    for k in [
        "effect_mask_source_filter_red",
        "effect_mask_source_filter_green",
        "effect_mask_source_filter_blue",
        "effect_mask_source_filter_alpha",
    ] {
        vis(props, k, sliders);
    }
    true
}

/// `composite_blur_properties` ; `sources` : sources puis scènes
/// (`obs_enum_sources`, `obs_enum_scenes`).
pub fn properties(sources: &[(String, bool)]) -> Properties {
    let mut props = Properties::new();
    if let Some(l) = props.add_list("blur_algorithm", "Algorithme de flou", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Gaussien", ALGO_GAUSSIAN),
            ("Boîte", ALGO_BOX),
            ("Dual Kawase", ALGO_DUAL_KAWASE),
            ("Pixellisation", ALGO_PIXELATE),
            ("Temporel", ALGO_TEMPORAL),
        ] {
            l.list_add_int(n, v);
        }
        l.set_modified_callback(|p, _, s| blur_algorithm_modified(p, s));
    }
    if let Some(l) = props.add_list("blur_type", "Type de flou", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Zone", TYPE_AREA),
            ("Directionnel", TYPE_DIRECTIONAL),
            ("Zoom", TYPE_ZOOM),
            ("Mouvement", TYPE_MOTION),
            ("Tilt-shift", TYPE_TILTSHIFT),
        ] {
            l.list_add_int(n, v);
        }
        l.set_modified_callback(|p, _, s| blur_type_modified(p, s));
    }
    if let Some(l) = props.add_list("pixelate_type", "Type de pixellisation", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Carré", PIXELATE_SQUARE),
            ("Hexagonal", PIXELATE_HEXAGONAL),
            ("Cercle", PIXELATE_CIRCLE),
            ("Triangle", PIXELATE_TRIANGLE),
            ("Voronoï/Worley", PIXELATE_VORONOI),
            ("Rhomboïde", PIXELATE_RHOMBOID),
            ("Triakis", PIXELATE_TRIAKIS),
        ] {
            l.list_add_int(n, v);
        }
        l.set_modified_callback(|p, _, s| pixelate_animate_modified(p, s));
    }
    float(&mut props, "radius", LABEL_RADIUS, (0.0, 80.1, 0.1), Some("px"));
    let mut vector = Properties::new();
    source_list(&mut vector, "vector_source", "Source de la carte vectorielle", "", sources);
    if let Some(l) = vector.add_list("vector_blur_channel", "Canal", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Canal rouge", 0),
            ("Canal vert", 1),
            ("Canal bleu", 2),
            ("Canal alpha", 3),
            ("Luminance", CHANNEL_LUMINANCE),
            ("Saturation", CHANNEL_SATURATION),
        ] {
            l.list_add_int(n, v);
        }
    }
    if let Some(l) = vector.add_list("vector_gradient_type", "Type de gradient", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Sobel", GRADIENT_SOBEL);
        l.list_add_int("Limite centrale", GRADIENT_CENTRAL_LIMIT_DIFF);
        l.list_add_int("Avant", GRADIENT_FORWARD_DIFF);
    }
    float(&mut vector, "vector_blur_amount", "Quantité", (-100.0, 100.0, 0.1), Some("%"));
    float(&mut vector, "vector_blur_smoothing", "Lissage du masque", (0.0, 1000.0, 0.1), None);
    props.add_group("vector_group", "Propriétés du flou vectoriel", GroupType::Normal, vector);
    float(&mut props, "temporal_current_weight", "Quantité", (0.0, 1.0, 0.01), None);
    float(&mut props, "temporal_clear_threshold", "Seuil d'effacement", (0.0, 100.0, 0.1), Some("%"));
    float(&mut props, "pixelate_smoothing_pct", "Lissage", (0.0, 100.0, 0.1), Some("%"));
    float(&mut props, "pixelate_origin_x", "Origine x", (-6000.0, 6000.0, 0.1), Some("px"));
    float(&mut props, "pixelate_origin_y", "Origine y", (-6000.0, 6000.0, 0.1), Some("px"));
    float(&mut props, "pixelate_rotation", "Rotation", (-360.0, 360.0, 0.1), Some("°"));
    if let Some(b) = props.add_bool("pixelate_animate", "Animer") {
        b.set_modified_callback(|p, _, s| pixelate_animate_modified(p, s));
    }
    if let Some(f) = props.add_float("pixelate_time", "Temps actuel", 0.0, 1_000_000.0, 0.01) {
        f.float_set_suffix(Some("s"));
    }
    float(&mut props, "pixelate_animation_speed", "Vitesse d'animation", (0.0, 1000.0, 0.1), None);
    props.add_int_slider("passes", "Passes", 1, 5, 1);
    float(&mut props, "kawase_passes", LABEL_RADIUS, (0.0, 1025.0, 0.01), Some("px"));
    float(&mut props, "angle", "Angle", (-360.0, 360.1, 0.1), Some("°"));
    let mut center = Properties::new();
    float(&mut center, "center_x", "x", (-3840.0, 7680.0, 1.0), Some("px"));
    float(&mut center, "center_y", "y", (-2160.0, 4320.0, 1.0), Some("px"));
    float(&mut center, "inactive_radius", "Rayon inactif", (0.0, 2500.0, 1.0), Some("px"));
    props.add_group("center_coordinate", "Centre du zoom", GroupType::Normal, center);
    let mut tilt = Properties::new();
    float(&mut tilt, "tilt_shift_center", "Position", (0.0, 1.0, 0.01), None);
    float(&mut tilt, "tilt_shift_angle", "Angle", (-180.0, 181.0, 0.1), Some("°"));
    float(&mut tilt, "tilt_shift_width", "Épaisseur", (0.0, 1.01, 0.01), None);
    props.add_group("tilt_shift_bounds", "Mise au point du tilt-shift", GroupType::Normal, tilt);
    source_list(&mut props, "background", "Source d'arrière-plan pour la composition", "Aucune", sources);
    if let Some(l) = props.add_list("effect_mask", "Masque de l'effet", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Aucun", MASK_NONE),
            ("Rognage", MASK_CROP),
            ("Source", MASK_SOURCE),
            ("Image", MASK_IMAGE),
            ("Rectangle", MASK_RECT),
            ("Cercle", MASK_CIRCLE),
        ] {
            l.list_add_int(n, v);
        }
        l.set_modified_callback(|p, _, s| effect_mask_modified(p, s));
    }
    const INVERT: &str = "Inverser le masque ?";
    let mut circle = Properties::new();
    float(&mut circle, "effect_mask_circle_center_x", "Centre X (%)", (-500.01, 600.01, 0.01), None);
    float(&mut circle, "effect_mask_circle_center_y", "Centre Y (%)", (-500.01, 600.01, 0.01), None);
    float(&mut circle, "effect_mask_circle_radius", "Rayon (%)", (0.0, 500.01, 0.01), None);
    float(&mut circle, "effect_mask_circle_feathering", "Adoucissement (%)", (0.0, 100.01, 0.01), None);
    circle.add_bool("effect_mask_circle_invert", INVERT);
    props.add_group("effect_mask_circle", "Paramètres du masque circulaire", GroupType::Normal, circle);
    let mut rect = Properties::new();
    float(&mut rect, "effect_mask_rect_center_x", "Centre X (%)", (-500.01, 600.01, 0.01), None);
    float(&mut rect, "effect_mask_rect_center_y", "Centre Y (%)", (-500.01, 600.01, 0.01), None);
    float(&mut rect, "effect_mask_rect_width", "Largeur (%)", (0.0, 500.01, 0.01), None);
    float(&mut rect, "effect_mask_rect_height", "Hauteur (%)", (0.0, 500.01, 0.01), None);
    float(&mut rect, "effect_mask_rect_corner_radius", "Rayon des coins (%)", (0.0, 100.01, 0.01), None);
    float(&mut rect, "effect_mask_rect_feathering", "Adoucissement (%)", (0.0, 100.01, 0.01), None);
    rect.add_bool("effect_mask_rect_invert", INVERT);
    props.add_group("effect_mask_rect", "Paramètres du masque rectangulaire", GroupType::Normal, rect);
    let mut source = Properties::new();
    source.add_path(
        "effect_mask_source_file",
        "Fichier image",
        PathType::File,
        Some("Textures (*.bmp *.tga *.png *.jpeg *.jpg *.gif);;"),
        None,
    );
    source_list(&mut source, "effect_mask_source_source", "Source", "Aucune", sources);
    if let Some(l) =
        source.add_list("effect_mask_source_filter_list", "Masquer avec", ComboType::List, ComboFormat::Int)
    {
        for (n, v) in [
            ("Canal alpha", MASK_FILTER_ALPHA),
            ("Niveau de gris", MASK_FILTER_GRAYSCALE),
            ("Luminosité", MASK_FILTER_LUMINOSITY),
            ("Curseurs RVBA manuels", MASK_FILTER_SLIDERS),
        ] {
            l.list_add_int(n, v);
        }
        l.set_modified_callback(|p, _, s| mask_source_filter_modified(p, s));
    }
    for (k, d) in [
        ("effect_mask_source_filter_red", "Rouge"),
        ("effect_mask_source_filter_green", "Vert"),
        ("effect_mask_source_filter_blue", "Bleu"),
        ("effect_mask_source_filter_alpha", "Alpha"),
        ("effect_mask_source_filter_multiplier", "Multiplicateur"),
    ] {
        float(&mut source, k, d, (-100.01, 100.01, 0.01), None);
    }
    source.add_bool("effect_mask_source_invert", INVERT);
    props.add_group("effect_mask_source", "Paramètres du masque source", GroupType::Normal, source);
    let mut crop = Properties::new();
    for (k, d) in [
        ("effect_mask_crop_top", "Haut (%)"),
        ("effect_mask_crop_bottom", "Bas (%)"),
        ("effect_mask_crop_left", "Gauche (%)"),
        ("effect_mask_crop_right", "Droite (%)"),
    ] {
        float(&mut crop, k, d, (0.0, 100.01, 0.01), None);
    }
    float(&mut crop, "effect_mask_crop_corner_radius", "Rayon des coins (%)", (0.0, 50.01, 0.01), None);
    float(&mut crop, "effect_mask_crop_feathering", "Adoucissement (%)", (0.0, 100.01, 0.01), None);
    crop.add_bool("effect_mask_crop_invert", INVERT);
    props.add_group("effect_mask_crop", "Paramètres du masque de rognage", GroupType::Normal, crop);
    props.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    props
}

impl App {
    /// `composite_blur_video_tick` : tant que l'origine de la pixellisation
    /// n'est pas posée, elle et le centre du zoom le sont au milieu de la
    /// cible (écrits dans les réglages du filtre, comme le module).
    pub(crate) fn composite_blur_tick(&mut self) {
        let (Ok(l), Some(v)) = (&self.loaded, self.video.as_ref()) else { return };
        let mut todo = Vec::new();
        for s in l.sources.iter().chain(l.globals.iter().map(|(_, g)| g)) {
            for f in s.filters.iter().filter(|f| f.id == ID) {
                let mut st = f.settings.clone();
                defaults(&mut st);
                if Settings::of(&st).origin_unset()
                    && let Some((w, h)) = v.base_size(&f.uuid).filter(|s| s.0 > 0 && s.1 > 0)
                {
                    todo.push((s.uuid.clone(), f.uuid.clone(), w, h));
                }
            }
        }
        let Some(doc) = self.doc.as_mut() else { return };
        let mut changed = false;
        for (parent, filter, w, h) in todo {
            changed |= doc.edit_source_quiet(&parent, |s| {
                if let Some(f) = s.filters.iter_mut().find(|f| f.uuid == filter) {
                    let (x, y) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
                    f.settings.set_double("pixelate_origin_x", x);
                    f.settings.set_double("pixelate_origin_y", y);
                    f.settings.set_double("center_x", x);
                    f.settings.set_double("center_y", y);
                }
            });
        }
        if changed {
            self.refresh();
        }
    }

    /// `composite_blur_enable_hotkey` / `_disable_hotkey` :
    /// `obs_source_set_enabled` du filtre (rien s'il l'est déjà).
    pub(crate) fn composite_blur_hotkey(&mut self, filter: &str, on: bool) -> bool {
        let Ok(l) = &self.loaded else { return false };
        let Some(parent) = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .find(|s| s.filters.iter().any(|f| f.uuid == filter && f.id == ID && f.enabled != on))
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
