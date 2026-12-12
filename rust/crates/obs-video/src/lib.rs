//! Moteur vidéo : composition des scènes sur le GPU comme libobs
//! (`obs-scene.c` : `scene_video_render`, `render_item`,
//! `render_item_texture`), avec ses effets portés en WGSL (`shaders.wgsl`),
//! sa table `obs_blend_mode_params` et son chemin sRGB linéaire.
//!
//! L'application décrit une image par un arbre de [`Node`] dont les
//! transformations sont déjà calculées (`update_item_transform`) ; un
//! [`Node::Layer`] est le `gs_texrender` d'un élément (rognage, filtre de
//! mise à l'échelle, mode de mélange, scène imbriquée) : son contenu est
//! d'abord rendu dans une texture intermédiaire, puis dessinée avec l'effet
//! de mise à l'échelle choisi.

pub mod effect;
pub mod fx;
mod nv12;
#[cfg(windows)]
mod share;
#[cfg(windows)]
pub use share::SharedFrame;

pub use fx::{EffectNode, FxTex};

use obs_scene::{Affine2, BlendType, ScaleFilter};
use std::collections::HashMap;

pub use wgpu;

/// Identifiant d'une texture de source.
pub type TexId = u64;

/// Format des cibles et des textures : RGBA 8 bits, lues et écrites en
/// sRGB linéarisé (`gs_set_linear_srgb`), ou brutes (`OBS_BLEND_METHOD_SRGB_OFF`).
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const FORMAT_SRGB: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Textures en espace étendu (`GS_RGBA16F`).
const FORMAT_F16: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Textures de calcul (`GS_RG32F`) : deux flottants 32 bits.
const FORMAT_F32: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

/// Format d'une texture ou d'une cible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Depth {
    /// RGBA 8 bits, vue sRGB ou brute.
    #[default]
    Unorm8,
    /// `GS_RGBA16F` : valeurs linéaires, au-delà de 1 comprises.
    F16,
    /// `GS_RG32F` : rouge et vert en flottants 32 bits (coordonnées,
    /// distances), sans mélange.
    F32,
}

impl Depth {
    /// `true` : `GS_RGBA16F`, `false` : RGBA 8 bits.
    pub fn of(hdr: bool) -> Self {
        if hdr { Self::F16 } else { Self::Unorm8 }
    }

    /// Format de la cible (vue sRGB ou brute pour le RGBA 8 bits).
    pub(crate) fn format(self, srgb: bool) -> wgpu::TextureFormat {
        match self {
            Self::F16 => FORMAT_F16,
            Self::F32 => FORMAT_F32,
            Self::Unorm8 if srgb => FORMAT_SRGB,
            Self::Unorm8 => FORMAT,
        }
    }

    /// Mélange de la cible : les flottants 32 bits n'en ont pas
    /// (`gs_enable_blending(false)` des filtres qui les écrivent).
    pub(crate) fn blend(self, b: Blend) -> Option<wgpu::BlendState> {
        if self == Self::F32 { None } else { Some(blend_state(b)) }
    }
}

/// Une texture : vues sRGB et brute.
pub struct Texture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub raw_view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub depth: Depth,
}

impl Texture {
    fn new(device: &wgpu::Device, width: u32, height: u32, label: &str) -> Self {
        Self::with_format(device, width, height, label, Depth::Unorm8)
    }

    fn with_format(device: &wgpu::Device, width: u32, height: u32, label: &str, depth: Depth) -> Self {
        if depth != Depth::Unorm8 {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: depth.format(false),
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let raw_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            return Self { texture, view, raw_view, width: width.max(1), height: height.max(1), depth };
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[FORMAT_SRGB],
        });
        let view =
            texture.create_view(&wgpu::TextureViewDescriptor { format: Some(FORMAT_SRGB), ..Default::default() });
        let raw_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self { texture, view, raw_view, width: width.max(1), height: height.max(1), depth: Depth::Unorm8 }
    }

    fn view(&self, srgb: bool) -> &wgpu::TextureView {
        if srgb { &self.view } else { &self.raw_view }
    }
}

/// État de mélange d'un dessin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blend {
    /// `gs_reset_blend_state` (dessin direct d'une source dans sa scène) :
    /// SRCALPHA, INVSRCALPHA / ONE, INVSRCALPHA.
    Straight,
    /// Texture prémultipliée (`image_source_render`, textures de rendu) :
    /// ONE, INVSRCALPHA.
    Premultiplied,
    /// Texture d'un élément (`obs_blend_mode_params`).
    Item(BlendType),
    /// Curseur monochrome de `cursor_draw` : INVDSTCOLOR, INVSRCALPHA /
    /// ONE, INVSRCALPHA (inverse ce qui est dessous).
    InvDstColor,
    /// `gs_blend_function_separate` et `gs_blend_op` d'un script ou d'un
    /// filtre (codes de `gs_blend_type` et `gs_blend_op_type`), ou
    /// mélange coupé (`gs_enable_blending(false)`).
    Funcs { enabled: bool, src_c: u8, dst_c: u8, src_a: u8, dst_a: u8, op: u8 },
}

/// Effet du dessin d'une texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shader {
    Solid,
    Draw,
    Bicubic,
    Lanczos,
    Area,
    AreaUpscale,
    Lowres,
    /// `fade_transition.effect` : Fade (sRGB non linéaire) et FadeSingle.
    Fade,
    FadeSingle,
    /// `slide_transition.effect`
    Slide,
    /// `swipe_transition.effect`
    Swipe,
    /// `fade_to_color_transition.effect`
    FadeToColor,
    /// `luma_wipe_transition.effect`
    LumaWipe,
    /// `stinger_matte_transition.effect` (technique StingerMatte).
    StingerMatte,
    /// `crop_filter.effect` avec bord transparent.
    DrawBorder,
    BicubicUndistort,
    LanczosUndistort,
    /// Filtres d'obs-filters.
    ColorMatrix,
    ColorKey,
    ColorKeyV1,
    ChromaKey,
    ChromaKeyV1,
    LumaKey,
    LumaKeyV1,
    Sharpen,
    Mask,
    Lut3d,
    Lut1d,
    /// `DrawTonemap` (Reinhard) d'une texture en espace étendu.
    Tonemap,
    /// `sdr_on_hdr_filter.effect`
    SdrOnHdr,
    /// `hdr_tonemap_filter.effect`
    HdrTonemap,
    /// `opaque.effect` : Draw / DrawMultiply (alpha à 1).
    Opaque,
    /// `opaque.effect` : DrawMultiplyTonemap.
    OpaqueTonemap,
    /// `format_conversion.effect` : techniques « _Reverse » vers une
    /// texture étendue.
    Yuv,
    /// Effet compilé (`Node::Effect`).
    Effect,
}

impl Shader {
    fn entry(self) -> &'static str {
        match self {
            Shader::Solid => "fs_solid",
            Shader::Effect => "main",
            Shader::Draw => "fs_draw",
            Shader::Bicubic => "fs_bicubic",
            Shader::Lanczos => "fs_lanczos",
            Shader::Area => "fs_area",
            Shader::AreaUpscale => "fs_area_upscale",
            Shader::Lowres => "fs_lowres",
            Shader::Fade => "fs_fade",
            Shader::FadeSingle => "fs_fade_single",
            Shader::Slide => "fs_slide",
            Shader::Swipe => "fs_swipe",
            Shader::FadeToColor => "fs_fade_to_color",
            Shader::LumaWipe => "fs_luma_wipe",
            Shader::StingerMatte => "fs_stinger_matte",
            Shader::DrawBorder => "fs_draw_border",
            Shader::BicubicUndistort => "fs_bicubic_undistort",
            Shader::LanczosUndistort => "fs_lanczos_undistort",
            Shader::ColorMatrix => "fs_color_matrix",
            Shader::ColorKey => "fs_color_key",
            Shader::ColorKeyV1 => "fs_color_key_v1",
            Shader::ChromaKey => "fs_chroma_key",
            Shader::ChromaKeyV1 => "fs_chroma_key_v1",
            Shader::LumaKey => "fs_luma_key",
            Shader::LumaKeyV1 => "fs_luma_key_v1",
            Shader::Sharpen => "fs_sharpen",
            Shader::Mask => "fs_mask",
            Shader::Lut3d => "fs_lut3d",
            Shader::Lut1d => "fs_lut1d",
            Shader::Tonemap => "fs_tonemap",
            Shader::SdrOnHdr => "fs_sdr_on_hdr",
            Shader::HdrTonemap => "fs_hdr_tonemap",
            Shader::Opaque => "fs_opaque",
            Shader::OpaqueTonemap => "fs_opaque_tonemap",
            Shader::Yuv => "fs_yuv",
        }
    }
}

/// Fonction de transfert d'une technique « _Reverse ».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YuvTransfer {
    /// Valeurs écrites telles quelles (`NV12_Reverse`, `Y800_Limited`…).
    None,
    /// `srgb_nonlinear_to_linear` (`P010_SRGB_Reverse`).
    Srgb,
    /// `st2084_to_linear_eetf` puis `rec2020_to_rec709` (`*_PQ_Reverse`).
    Pq,
    /// `hlg_to_linear` puis `rec2020_to_rec709` (`*_HLG_Reverse`).
    Hlg,
}

/// Taille des échantillons d'une image YUV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YuvDepth {
    /// Un octet.
    Eight,
    /// 16 bits, les 10 utiles en haut, ramenés à 10 (`PSP010_*_Reverse`).
    P010,
    /// 16 bits, les 10 utiles en bas (`PSI010_*_Reverse`, × 65535 / 1023).
    I010,
}

/// Technique de luminance seule (`Y800_Limited`, `Y800_Full`) ou YUV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YuvKind {
    Yuv,
    Y800Limited,
    Y800Full,
}

/// Image YUV à convertir sur le GPU (`update_async_texrender`) : plan Y de
/// `width × height`, Cb/Cr entrelacés de `chroma_width × chroma_height`.
#[derive(Clone, Copy, Debug)]
pub struct YuvFrame<'a> {
    pub width: u32,
    pub height: u32,
    /// Un octet par échantillon, ou deux (16 bits petit-boutistes).
    pub luma: &'a [u8],
    pub chroma: &'a [u8],
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub depth: YuvDepth,
    pub kind: YuvKind,
    pub transfer: YuvTransfer,
    /// `color_matrix` (lignes de 4), `color_range_min`, `color_range_max`.
    pub matrix: [f32; 16],
    pub range_min: [f32; 3],
    pub range_max: [f32; 3],
    /// Retournée de haut en bas.
    pub flip: bool,
    pub maximum_over_sdr_white_nits: f32,
    pub hlg_exponent: f32,
    pub hdr_lw: f32,
    pub hdr_lmax: f32,
}

/// Plans d'une image YUV sur le GPU.
struct YuvPlanes {
    luma: wgpu::Texture,
    luma_view: wgpu::TextureView,
    chroma: wgpu::Texture,
    chroma_view: wgpu::TextureView,
}

/// Un élément de l'image, en coordonnées de la cible où il est dessiné.
#[derive(Clone, Debug)]
pub enum Node {
    /// `solid.effect` (source couleur) : `color` en RGBA linéaire.
    Solid { xf: Affine2, width: f32, height: f32, color: [f32; 4], blend: Blend, srgb: bool },
    /// Texture d'une source dessinée sur `[0, width] × [0, height]`.
    Texture { xf: Affine2, width: f32, height: f32, tex: TexId, blend: Blend, srgb: bool, point: bool },
    /// Texture d'une capture (cible en sRGB, ONE / INVSRCALPHA) : couleurs ×
    /// `multiplier`, puis Reinhard si `tonemap` ; `opaque` : alpha à 1
    /// (`opaque.effect` de la capture DXGI), sinon gardé (`default.effect`
    /// de WGC).
    Opaque { xf: Affine2, width: f32, height: f32, tex: TexId, multiplier: f32, tonemap: bool, opaque: bool },
    /// `gs_texrender` d'un élément.
    Layer(Box<Layer>),
    /// Transition en cours (`obs_transition_video_render2`).
    Transition(Box<Transition>),
    /// Filtre vidéo (`obs_source_process_filter_begin` / `_end`).
    Filter(Box<Filter>),
    /// Dessin avec un effet compilé (scripts, filtres de shaders).
    Effect(Box<fx::EffectNode>),
}

/// Effet de base d'un filtre de mise à l'échelle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleKind {
    Bilinear,
    Point,
    Bicubic,
    Lanczos,
    Area,
    AreaUpscale,
    Lowres,
}

/// Effet d'un filtre vidéo d'obs-filters.
#[derive(Clone, Debug, PartialEq)]
pub enum FilterFx {
    /// `crop_filter.effect` (rognage, défilement) : coordonnées
    /// `uv * mul + add`, bord transparent ou répété (`GS_ADDRESS_WRAP`).
    Crop { mul: [f32; 2], add: [f32; 2], repeat: bool },
    /// Mise à l'échelle : effet de base, `undistort_factor` éventuel.
    Scale { kind: ScaleKind, undistort: Option<f32> },
    /// `color_correction_filter.effect` : gamma, puis la matrice d'OBS
    /// (lignes x, y, z, t).
    ColorMatrix { gamma: f32, matrix: [[f32; 4]; 4] },
    /// `color_key_filter_v2.effect` / `color_key_filter.effect` (`v1` :
    /// `color` multiplie le pixel, sortie en alpha droit).
    ColorKey {
        v1: bool,
        color: [f32; 4],
        opacity: f32,
        contrast: f32,
        brightness: f32,
        gamma: f32,
        key: [f32; 4],
        similarity: f32,
        smoothness: f32,
    },
    /// `chroma_key_filter_v2.effect` / `chroma_key_filter.effect`.
    ChromaKey {
        v1: bool,
        color: [f32; 4],
        opacity: f32,
        contrast: f32,
        brightness: f32,
        gamma: f32,
        chroma: [f32; 2],
        pixel_size: [f32; 2],
        similarity: f32,
        smoothness: f32,
        spill: f32,
    },
    /// `luma_key_filter_v2.effect` / `luma_key_filter.effect`.
    LumaKey { v1: bool, max: f32, min: f32, max_smooth: f32, min_smooth: f32 },
    /// `sharpness.effect`
    Sharpen { sharpness: f32, width: f32, height: f32 },
    /// `mask_*_filter.effect`, `blend_*_filter.effect` : image (alpha droit,
    /// lue en sRGB), mode 0 à 4 (alpha, couleur, addition, multiplication,
    /// soustraction).
    Mask { image: TexId, mode: u32, color: [f32; 4], mul: [f32; 2], add: [f32; 2] },
    /// `color_grade_filter.effect` : LUT 3D (`mode` 0 à 3 : LUT3D,
    /// LUTAlpha3D, LUTAmount3D, LUTDomain3D).
    Lut3d { lut: TexId, mode: u32, amount: f32, scale: [f32; 3], offset: [f32; 3], min: [f32; 3], max: [f32; 3] },
    /// LUT1D
    Lut1d { lut: TexId, amount: f32, scale: [f32; 3], offset: [f32; 3], min: [f32; 3], max: [f32; 3] },
    /// `sdr_on_hdr_filter.effect` : GammaSrgb (`power` ignoré) ou
    /// GammaPower.
    SdrOnHdr { multiplier: f32, power: f32, gamma_power: bool },
    /// `hdr_tonemap_filter.effect` : `mode` 0 Reinhard, 1 MaxRGB, 2
    /// MaxRGBSDR.
    HdrTonemap { mode: u32, multiplier: f32, input_nits: f32, output_nits: f32 },
}

/// Un filtre : sa cible est rendue dans une texture `in_width × in_height`
/// vidée (`filter_texrender`), puis dessinée sur `width × height` avec
/// l'effet (`gs_draw_sprite`).
#[derive(Clone, Debug)]
pub struct Filter {
    /// Pixels du quadrilatère → cible.
    pub xf: Affine2,
    pub width: u32,
    pub height: u32,
    pub in_width: u32,
    pub in_height: u32,
    /// Contenu de la cible, en pixels de la texture.
    pub input: Vec<Node>,
    pub fx: FilterFx,
    /// `OBS_SOURCE_SRGB` : lu et écrit en sRGB linéarisé.
    pub srgb: bool,
    /// ONE, INVSRCALPHA ; sinon le mélange courant (alpha droit).
    pub premultiplied: bool,
    /// Texture d'entrée en `GS_RGBA16F` (cible en espace étendu).
    pub hdr_in: bool,
    /// Sortie passée par `DrawTonemap` (espace étendu dessiné en sRGB).
    pub tonemap: bool,
}

/// Effet d'une transition d'obs-transitions, avec son temps `t` (0 à 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransitionFx {
    /// `fade_callback`
    Fade { t: f32 },
    /// `slide_callback` : `dir` de `slide_update`.
    Slide { dir: (f32, f32), t: f32 },
    /// `swipe_callback`
    Swipe { dir: (f32, f32), swipe_in: bool, t: f32 },
    /// `fade_to_color_callback` : couleur `0xAABBGGRR`, point de bascule
    /// entre 0 et 1.
    FadeToColor { color: u32, switch_point: f32, t: f32 },
    /// `luma_wipe_callback` : image de balayage (niveaux de gris).
    LumaWipe { image: TexId, invert: bool, softness: f32, t: f32 },
    /// `stinger_matte_render` : A et B mêlés par la luminance du cache de
    /// piste (`Transition::matte`), inversée ou non.
    StingerMatte { invert: bool },
}

/// `cubic_ease_in_out` (easings.h)
pub fn cubic_ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let temp = 2.0 * t - 2.0;
        (t - 1.0) * temp * temp + 1.0
    }
}

/// `smoothstep` de transition-fade-to-color.c
pub fn smoothstep(min: f32, max: f32, x: f32) -> f32 {
    let x = ((x - min) / (max - min)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Une transition entre deux sources : chacune est rendue dans une
/// texture `width × height` vidée (`render_child`), puis l'effet les
/// combine en ONE, INVSRCALPHA.
#[derive(Clone, Debug)]
pub struct Transition {
    /// Pixels de la transition → cible.
    pub xf: Affine2,
    /// `get_cx`, `get_cy`
    pub width: u32,
    pub height: u32,
    /// Contenu de A et de B (matrice de la transition comprise) ; `None`
    /// quand la source manque.
    pub a: Option<Vec<Node>>,
    pub b: Option<Vec<Node>>,
    /// Cache de piste du stinger (`matte_tex`), rendu à la taille de la
    /// transition sur un fond vidé.
    pub matte: Option<Vec<Node>>,
    pub fx: TransitionFx,
}

/// Texture intermédiaire d'un élément, puis son dessin
/// (`render_item_texture`).
#[derive(Clone, Debug)]
pub struct Layer {
    /// `draw_transform` de l'élément : pixels de la texture → cible.
    pub xf: Affine2,
    /// Taille de la texture (source rognée).
    pub width: u32,
    pub height: u32,
    /// Contenu, en pixels de la texture.
    pub children: Vec<Node>,
    pub scale: ScaleFilter,
    /// `output_scale` de l'élément.
    pub output_scale: (f32, f32),
    pub blend: BlendType,
    /// `blend_method` différent de `OBS_BLEND_METHOD_SRGB_OFF`.
    pub srgb: bool,
}

/// `close_float(.., 1.0f, EPSILON)`
fn close_to_one(v: f32) -> bool {
    (v - 1.0).abs() <= 1e-4
}

/// Effet et échantillonnage de `render_item_texture`.
fn layer_shader(l: &Layer) -> (Shader, bool) {
    let (sx, sy) = l.output_scale;
    match l.scale {
        ScaleFilter::Disable => (Shader::Draw, false),
        ScaleFilter::Point => (Shader::Draw, true),
        _ if close_to_one(sx) && close_to_one(sy) => (Shader::Draw, false),
        _ if sx < 0.5 || sy < 0.5 => (Shader::Lowres, false),
        ScaleFilter::Bicubic => (Shader::Bicubic, false),
        ScaleFilter::Lanczos => (Shader::Lanczos, false),
        ScaleFilter::Area if sx >= 1.0 && sy >= 1.0 => (Shader::AreaUpscale, false),
        ScaleFilter::Area => (Shader::Area, false),
        // Bilinéaire : l'effet par défaut.
        _ => (Shader::Draw, false),
    }
}

fn blend_state(b: Blend) -> wgpu::BlendState {
    use wgpu::{BlendComponent as C, BlendFactor as F, BlendOperation as O};
    let comp = |src, dst, op| C { src_factor: src, dst_factor: dst, operation: op };
    match b {
        Blend::Funcs { enabled: false, .. } => wgpu::BlendState::REPLACE,
        Blend::Funcs { src_c, dst_c, src_a, dst_a, op, .. } => {
            // `gs_blend_type` : ZERO, ONE, SRCCOLOR, INVSRCCOLOR, SRCALPHA,
            // INVSRCALPHA, DSTCOLOR, INVDSTCOLOR, DSTALPHA, INVDSTALPHA,
            // SRCALPHASAT.
            let f = |c: u8| match c {
                0 => F::Zero,
                1 => F::One,
                2 => F::Src,
                3 => F::OneMinusSrc,
                4 => F::SrcAlpha,
                5 => F::OneMinusSrcAlpha,
                6 => F::Dst,
                7 => F::OneMinusDst,
                8 => F::DstAlpha,
                9 => F::OneMinusDstAlpha,
                _ => F::SrcAlphaSaturated,
            };
            let o = match op {
                1 => O::Subtract,
                2 => O::ReverseSubtract,
                3 => O::Min,
                4 => O::Max,
                _ => O::Add,
            };
            // `Min` / `Max` : facteurs ONE imposés par wgpu (ignorés par D3D).
            let (sc, dc, sa, da) = if matches!(o, O::Min | O::Max) {
                (F::One, F::One, F::One, F::One)
            } else {
                (f(src_c), f(dst_c), f(src_a), f(dst_a))
            };
            wgpu::BlendState { color: comp(sc, dc, o), alpha: comp(sa, da, o) }
        }
        Blend::Straight => wgpu::BlendState {
            color: comp(F::SrcAlpha, F::OneMinusSrcAlpha, O::Add),
            alpha: comp(F::One, F::OneMinusSrcAlpha, O::Add),
        },
        Blend::Premultiplied | Blend::Item(BlendType::Normal) => wgpu::BlendState {
            color: comp(F::One, F::OneMinusSrcAlpha, O::Add),
            alpha: comp(F::One, F::OneMinusSrcAlpha, O::Add),
        },
        Blend::InvDstColor => wgpu::BlendState {
            color: comp(F::OneMinusDst, F::OneMinusSrcAlpha, O::Add),
            alpha: comp(F::One, F::OneMinusSrcAlpha, O::Add),
        },
        Blend::Item(t) => {
            // `obs_blend_mode_params` : src_color, src_alpha, dst_color,
            // dst_alpha, op.
            let (sc, sa, dc, da, op) = match t {
                BlendType::Normal => unreachable!(),
                BlendType::Additive => (F::One, F::One, F::One, F::One, O::Add),
                BlendType::Subtract => (F::One, F::One, F::One, F::One, O::ReverseSubtract),
                BlendType::Screen => (F::One, F::One, F::OneMinusSrc, F::OneMinusSrcAlpha, O::Add),
                BlendType::Multiply => (F::Dst, F::DstAlpha, F::OneMinusSrcAlpha, F::OneMinusSrcAlpha, O::Add),
                BlendType::Lighten => (F::One, F::One, F::One, F::One, O::Max),
                BlendType::Darken => (F::One, F::One, F::One, F::One, O::Min),
            };
            wgpu::BlendState { color: comp(sc, dc, op), alpha: comp(sa, da, op) }
        }
    }
}

/// Données d'un dessin (`struct U` de `shaders.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Uniforms {
    m: [f32; 4],
    t: [f32; 4],
    size: [f32; 4],
    color: [f32; 4],
    inv: [f32; 4],
    uv: [f32; 4],
    /// Paramètres des transitions et des filtres.
    p: [f32; 4],
    q: [[f32; 4]; 6],
}

impl Uniforms {
    fn bytes(&self) -> Vec<u8> {
        [self.m, self.t, self.size, self.color, self.inv, self.uv, self.p]
            .iter()
            .chain(self.q.iter())
            .flatten()
            .flat_map(|f| f.to_le_bytes())
            .collect()
    }
}

const UNIFORM_STRIDE: u64 = 256;

/// Source d'un dessin.
#[derive(Clone, Copy)]
enum Src {
    None,
    Tex(TexId),
    Layer(usize),
    /// LUT (texture flottante 1D ou 3D).
    Lut(TexId),
}

/// Échantillonnage.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Samp {
    Linear,
    Point,
    Repeat,
}

struct DrawCmd {
    shader: Shader,
    blend: Blend,
    srgb: bool,
    samp: Samp,
    src: Src,
    uniform: usize,
    /// Textures lues en sRGB (`gs_effect_set_texture_srgb`) ; sinon
    /// brutes. Par défaut, comme la cible.
    tex_srgb: bool,
    /// Deuxième texture (B d'une transition, image d'un masque) et image
    /// de luma (ou LUT 1D) ; LUT 3D.
    src_b: Src,
    src_l: Src,
    src_v: Src,
    /// Deuxième texture lue en sRGB (`gs_effect_set_texture_srgb`).
    b_srgb: bool,
}

/// Texture d'une LUT : vue 1D (2D d'une ligne) ou 3D.
struct LutTex {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    is_3d: bool,
}

/// Une passe : une cible, ses dessins dans l'ordre.
struct Pass {
    /// `None` : la cible finale ; sinon une texture intermédiaire.
    target: Option<usize>,
    srgb: bool,
    depth: Depth,
    clear: bool,
    draws: Vec<DrawCmd>,
}

/// Le moteur : périphérique, pipelines, textures des sources.
pub struct Engine {
    /// Textures partagées avec l'encodeur (`None` : pas encore essayé).
    /// Premier champ : libéré avant le périphérique de wgpu.
    #[cfg(windows)]
    share: Option<Option<share::Share>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipelines: HashMap<(Shader, Blend, bool, Depth), wgpu::RenderPipeline>,
    linear: wgpu::Sampler,
    point: wgpu::Sampler,
    repeat: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    textures: HashMap<TexId, Texture>,
    luts: HashMap<TexId, LutTex>,
    yuv: HashMap<TexId, YuvPlanes>,
    blank_3d: wgpu::TextureView,
    /// Textures intermédiaires réutilisées d'une image à l'autre.
    pool: Vec<Texture>,
    blank: Texture,
    fx: fx::FxCache,
    /// Conversion des sorties en NV12 (créée au premier usage).
    nv12: Option<nv12::Converter>,
    /// Tampons de relecture rendus par [`Engine::read_finish`], repris
    /// par les relectures suivantes de même taille.
    read_pool: std::sync::Mutex<Vec<wgpu::Buffer>>,
}

impl Engine {
    /// Sur le périphérique de l'interface (egui-wgpu) ou un autre.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("obs-video"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("obs-video"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(3),
                tex_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("obs-video"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let sampler = |filter, address| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("obs-video"),
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let linear = sampler(wgpu::FilterMode::Linear, wgpu::AddressMode::ClampToEdge);
        let point = sampler(wgpu::FilterMode::Nearest, wgpu::AddressMode::ClampToEdge);
        let repeat = sampler(wgpu::FilterMode::Linear, wgpu::AddressMode::Repeat);
        let blank_3d = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("obs-video LUT vide"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let uniforms = Self::uniform_buffer(&device, 64);
        let blank = Texture::new(&device, 1, 1, "obs-video vide");
        Self {
            device,
            queue,
            layout,
            pipeline_layout,
            module,
            pipelines: HashMap::new(),
            linear,
            point,
            repeat,
            uniforms,
            textures: HashMap::new(),
            luts: HashMap::new(),
            yuv: HashMap::new(),
            blank_3d,
            pool: Vec::new(),
            blank,
            fx: Default::default(),
            nv12: None,
            read_pool: std::sync::Mutex::new(Vec::new()),
            #[cfg(windows)]
            share: None,
        }
    }

    /// Fonctions du GPU que le moteur demande quand la carte les a :
    /// `AddressU = Border` des effets d'OBS (bord transparent, sinon
    /// ramené au bord de l'image).
    /// Filtrage des flottants 32 bits (`GS_RG32F` lu par les effets).
    pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
        // NV12 et capacités propres à la carte : rendu dans les textures
        // partagées avec l'encodeur (plans en cible de rendu).
        adapter.features()
            & (wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
                | wgpu::Features::FLOAT32_FILTERABLE
                | wgpu::Features::TEXTURE_FORMAT_NV12
                | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    }

    /// La carte de rendu parmi `adapters` (compatibles avec `surface`) : la
    /// plus puissante (`WGPU_POWER_PREF` sinon), pas la puce intégrée d'un
    /// portable ou d'un processeur à graphique ; sur une même carte, DX12
    /// avant Vulkan puis OpenGL, comme OBS rend en Direct3D sous Windows :
    /// ses textures se partagent avec les encodeurs matériels (sorties sans
    /// relecture).
    pub fn pick_adapter(adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> Option<wgpu::Adapter> {
        let low = wgpu::PowerPreference::from_env() == Some(wgpu::PowerPreference::LowPower);
        adapters
            .iter()
            .enumerate()
            .filter(|(_, a)| surface.is_none_or(|s| a.is_surface_supported(s)))
            .max_by_key(|&(i, a)| {
                let info = a.get_info();
                let kind = match info.device_type {
                    wgpu::DeviceType::DiscreteGpu if !low => 3,
                    wgpu::DeviceType::IntegratedGpu if low => 3,
                    wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu => 2,
                    wgpu::DeviceType::VirtualGpu | wgpu::DeviceType::Other => 1,
                    wgpu::DeviceType::Cpu => 0,
                };
                let api = match info.backend {
                    wgpu::Backend::Dx12 => 3,
                    wgpu::Backend::Vulkan | wgpu::Backend::Metal => 2,
                    _ => 1,
                };
                // Le premier des égaux (ordre de wgpu).
                (kind, api, std::cmp::Reverse(i))
            })
            .map(|(_, a)| a.clone())
    }

    /// Périphérique à part (rendu OpenGL de l'interface, tests).
    pub fn headless() -> Option<Self> {
        Self::headless_on(|_| true)
    }

    /// Périphérique à part sur la meilleure des cartes que `keep` retient
    /// (une carte précise, pour les essais d'un encodeur matériel).
    pub fn headless_on(keep: impl Fn(&wgpu::AdapterInfo) -> bool) -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
        let mut adapters = pollster::block_on(instance.enumerate_adapters(backends));
        adapters.retain(|a| keep(&a.get_info()));
        let adapter = Self::pick_adapter(&adapters, None)?;
        let desc = wgpu::DeviceDescriptor { required_features: Self::wanted_features(&adapter), ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).ok()?;
        Some(Self::new(device, queue))
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    fn uniform_buffer(device: &wgpu::Device, count: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("obs-video uniformes"),
            size: count * UNIFORM_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Une cible de rendu (canevas, aperçu).
    pub fn create_target(&self, width: u32, height: u32) -> Texture {
        Texture::new(&self.device, width, height, "obs-video cible")
    }

    /// Texture d'une source, en RGBA 8 bits (sRGB), déjà prémultipliée si
    /// la source dessine en prémultiplié.
    pub fn upload(&mut self, id: TexId, width: u32, height: u32, rgba: &[u8]) {
        let same =
            self.textures.get(&id).is_some_and(|t| t.width == width && t.height == height && t.depth == Depth::Unorm8);
        if !same {
            self.textures.insert(id, Texture::new(&self.device, width, height, "obs-video source"));
        }
        let Some(t) = self.textures.get(&id) else { return };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &t.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * width), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }

    /// Rend `nodes` dans la texture `id`, utilisable ensuite comme source.
    pub fn render_into(&mut self, id: TexId, width: u32, height: u32, nodes: &[Node]) {
        let t = match self.textures.remove(&id) {
            Some(t) if t.width == width && t.height == height && t.depth == Depth::Unorm8 => t,
            _ => Texture::new(&self.device, width, height, "obs-video canevas"),
        };
        self.render(&t, nodes);
        self.textures.insert(id, t);
    }

    pub fn has_texture(&self, id: TexId) -> bool {
        self.textures.contains_key(&id)
    }

    pub fn texture_size(&self, id: TexId) -> Option<(u32, u32)> {
        self.textures.get(&id).map(|t| (t.width, t.height))
    }

    /// Oublie les textures que `keep` refuse.
    pub fn retain_textures(&mut self, mut keep: impl FnMut(TexId) -> bool) {
        self.textures.retain(|id, _| keep(*id));
        self.luts.retain(|id, _| keep(*id));
        self.yuv.retain(|id, _| keep(*id));
    }

    /// LUT d'une image PNG (`make_clut_texture_png`) : cube `width³` en RGBA
    /// 8 bits, lu en sRGB.
    /// Texture `GS_RGBA16F` (demi-flottants RGBA linéaires, petit-boutistes,
    /// capture d'un écran HDR).
    pub fn upload_f16(&mut self, id: TexId, width: u32, height: u32, bytes: &[u8]) {
        let same =
            self.textures.get(&id).is_some_and(|t| t.width == width && t.height == height && t.depth == Depth::F16);
        if !same {
            self.textures
                .insert(id, Texture::with_format(&self.device, width, height, "obs-video source HDR", Depth::F16));
        }
        let Some(t) = self.textures.get(&id) else { return };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &t.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 8), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }

    pub fn upload_lut_srgb8(&mut self, id: TexId, width: u32, rgba: &[u8]) {
        self.upload_lut(id, (width, width, width), wgpu::TextureFormat::Rgba8UnormSrgb, 4, rgba);
    }

    /// LUT d'un fichier .cube : `width³` (3D) ou `width × 1` (1D) en
    /// demi-flottants RGBA.
    pub fn upload_lut_f16(&mut self, id: TexId, width: u32, is_3d: bool, half: &[u16]) {
        let bytes: Vec<u8> = half.iter().flat_map(|h| h.to_le_bytes()).collect();
        let size = if is_3d { (width, width, width) } else { (width, 1, 1) };
        self.upload_lut(id, size, wgpu::TextureFormat::Rgba16Float, 8, &bytes);
    }

    fn upload_lut(&mut self, id: TexId, size: (u32, u32, u32), format: wgpu::TextureFormat, bpp: u32, data: &[u8]) {
        let is_3d = size.2 > 1 || size.1 > 1;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("obs-video LUT"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: if is_3d { wgpu::TextureDimension::D3 } else { wgpu::TextureDimension::D2 },
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpp * size.0), rows_per_image: Some(size.1) },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.luts.insert(id, LutTex { _texture: texture, view, is_3d });
    }

    /// Rend `nodes` dans la texture de source `id` (`width × height`),
    /// gardée d'une image à l'autre (délai de rendu).
    /// `hdr` : en `GS_RGBA16F` (source en espace étendu).
    pub fn render_to_texture(&mut self, id: TexId, width: u32, height: u32, hdr: bool, nodes: &[Node]) {
        self.render_to_texture_depth(id, width, height, Depth::of(hdr), nodes);
    }

    /// `render_to_texture` dans une texture du format `depth` : en
    /// `Depth::F32` (`GS_RG32F`), demi-flottants RGBA quand la carte ne
    /// sait pas filtrer les flottants 32 bits.
    pub fn render_to_texture_depth(&mut self, id: TexId, width: u32, height: u32, depth: Depth, nodes: &[Node]) {
        let depth = if depth == Depth::F32 && !self.device.features().contains(wgpu::Features::FLOAT32_FILTERABLE) {
            Depth::F16
        } else {
            depth
        };
        let tex = match self.textures.remove(&id) {
            Some(t) if t.width == width.max(1) && t.height == height.max(1) && t.depth == depth => t,
            _ => Texture::with_format(&self.device, width, height, "obs-video image gardée", depth),
        };
        self.render(&tex, nodes);
        self.textures.insert(id, tex);
    }

    /// `render_to_texture` en `GS_RGBA` sans vider la texture d'abord :
    /// `gs_texrender_begin` sans `gs_clear`, les dessins s'ajoutent à son
    /// contenu (une nouvelle texture part transparente).
    pub fn render_onto(&mut self, id: TexId, width: u32, height: u32, nodes: &[Node]) {
        let tex = match self.textures.remove(&id) {
            Some(t) if t.width == width.max(1) && t.height == height.max(1) && t.depth == Depth::Unorm8 => t,
            _ => Texture::with_format(&self.device, width, height, "obs-video image gardée", Depth::Unorm8),
        };
        self.render_with(&tex, nodes, true);
        self.textures.insert(id, tex);
    }

    /// `update_async_texrender` : convertit une image YUV dans la texture
    /// `id`, en `GS_RGBA16F` (`convert_video_format` des formats 10 bits et
    /// des transferts PQ / HLG), gardée jusqu'à la prochaine image.
    pub fn convert_yuv(&mut self, id: TexId, f: &YuvFrame) {
        use wgpu::TextureFormat as F;
        let (w, h) = (f.width.max(1), f.height.max(1));
        let (cw, ch) = (f.chroma_width.max(1), f.chroma_height.max(1));
        let (lf, lb, cf, cb) = match f.depth {
            YuvDepth::Eight => (F::R8Unorm, 1, F::Rg8Unorm, 2),
            YuvDepth::P010 | YuvDepth::I010 => (F::Rg8Unorm, 2, F::Rgba8Unorm, 4),
        };
        if f.luma.len() < (w * h * lb) as usize || (!f.chroma.is_empty() && f.chroma.len() < (cw * ch * cb) as usize) {
            return;
        }
        let fits =
            |t: &wgpu::Texture, w: u32, h: u32, format: F| t.width() == w && t.height() == h && t.format() == format;
        if !self.yuv.get(&id).is_some_and(|p| fits(&p.luma, w, h, lf) && fits(&p.chroma, cw, ch, cf)) {
            let plane = |w: u32, h: u32, format: F| {
                let t = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("obs-video plan YUV"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let v = t.create_view(&wgpu::TextureViewDescriptor::default());
                (t, v)
            };
            let (luma, luma_view) = plane(w, h, lf);
            let (chroma, chroma_view) = plane(cw, ch, cf);
            self.yuv.insert(id, YuvPlanes { luma, luma_view, chroma, chroma_view });
        }
        let p = &self.yuv[&id];
        let write = |t: &wgpu::Texture, data: &[u8], w: u32, h: u32, bpp: u32| {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: t,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &data[..(w * h * bpp) as usize],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * bpp), rows_per_image: Some(h) },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        };
        write(&p.luma, f.luma, w, h, lb);
        if !f.chroma.is_empty() {
            write(&p.chroma, f.chroma, cw, ch, cb);
        }
        let out = match self.textures.remove(&id) {
            Some(t) if t.width == w && t.height == h && t.depth == Depth::F16 => t,
            _ => Texture::with_format(&self.device, w, h, "obs-video image YUV", Depth::F16),
        };
        let m = &f.matrix;
        let transfer = match f.transfer {
            YuvTransfer::None => 0.0,
            YuvTransfer::Srgb => 1.0,
            YuvTransfer::Pq => 2.0,
            YuvTransfer::Hlg => 3.0,
        };
        let u = Uniforms {
            m: [1.0, 0.0, 0.0, 1.0],
            t: [0.0, 0.0, w as f32, h as f32],
            size: [w as f32, h as f32, cw as f32, ch as f32],
            uv: if f.flip { [0.0, 1.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0, 1.0] },
            p: [
                match f.kind {
                    YuvKind::Yuv => 0.0,
                    YuvKind::Y800Limited => 1.0,
                    YuvKind::Y800Full => 2.0,
                },
                0.0,
                0.0,
                0.0,
            ],
            q: [
                [m[0], m[1], m[2], m[3]],
                [m[4], m[5], m[6], m[7]],
                [m[8], m[9], m[10], m[11]],
                [
                    f.range_min[0],
                    f.range_min[1],
                    f.range_min[2],
                    match f.depth {
                        YuvDepth::Eight => 0.0,
                        YuvDepth::P010 => 1.0,
                        YuvDepth::I010 => 2.0,
                    },
                ],
                [f.range_max[0], f.range_max[1], f.range_max[2], transfer],
                [f.maximum_over_sdr_white_nits, f.hlg_exponent, f.hdr_lw, f.hdr_lmax],
            ],
            ..Default::default()
        };
        self.queue.write_buffer(&self.uniforms, 0, &u.bytes());
        self.pipeline(Shader::Yuv, Blend::Premultiplied, false, Depth::F16);
        let p = &self.yuv[&id];
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.uniforms,
                        offset: 0,
                        size: std::num::NonZeroU64::new(std::mem::size_of::<Uniforms>() as u64),
                    }),
                },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&p.luma_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.point) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&p.chroma_view) },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(self.blank.view(false)),
                },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.blank_3d) },
            ],
        });
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("obs-video YUV") });
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("obs-video YUV"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out.view(false),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            rp.set_pipeline(&self.pipelines[&(Shader::Yuv, Blend::Premultiplied, false, Depth::F16)]);
            rp.set_bind_group(0, &group, &[0]);
            rp.draw(0..4, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.textures.insert(id, out);
    }

    fn pipeline(&mut self, shader: Shader, blend: Blend, srgb: bool, depth: Depth) -> &wgpu::RenderPipeline {
        let key = (shader, blend, srgb && depth == Depth::Unorm8, depth);
        if !self.pipelines.contains_key(&key) {
            let p = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(shader.entry()),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.module,
                    entry_point: Some(shader.entry()),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: depth.format(srgb),
                        blend: depth.blend(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
            self.pipelines.insert(key, p);
        }
        &self.pipelines[&key]
    }

    /// Rend `nodes` dans `target`, vidée en noir transparent
    /// (`obs_render_main_texture`).
    pub fn render(&mut self, target: &Texture, nodes: &[Node]) {
        self.render_with(target, nodes, false);
    }

    /// `render` ; `keep` : la cible n'est pas vidée.
    fn render_with(&mut self, target: &Texture, nodes: &[Node], keep: bool) {
        let mut passes: Vec<Pass> = Vec::new();
        let mut uniforms: Vec<Uniforms> = Vec::new();
        let mut layers: Vec<(u32, u32, Depth)> = Vec::new();
        let mut fxd: Vec<fx::FxDraw> = Vec::new();
        record(
            nodes,
            None,
            (target.width, target.height),
            target.depth,
            &mut passes,
            &mut uniforms,
            &mut layers,
            &mut fxd,
        );
        if keep {
            for p in passes.iter_mut().filter(|p| p.target.is_none()) {
                p.clear = false;
            }
        }

        // Textures intermédiaires : une par calque de cette image.
        while self.pool.len() < layers.len() {
            self.pool.push(Texture::new(&self.device, 1, 1, "obs-video calque"));
        }
        for (i, &(w, h, depth)) in layers.iter().enumerate() {
            if self.pool[i].width != w.max(1) || self.pool[i].height != h.max(1) || self.pool[i].depth != depth {
                self.pool[i] = Texture::with_format(&self.device, w, h, "obs-video calque", depth);
            }
        }

        if (uniforms.len() as u64) * UNIFORM_STRIDE > self.uniforms.size() {
            self.uniforms = Self::uniform_buffer(&self.device, (uniforms.len() as u64).next_power_of_two());
        }
        let mut data = vec![0u8; uniforms.len() * UNIFORM_STRIDE as usize];
        for (i, u) in uniforms.iter().enumerate() {
            let b = u.bytes();
            data[i * UNIFORM_STRIDE as usize..][..b.len()].copy_from_slice(&b);
        }
        if !data.is_empty() {
            self.queue.write_buffer(&self.uniforms, 0, &data);
        }

        // Pipelines d'abord (emprunt mutable), puis l'encodage.
        for p in &passes {
            for d in &p.draws {
                if d.shader == Shader::Effect {
                    self.fx_prepare(&fxd[d.uniform], d.blend, d.srgb, p.depth);
                } else {
                    self.pipeline(d.shader, d.blend, d.srgb, p.depth);
                }
            }
        }
        let fx_res: Vec<Option<fx::FxRes>> = fxd.iter().map(|d| self.fx_resources(d)).collect();
        let blank_lut = self.blank.view(false);
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("obs-video") });
        for p in &passes {
            let view = match p.target {
                None => target.view(p.srgb),
                Some(i) => self.pool[i].view(p.srgb),
            };
            let groups: Vec<Option<wgpu::BindGroup>> = p
                .draws
                .iter()
                .map(|d| {
                    let of = |s: Src, srgb: bool| match s {
                        Src::None => self.blank.view(srgb),
                        Src::Tex(id) => self.textures.get(&id).unwrap_or(&self.blank).view(srgb),
                        Src::Layer(i) => self.pool[i].view(srgb),
                        Src::Lut(id) => match self.luts.get(&id) {
                            Some(l) if !l.is_3d => &l.view,
                            _ => blank_lut,
                        },
                    };
                    let vol = match d.src_v {
                        Src::Lut(id) => match self.luts.get(&id) {
                            Some(l) if l.is_3d => &l.view,
                            _ => &self.blank_3d,
                        },
                        _ => &self.blank_3d,
                    };
                    if d.shader == Shader::Effect {
                        let res = fx_res[d.uniform].as_ref()?;
                        return self.fx_bind_group(&fxd[d.uniform], res, &of);
                    }
                    Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &self.layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &self.uniforms,
                                    offset: 0,
                                    size: std::num::NonZeroU64::new(std::mem::size_of::<Uniforms>() as u64),
                                }),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(of(d.src, d.tex_srgb)),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::TextureView(of(d.src_b, d.b_srgb)),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: wgpu::BindingResource::TextureView(of(d.src_l, false)),
                            },
                            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(vol) },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(match d.samp {
                                    Samp::Linear => &self.linear,
                                    Samp::Point => &self.point,
                                    Samp::Repeat => &self.repeat,
                                }),
                            },
                        ],
                    }))
                })
                .collect();
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("obs-video"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if p.clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            for (d, g) in p.draws.iter().zip(&groups) {
                let Some(g) = g else { continue };
                if d.shader == Shader::Effect {
                    if let Some(res) = &fx_res[d.uniform] {
                        self.fx_draw(&mut rp, &fxd[d.uniform], res, g, d.blend, d.srgb, p.depth);
                    }
                    continue;
                }
                rp.set_pipeline(&self.pipelines[&(d.shader, d.blend, d.srgb && p.depth == Depth::Unorm8, p.depth)]);
                rp.set_bind_group(0, g, &[(d.uniform as u64 * UNIFORM_STRIDE) as u32]);
                rp.draw(0..4, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Lance la relecture d'une cible sans attendre le GPU (sorties) :
    /// [`Engine::read_finish`] rend l'image une fois la copie faite.
    pub fn read_start(&self, t: &Texture) -> Readback {
        let row = (4 * t.width).div_ceil(256) * 256;
        let buf = self.read_buffer(u64::from(row * t.height));
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &t.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(t.height),
                },
            },
            wgpu::Extent3d { width: t.width, height: t.height, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        Self::map_readback(buf, t.width, t.height, row, false)
    }

    /// Comme [`Engine::read_start`], l'image convertie en NV12 sur le GPU
    /// (`NV12_Y`, `NV12_UV`) avec les lignes `rows` (`color_vec0..2`) :
    /// [`Engine::read_finish`] rend le plan Y puis le plan UV entrelacé,
    /// `largeur × hauteur × 3 / 2` octets. `None` pour une cible qui n'est
    /// pas en 8 bits ou de taille impaire (relecture RGBA à la place).
    pub fn read_start_nv12(&mut self, t: &Texture, rows: &[[f32; 4]; 3]) -> Option<Readback> {
        if t.depth != Depth::Unorm8 || !t.width.is_multiple_of(2) || !t.height.is_multiple_of(2) {
            return None;
        }
        let row = nv12::aligned(t.width);
        let buf = self.read_buffer(u64::from(row * t.height + row * t.height / 2));
        let conv = self.nv12.get_or_insert_with(|| nv12::Converter::new(&self.device));
        conv.retain_sizes(|k| k == (t.width, t.height));
        conv.convert(&self.device, &self.queue, t, rows, &buf);
        Some(Self::map_readback(buf, t.width, t.height, row, true))
    }

    /// Le périphérique Direct3D 11 de la carte de rendu, partagé avec les
    /// encodeurs matériels (créé à la première demande) ; aucun hors de
    /// DX12 ou sans rendu NV12.
    #[cfg(windows)]
    pub fn shared_device(&mut self) -> Option<windows::Win32::Graphics::Direct3D11::ID3D11Device> {
        if self.share.is_none() {
            let ok = self.device.features().contains(wgpu::Features::TEXTURE_FORMAT_NV12)
                && self.device.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
            let made =
                if ok { share::Share::new(&self.device, &self.queue) } else { Err("NV12 absent du rendu".into()) };
            self.share = Some(made.map_err(|e| log::warn!("sorties sans relecture indisponibles : {e}")).ok());
        }
        self.share.as_ref()?.as_ref().map(|s| s.device.clone())
    }

    /// Comme [`Engine::read_start_nv12`], mais l'image reste sur le GPU
    /// ([`Readback::shared`]) : rien à relire, l'encodeur la copie sur place.
    #[cfg(windows)]
    pub fn read_start_gpu(&mut self, t: &Texture, rows: &[[f32; 4]; 3]) -> Option<Readback> {
        let f = self.gpu_start_nv12(t, rows)?;
        Some(Readback {
            buf: None,
            width: f.width,
            height: f.height,
            row: 0,
            nv12: true,
            shared: Some(std::sync::Arc::new(f)),
            done: Default::default(),
            data: Default::default(),
        })
    }

    /// Conversion NV12 de `t` rendue dans une texture partagée, que
    /// l'encodeur lit sans relecture ([`SharedFrame`]) ; aucune si le
    /// partage n'existe pas ou si toutes les textures sont chez l'encodeur.
    #[cfg(windows)]
    pub fn gpu_start_nv12(&mut self, t: &Texture, rows: &[[f32; 4]; 3]) -> Option<SharedFrame> {
        if t.depth != Depth::Unorm8 || !t.width.is_multiple_of(2) || !t.height.is_multiple_of(2) {
            return None;
        }
        self.shared_device()?;
        let conv = self.nv12.get_or_insert_with(|| nv12::Converter::new(&self.device));
        let share = self.share.as_mut()?.as_mut()?;
        share.render(&self.device, &self.queue, conv, t, rows)
    }

    /// Un tampon de relecture de `size` octets : repris du pool, sinon créé.
    fn read_buffer(&self, size: u64) -> wgpu::Buffer {
        let mut pool = self.read_pool.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = pool.iter().position(|b| b.size() == size) {
            return pool.swap_remove(i);
        }
        drop(pool);
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("obs-video relecture"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }

    fn map_readback(buf: wgpu::Buffer, width: u32, height: u32, row: u32, nv12: bool) -> Readback {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = done.clone();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if r.is_ok() {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
        Readback {
            buf: Some(buf),
            #[cfg(windows)]
            shared: None,
            width,
            height,
            row,
            nv12,
            done,
            data: Default::default(),
        }
    }

    /// L'image d'une relecture lancée, si le GPU l'a copiée (sans
    /// attendre) ; `wait` attend la fin de la copie. RGBA, ou NV12 pour
    /// [`Engine::read_start_nv12`]. L'image est gardée : les copies de la
    /// relecture (sorties qui la partagent) reçoivent la même ; le tampon
    /// du GPU retourne au pool.
    pub fn read_finish(&self, r: &Readback, wait: bool) -> Option<std::sync::Arc<Vec<u8>>> {
        let mut data = r.data.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = data.as_ref() {
            return Some(d.clone());
        }
        let buf = r.buf.as_ref()?;
        let poll = if wait { wgpu::PollType::wait_indefinitely() } else { wgpu::PollType::Poll };
        let _ = self.device.poll(poll);
        if !r.done.swap(false, std::sync::atomic::Ordering::AcqRel) {
            return None;
        }
        let mapped = buf.slice(..).get_mapped_range().ok()?;
        let (w, h, row) = (r.width as usize, r.height as usize, r.row as usize);
        // Rangées : (largeur utile, nombre) de chaque plan.
        let planes: &[(usize, usize)] = if r.nv12 { &[(w, h), (w, h / 2)] } else { &[(4 * w, h)] };
        let total = planes.iter().map(|(b, n)| b * n).sum();
        let mut out = Vec::with_capacity(total);
        let mut at = 0;
        for &(bytes, rows) in planes {
            if bytes == row {
                out.extend_from_slice(&mapped[at..at + bytes * rows]);
            } else {
                for y in 0..rows {
                    out.extend_from_slice(&mapped[at + y * row..][..bytes]);
                }
            }
            at += row * rows;
        }
        drop(mapped);
        buf.unmap();
        let mut pool = self.read_pool.lock().unwrap_or_else(|e| e.into_inner());
        if pool.len() < 16 {
            pool.push(buf.clone());
        }
        let out = std::sync::Arc::new(out);
        *data = Some(out.clone());
        Some(out)
    }

    /// Relit une cible en RGBA 8 bits (valeurs sRGB), pour les sorties et
    /// les tests ; une texture étendue en demi-flottants RGBA.
    pub fn read(&self, t: &Texture) -> Vec<u8> {
        let bpp = if t.depth == Depth::Unorm8 { 4 } else { 8 };
        let row = (bpp * t.width).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("obs-video lecture"),
            size: (row * t.height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &t.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(t.height),
                },
            },
            wgpu::Extent3d { width: t.width, height: t.height, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let Ok(mapped) = slice.get_mapped_range() else { return Vec::new() };
        let mut out = Vec::with_capacity((bpp * t.width * t.height) as usize);
        for y in 0..t.height as usize {
            out.extend_from_slice(&mapped[y * row as usize..][..(bpp * t.width) as usize]);
        }
        out
    }
}

/// Relecture en cours d'une cible ([`Engine::read_start`]).
#[derive(Clone)]
pub struct Readback {
    /// Tampon relu (aucun pour une image restée sur le GPU).
    buf: Option<wgpu::Buffer>,
    /// Image NV12 restée sur le GPU ([`Engine::read_start_gpu`]).
    #[cfg(windows)]
    shared: Option<std::sync::Arc<SharedFrame>>,
    pub width: u32,
    pub height: u32,
    row: u32,
    /// Plans NV12 ([`Engine::read_start_nv12`]) plutôt que RGBA.
    pub nv12: bool,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Image relue, gardée pour les copies de la relecture.
    data: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<Vec<u8>>>>>,
}

impl Readback {
    /// L'image restée sur le GPU ([`Engine::read_start_gpu`]).
    #[cfg(windows)]
    pub fn shared(&self) -> Option<&std::sync::Arc<SharedFrame>> {
        self.shared.as_ref()
    }
}

/// Parcourt l'arbre : les calques sont enregistrés (et rendus) avant la
/// passe qui les dessine.
#[allow(clippy::too_many_arguments)]
fn record(
    nodes: &[Node],
    target: Option<usize>,
    size: (u32, u32),
    depth: Depth,
    passes: &mut Vec<Pass>,
    uniforms: &mut Vec<Uniforms>,
    layers: &mut Vec<(u32, u32, Depth)>,
    fx: &mut Vec<fx::FxDraw>,
) {
    // Calques d'abord.
    let mut layer_index: Vec<Option<usize>> = Vec::with_capacity(nodes.len());
    // Transitions : textures de A, de B et du cache.
    let mut trans_index: Vec<(Src, Src, Src)> = Vec::with_capacity(nodes.len());
    // Effets : textures de chaque paramètre (rendus à part d'abord).
    let mut fx_srcs: Vec<Vec<(String, Src)>> = Vec::with_capacity(nodes.len());
    for n in nodes {
        let mut srcs = Vec::new();
        if let Node::Effect(e) = n {
            for (name, t, _) in &e.textures {
                let s = match t {
                    FxTex::Tex(id) => Src::Tex(*id),
                    FxTex::Nodes { width, height, nodes: children } => {
                        let i = layers.len();
                        layers.push((*width, *height, Depth::Unorm8));
                        record(
                            children,
                            Some(i),
                            ((*width).max(1), (*height).max(1)),
                            Depth::Unorm8,
                            passes,
                            uniforms,
                            layers,
                            fx,
                        );
                        Src::Layer(i)
                    }
                };
                srcs.push((name.clone(), s));
            }
        }
        fx_srcs.push(srcs);
        if let Node::Layer(l) = n {
            let i = layers.len();
            layers.push((l.width, l.height, Depth::Unorm8));
            record(
                &l.children,
                Some(i),
                (l.width.max(1), l.height.max(1)),
                Depth::Unorm8,
                passes,
                uniforms,
                layers,
                fx,
            );
            layer_index.push(Some(i));
            trans_index.push((Src::None, Src::None, Src::None));
        } else if let Node::Filter(f) = n {
            let i = layers.len();
            layers.push((f.in_width, f.in_height, Depth::of(f.hdr_in)));
            let in_size = (f.in_width.max(1), f.in_height.max(1));
            record(&f.input, Some(i), in_size, Depth::of(f.hdr_in), passes, uniforms, layers, fx);
            // Mappage tonal en sortie (`DrawTonemap`) : l'effet est d'abord
            // dessiné tel quel dans une texture étendue de sa taille.
            if f.tonemap {
                let t = layers.len();
                layers.push((f.width, f.height, Depth::F16));
                let d = filter_draw(f, i, &Affine2::IDENTITY, (f.width.max(1), f.height.max(1)), uniforms);
                let mut d = d;
                d.blend = Blend::Premultiplied;
                passes.push(Pass { target: Some(t), srgb: true, depth: Depth::F16, clear: true, draws: vec![d] });
                layer_index.push(Some(t));
            } else {
                layer_index.push(Some(i));
            }
            trans_index.push((Src::None, Src::None, Src::None));
        } else if let Node::Transition(tr) = n {
            let mut child = |c: &Option<Vec<Node>>| match c {
                Some(children) => {
                    let i = layers.len();
                    layers.push((tr.width, tr.height, Depth::Unorm8));
                    record(
                        children,
                        Some(i),
                        (tr.width.max(1), tr.height.max(1)),
                        Depth::Unorm8,
                        passes,
                        uniforms,
                        layers,
                        fx,
                    );
                    Src::Layer(i)
                }
                None => Src::None,
            };
            let a = child(&tr.a);
            let b = child(&tr.b);
            let m = child(&tr.matte);
            layer_index.push(None);
            trans_index.push((a, b, m));
        } else {
            layer_index.push(None);
            trans_index.push((Src::None, Src::None, Src::None));
        }
    }
    let first = passes.len();
    let push = |passes: &mut Vec<Pass>, srgb: bool, d: DrawCmd| {
        let n = passes.len();
        match passes.last_mut() {
            Some(p) if n > first && p.srgb == srgb => p.draws.push(d),
            _ => passes.push(Pass { target, srgb, depth, clear: n == first, draws: vec![d] }),
        }
    };
    let base = |xf: &Affine2, w: f32, h: f32| Uniforms {
        m: [xf.a, xf.b, xf.c, xf.d],
        t: [xf.tx, xf.ty, size.0 as f32, size.1 as f32],
        size: [w, h, 0.0, 0.0],
        uv: [0.0, 0.0, 1.0, 1.0],
        ..Default::default()
    };
    for (((n, li), (ta, tb, tm)), srcs) in nodes.iter().zip(layer_index).zip(trans_index).zip(fx_srcs) {
        match n {
            Node::Effect(e) => {
                fx.push(fx::FxDraw {
                    node: (**e).clone(),
                    srcs,
                    view_proj: e.view_proj.unwrap_or_else(|| fx::view_proj(&e.xf, size)),
                });
                let d = DrawCmd {
                    shader: Shader::Effect,
                    blend: e.blend,
                    srgb: e.srgb,
                    samp: Samp::Linear,
                    src: Src::None,
                    uniform: fx.len() - 1,
                    tex_srgb: e.srgb,
                    src_b: Src::None,
                    src_l: Src::None,
                    src_v: Src::None,
                    b_srgb: false,
                };
                push(passes, e.srgb, d);
            }
            Node::Solid { xf, width, height, color, blend, srgb } => {
                let mut u = base(xf, *width, *height);
                u.color = *color;
                uniforms.push(u);
                let d = DrawCmd {
                    shader: Shader::Solid,
                    blend: *blend,
                    srgb: *srgb,
                    samp: Samp::Linear,
                    src: Src::None,
                    uniform: uniforms.len() - 1,
                    tex_srgb: *srgb,
                    src_b: Src::None,
                    src_l: Src::None,
                    src_v: Src::None,
                    b_srgb: false,
                };
                push(passes, *srgb, d);
            }
            Node::Texture { xf, width, height, tex, blend, srgb, point } => {
                uniforms.push(base(xf, *width, *height));
                let d = DrawCmd {
                    shader: Shader::Draw,
                    blend: *blend,
                    srgb: *srgb,
                    samp: if *point { Samp::Point } else { Samp::Linear },
                    src: Src::Tex(*tex),
                    uniform: uniforms.len() - 1,
                    tex_srgb: *srgb,
                    src_b: Src::None,
                    src_l: Src::None,
                    src_v: Src::None,
                    b_srgb: false,
                };
                push(passes, *srgb, d);
            }
            Node::Opaque { xf, width, height, tex, multiplier, tonemap, opaque } => {
                let mut u = base(xf, *width, *height);
                u.p[0] = *multiplier;
                u.p[1] = if *opaque { 1.0 } else { 0.0 };
                uniforms.push(u);
                // Mélange coupé : alpha 1 en ONE, INVSRCALPHA écrase la cible.
                let d = DrawCmd {
                    shader: if *tonemap { Shader::OpaqueTonemap } else { Shader::Opaque },
                    blend: Blend::Premultiplied,
                    srgb: true,
                    samp: Samp::Linear,
                    src: Src::Tex(*tex),
                    uniform: uniforms.len() - 1,
                    tex_srgb: true,
                    src_b: Src::None,
                    src_l: Src::None,
                    src_v: Src::None,
                    b_srgb: false,
                };
                push(passes, true, d);
            }
            Node::Layer(l) => {
                let i = li.unwrap_or_default();
                let (shader, point) = layer_shader(l);
                let (w, h) = (l.width.max(1) as f32, l.height.max(1) as f32);
                let mut u = base(&l.xf, w, h);
                u.size[2] = w;
                u.size[3] = h;
                u.inv = [1.0 / w, 1.0 / h, 0.0, 0.0];
                uniforms.push(u);
                let d = DrawCmd {
                    shader,
                    blend: Blend::Item(l.blend),
                    srgb: l.srgb,
                    samp: if point { Samp::Point } else { Samp::Linear },
                    src: Src::Layer(i),
                    uniform: uniforms.len() - 1,
                    tex_srgb: l.srgb,
                    src_b: Src::None,
                    src_l: Src::None,
                    src_v: Src::None,
                    b_srgb: false,
                };
                push(passes, l.srgb, d);
            }
            Node::Transition(tr) => {
                if tr.width == 0 || tr.height == 0 {
                    continue;
                }
                let mut u = base(&tr.xf, tr.width as f32, tr.height as f32);
                // (effet, textures en sRGB, cible en sRGB, A, B, luma)
                let (shader, tex_srgb, srgb, a, b, l) = match tr.fx {
                    TransitionFx::Fade { t } => match (tr.a.is_some(), tr.b.is_some()) {
                        (true, true) => {
                            u.p[0] = t;
                            (Shader::Fade, false, true, ta, tb, Src::None)
                        }
                        (true, false) => {
                            u.p[0] = 1.0 - t;
                            (Shader::FadeSingle, true, true, ta, Src::None, Src::None)
                        }
                        (false, true) => {
                            u.p[0] = t;
                            (Shader::FadeSingle, true, true, tb, Src::None, Src::None)
                        }
                        (false, false) => continue,
                    },
                    TransitionFx::Slide { dir, t } => {
                        let t = cubic_ease_in_out(t);
                        u.p = [dir.0 * t, dir.1 * t, dir.0 * (1.0 - t), dir.1 * (1.0 - t)];
                        (Shader::Slide, true, true, ta, tb, Src::None)
                    }
                    TransitionFx::Swipe { dir, swipe_in, t } => {
                        let d = if swipe_in { (-dir.0, -dir.1) } else { dir };
                        let t = cubic_ease_in_out(t);
                        let k = if swipe_in { 1.0 - t } else { t };
                        u.p = [d.0 * k, d.1 * k, 0.0, 0.0];
                        let (a, b) = if swipe_in { (tb, ta) } else { (ta, tb) };
                        (Shader::Swipe, true, true, a, b, Src::None)
                    }
                    TransitionFx::FadeToColor { color, switch_point, t } => {
                        let sa = smoothstep(0.0, switch_point, t);
                        let sb = smoothstep(switch_point, 1.0, t);
                        u.p[0] = if t < switch_point { sa } else { 1.0 - sb };
                        // `vec4_from_rgba` : valeurs sRGB telles quelles, cible
                        // brute (fondu non linéaire de l'espace sRGB).
                        let c = color | 0xFF00_0000;
                        u.color = [0, 8, 16, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0);
                        let tex = if t < switch_point { ta } else { tb };
                        (Shader::FadeToColor, false, false, tex, Src::None, Src::None)
                    }
                    TransitionFx::LumaWipe { image, invert, softness, t } => {
                        u.p = [t, if invert { 1.0 } else { 0.0 }, softness, 0.0];
                        (Shader::LumaWipe, true, true, ta, tb, Src::Tex(image))
                    }
                    TransitionFx::StingerMatte { invert } => {
                        // Espace sRGB : fondu non linéaire (`a_tex`, `b_tex`
                        // lus tels quels), puis linéarisé.
                        u.p[0] = if invert { 1.0 } else { 0.0 };
                        (Shader::StingerMatte, false, true, ta, tb, tm)
                    }
                };
                uniforms.push(u);
                let d = DrawCmd {
                    shader,
                    blend: Blend::Premultiplied,
                    srgb,
                    samp: Samp::Linear,
                    src: a,
                    uniform: uniforms.len() - 1,
                    tex_srgb,
                    src_b: b,
                    src_l: l,
                    src_v: Src::None,
                    b_srgb: tex_srgb,
                };
                push(passes, srgb, d);
            }
            Node::Filter(f) => {
                let i = li.unwrap_or_default();
                if f.width == 0 || f.height == 0 {
                    continue;
                }
                let d = if f.tonemap {
                    // `DrawTonemap` de la texture étendue de l'effet.
                    let (w, h) = (f.width as f32, f.height as f32);
                    let mut u = base(&f.xf, w, h);
                    u.size[2] = w;
                    u.size[3] = h;
                    u.inv = [1.0 / w, 1.0 / h, 0.0, 0.0];
                    uniforms.push(u);
                    DrawCmd {
                        shader: Shader::Tonemap,
                        blend: if f.premultiplied { Blend::Premultiplied } else { Blend::Straight },
                        srgb: f.srgb,
                        samp: Samp::Linear,
                        src: Src::Layer(i),
                        uniform: uniforms.len() - 1,
                        tex_srgb: false,
                        src_b: Src::None,
                        src_l: Src::None,
                        src_v: Src::None,
                        b_srgb: false,
                    }
                } else {
                    filter_draw(f, i, &f.xf, size, uniforms)
                };
                push(passes, f.srgb, d);
            }
        }
    }
    // Cible vide : vidée quand même.
    if passes.len() == first {
        passes.push(Pass { target, srgb: true, depth, clear: true, draws: Vec::new() });
    }
}

/// `gs_image_file` en `GS_IMAGE_ALPHA_PREMULTIPLY_SRGB` : couleur
/// linéarisée, multipliée par l'alpha, puis remise en sRGB.
pub fn premultiply_srgb(rgba: &mut [u8]) {
    let to_linear: Vec<f32> = (0..256)
        .map(|i| {
            let u = i as f32 / 255.0;
            if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) }
        })
        .collect();
    let to_srgb = |u: f32| -> u8 {
        let s = if u <= 0.0031308 { 12.92 * u } else { 1.055 * u.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    };
    for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
        let af = px[3] as f32 / 255.0;
        for c in &mut px[..3] {
            *c = to_srgb(to_linear[*c as usize] * af);
        }
    }
}

/// `gs_premultiply_xyza_loop` : alpha appliqué aux valeurs sRGB telles
/// quelles.
pub fn premultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
        let af = px[3] as f32 / 255.0;
        for c in &mut px[..3] {
            *c = (*c as f32 / 255.0 * af * 255.0 + 0.5) as u8;
        }
    }
}

/// `vec4_from_rgba_srgb` : couleur `0xAABBGGRR` d'OBS en RGBA linéaire.
pub fn color_srgb(c: u32) -> [f32; 4] {
    let ch = |s: u32| -> f32 {
        let u = ((c >> s) & 0xFF) as f32 / 255.0;
        if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) }
    };
    [ch(0), ch(8), ch(16), ((c >> 24) & 0xFF) as f32 / 255.0]
}

/// Dessin de l'effet d'un filtre depuis sa texture d'entrée (calque `i`).
fn filter_draw(f: &Filter, i: usize, xf: &Affine2, target: (u32, u32), uniforms: &mut Vec<Uniforms>) -> DrawCmd {
    let (iw, ih) = (f.in_width.max(1) as f32, f.in_height.max(1) as f32);
    let mut u = Uniforms {
        m: [xf.a, xf.b, xf.c, xf.d],
        t: [xf.tx, xf.ty, target.0 as f32, target.1 as f32],
        size: [f.width as f32, f.height as f32, 0.0, 0.0],
        uv: [0.0, 0.0, 1.0, 1.0],
        ..Default::default()
    };
    u.size[2] = iw;
    u.size[3] = ih;
    u.inv = [1.0 / iw, 1.0 / ih, 0.0, 0.0];
    let mut samp = Samp::Linear;
    let (mut src_b, mut src_l, mut src_v) = (Src::None, Src::None, Src::None);
    let shader = match &f.fx {
        FilterFx::Crop { mul, add, repeat } => {
            u.uv = [add[0], add[1], add[0] + mul[0], add[1] + mul[1]];
            if *repeat {
                samp = Samp::Repeat;
                Shader::Draw
            } else {
                Shader::DrawBorder
            }
        }
        FilterFx::Scale { kind, undistort } => {
            if let Some(k) = undistort {
                u.p[0] = *k;
            }
            match (kind, undistort) {
                (ScaleKind::Bicubic, Some(_)) => Shader::BicubicUndistort,
                (ScaleKind::Lanczos, Some(_)) => Shader::LanczosUndistort,
                (ScaleKind::Bicubic, None) => Shader::Bicubic,
                (ScaleKind::Lanczos, None) => Shader::Lanczos,
                (ScaleKind::Area, _) => Shader::Area,
                (ScaleKind::AreaUpscale, _) => Shader::AreaUpscale,
                (ScaleKind::Lowres, _) => Shader::Lowres,
                (ScaleKind::Point, _) => {
                    samp = Samp::Point;
                    Shader::Draw
                }
                (ScaleKind::Bilinear, _) => Shader::Draw,
            }
        }
        FilterFx::ColorMatrix { gamma, matrix } => {
            u.p[0] = *gamma;
            u.q[..4].copy_from_slice(matrix);
            Shader::ColorMatrix
        }
        FilterFx::ColorKey { v1, color, opacity, contrast, brightness, gamma, key, similarity, smoothness } => {
            u.p = [*opacity, *contrast, *brightness, *gamma];
            u.color = *color;
            u.q[0] = [*similarity, *smoothness, 0.0, 0.0];
            u.q[1] = *key;
            if *v1 { Shader::ColorKeyV1 } else { Shader::ColorKey }
        }
        FilterFx::ChromaKey {
            v1,
            color,
            opacity,
            contrast,
            brightness,
            gamma,
            chroma,
            pixel_size,
            similarity,
            smoothness,
            spill,
        } => {
            u.p = [*opacity, *contrast, *brightness, *gamma];
            u.color = *color;
            u.q[0] = [*similarity, *smoothness, *spill, 0.0];
            u.q[2] = [chroma[0], chroma[1], pixel_size[0], pixel_size[1]];
            if *v1 { Shader::ChromaKeyV1 } else { Shader::ChromaKey }
        }
        FilterFx::LumaKey { v1, max, min, max_smooth, min_smooth } => {
            u.p = [*max, *min, *max_smooth, *min_smooth];
            if *v1 { Shader::LumaKeyV1 } else { Shader::LumaKey }
        }
        FilterFx::Sharpen { sharpness, width, height } => {
            u.p = [*sharpness, *width, *height, 0.0];
            Shader::Sharpen
        }
        FilterFx::Mask { image, mode, color, mul, add } => {
            u.p[0] = *mode as f32;
            u.color = *color;
            u.q[0] = [mul[0], mul[1], add[0], add[1]];
            src_b = Src::Tex(*image);
            Shader::Mask
        }
        FilterFx::Lut3d { lut, mode, amount, scale, offset, min, max } => {
            u.p = [*amount, *mode as f32, 0.0, 0.0];
            let v3 = |v: &[f32; 3]| [v[0], v[1], v[2], 0.0];
            u.q[0] = v3(scale);
            u.q[1] = v3(offset);
            u.q[2] = v3(min);
            u.q[3] = v3(max);
            src_v = Src::Lut(*lut);
            Shader::Lut3d
        }
        FilterFx::SdrOnHdr { multiplier, power, gamma_power } => {
            u.p = [*multiplier, *power, if *gamma_power { 1.0 } else { 0.0 }, 0.0];
            Shader::SdrOnHdr
        }
        FilterFx::HdrTonemap { mode, multiplier, input_nits, output_nits } => {
            u.p = [*multiplier, *input_nits, *output_nits, *mode as f32];
            Shader::HdrTonemap
        }
        FilterFx::Lut1d { lut, amount, scale, offset, min, max } => {
            u.p[0] = *amount;
            let v3 = |v: &[f32; 3]| [v[0], v[1], v[2], 0.0];
            u.q[0] = v3(scale);
            u.q[1] = v3(offset);
            u.q[2] = v3(min);
            u.q[3] = v3(max);
            src_l = Src::Lut(*lut);
            Shader::Lut1d
        }
    };
    uniforms.push(u);
    DrawCmd {
        shader,
        blend: if f.premultiplied { Blend::Premultiplied } else { Blend::Straight },
        srgb: f.srgb,
        samp,
        src: Src::Layer(i),
        uniform: uniforms.len() - 1,
        tex_srgb: f.srgb,
        src_b,
        src_l,
        src_v,
        // `gs_effect_set_texture_srgb` de l'image d'un masque.
        b_srgb: true,
    }
}

#[cfg(test)]
mod tests;
