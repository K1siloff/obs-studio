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

use obs_scene::{Affine2, BlendType, ScaleFilter};
use std::collections::HashMap;

pub use wgpu;

/// Identifiant d'une texture de source.
pub type TexId = u64;

/// Format des cibles et des textures : RGBA 8 bits, lues et écrites en
/// sRGB linéarisé (`gs_set_linear_srgb`), ou brutes (`OBS_BLEND_METHOD_SRGB_OFF`).
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const FORMAT_SRGB: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Une texture : vues sRGB et brute.
pub struct Texture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub raw_view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
}

impl Texture {
    fn new(device: &wgpu::Device, width: u32, height: u32, label: &str) -> Self {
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
        Self { texture, view, raw_view, width: width.max(1), height: height.max(1) }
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
}

impl Shader {
    fn entry(self) -> &'static str {
        match self {
            Shader::Solid => "fs_solid",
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
        }
    }
}

/// Un élément de l'image, en coordonnées de la cible où il est dessiné.
#[derive(Clone, Debug)]
pub enum Node {
    /// `solid.effect` (source couleur) : `color` en RGBA linéaire.
    Solid { xf: Affine2, width: f32, height: f32, color: [f32; 4], blend: Blend, srgb: bool },
    /// Texture d'une source dessinée sur `[0, width] × [0, height]`.
    Texture { xf: Affine2, width: f32, height: f32, tex: TexId, blend: Blend, srgb: bool, point: bool },
    /// `gs_texrender` d'un élément.
    Layer(Box<Layer>),
    /// Transition en cours (`obs_transition_video_render2`).
    Transition(Box<Transition>),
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
        Blend::Straight => wgpu::BlendState {
            color: comp(F::SrcAlpha, F::OneMinusSrcAlpha, O::Add),
            alpha: comp(F::One, F::OneMinusSrcAlpha, O::Add),
        },
        Blend::Premultiplied | Blend::Item(BlendType::Normal) => wgpu::BlendState {
            color: comp(F::One, F::OneMinusSrcAlpha, O::Add),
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
    /// Paramètres des transitions.
    p: [f32; 4],
}

impl Uniforms {
    fn bytes(&self) -> Vec<u8> {
        [self.m, self.t, self.size, self.color, self.inv, self.uv, self.p]
            .iter()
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
}

struct DrawCmd {
    shader: Shader,
    blend: Blend,
    srgb: bool,
    point: bool,
    src: Src,
    uniform: usize,
    /// Textures lues en sRGB (`gs_effect_set_texture_srgb`) ; sinon
    /// brutes. Par défaut, comme la cible.
    tex_srgb: bool,
    /// Deuxième texture (B d'une transition) et image de luma.
    src_b: Src,
    src_l: Src,
}

/// Une passe : une cible, ses dessins dans l'ordre.
struct Pass {
    /// `None` : la cible finale ; sinon une texture intermédiaire.
    target: Option<usize>,
    srgb: bool,
    clear: bool,
    draws: Vec<DrawCmd>,
}

/// Le moteur : périphérique, pipelines, textures des sources.
pub struct Engine {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipelines: HashMap<(Shader, Blend, bool), wgpu::RenderPipeline>,
    linear: wgpu::Sampler,
    point: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    textures: HashMap<TexId, Texture>,
    /// Textures intermédiaires réutilisées d'une image à l'autre.
    pool: Vec<Texture>,
    blank: Texture,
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
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("obs-video"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("obs-video"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let linear = sampler(wgpu::FilterMode::Linear);
        let point = sampler(wgpu::FilterMode::Nearest);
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
            uniforms,
            textures: HashMap::new(),
            pool: Vec::new(),
            blank,
        }
    }

    /// Périphérique à part (rendu OpenGL de l'interface, tests).
    pub fn headless() -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        Some(Self::new(device, queue))
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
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
        let same = self.textures.get(&id).is_some_and(|t| t.width == width && t.height == height);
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

    pub fn has_texture(&self, id: TexId) -> bool {
        self.textures.contains_key(&id)
    }

    pub fn texture_size(&self, id: TexId) -> Option<(u32, u32)> {
        self.textures.get(&id).map(|t| (t.width, t.height))
    }

    /// Oublie les textures que `keep` refuse.
    pub fn retain_textures(&mut self, mut keep: impl FnMut(TexId) -> bool) {
        self.textures.retain(|id, _| keep(*id));
    }

    fn pipeline(&mut self, shader: Shader, blend: Blend, srgb: bool) -> &wgpu::RenderPipeline {
        let key = (shader, blend, srgb);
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
                        format: if srgb { FORMAT_SRGB } else { FORMAT },
                        blend: Some(blend_state(blend)),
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
        let mut passes: Vec<Pass> = Vec::new();
        let mut uniforms: Vec<Uniforms> = Vec::new();
        let mut layers: Vec<(u32, u32)> = Vec::new();
        record(nodes, None, (target.width, target.height), &mut passes, &mut uniforms, &mut layers);

        // Textures intermédiaires : une par calque de cette image.
        while self.pool.len() < layers.len() {
            self.pool.push(Texture::new(&self.device, 1, 1, "obs-video calque"));
        }
        for (i, &(w, h)) in layers.iter().enumerate() {
            if self.pool[i].width != w.max(1) || self.pool[i].height != h.max(1) {
                self.pool[i] = Texture::new(&self.device, w, h, "obs-video calque");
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
                self.pipeline(d.shader, d.blend, d.srgb);
            }
        }
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("obs-video") });
        for p in &passes {
            let view = match p.target {
                None => target.view(p.srgb),
                Some(i) => self.pool[i].view(p.srgb),
            };
            let groups: Vec<wgpu::BindGroup> = p
                .draws
                .iter()
                .map(|d| {
                    let of = |s: Src| match s {
                        Src::None => &self.blank,
                        Src::Tex(id) => self.textures.get(&id).unwrap_or(&self.blank),
                        Src::Layer(i) => &self.pool[i],
                    };
                    let tex = of(d.src);
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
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
                                resource: wgpu::BindingResource::TextureView(tex.view(d.tex_srgb)),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: wgpu::BindingResource::TextureView(of(d.src_b).view(d.tex_srgb)),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: wgpu::BindingResource::TextureView(of(d.src_l).view(false)),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(if d.point {
                                    &self.point
                                } else {
                                    &self.linear
                                }),
                            },
                        ],
                    })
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
                rp.set_pipeline(&self.pipelines[&(d.shader, d.blend, d.srgb)]);
                rp.set_bind_group(0, g, &[(d.uniform as u64 * UNIFORM_STRIDE) as u32]);
                rp.draw(0..4, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Relit une cible en RGBA 8 bits (valeurs sRGB), pour les sorties et
    /// les tests.
    pub fn read(&self, t: &Texture) -> Vec<u8> {
        let row = (4 * t.width).div_ceil(256) * 256;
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
        let mut out = Vec::with_capacity((4 * t.width * t.height) as usize);
        for y in 0..t.height as usize {
            out.extend_from_slice(&mapped[y * row as usize..][..4 * t.width as usize]);
        }
        out
    }
}

/// Parcourt l'arbre : les calques sont enregistrés (et rendus) avant la
/// passe qui les dessine.
fn record(
    nodes: &[Node],
    target: Option<usize>,
    size: (u32, u32),
    passes: &mut Vec<Pass>,
    uniforms: &mut Vec<Uniforms>,
    layers: &mut Vec<(u32, u32)>,
) {
    // Calques d'abord.
    let mut layer_index: Vec<Option<usize>> = Vec::with_capacity(nodes.len());
    // Transitions : textures de A et de B.
    let mut trans_index: Vec<(Src, Src)> = Vec::with_capacity(nodes.len());
    for n in nodes {
        if let Node::Layer(l) = n {
            let i = layers.len();
            layers.push((l.width, l.height));
            record(&l.children, Some(i), (l.width.max(1), l.height.max(1)), passes, uniforms, layers);
            layer_index.push(Some(i));
            trans_index.push((Src::None, Src::None));
        } else if let Node::Transition(tr) = n {
            let mut child = |c: &Option<Vec<Node>>| match c {
                Some(children) => {
                    let i = layers.len();
                    layers.push((tr.width, tr.height));
                    record(children, Some(i), (tr.width.max(1), tr.height.max(1)), passes, uniforms, layers);
                    Src::Layer(i)
                }
                None => Src::None,
            };
            let a = child(&tr.a);
            let b = child(&tr.b);
            layer_index.push(None);
            trans_index.push((a, b));
        } else {
            layer_index.push(None);
            trans_index.push((Src::None, Src::None));
        }
    }
    let first = passes.len();
    let push = |passes: &mut Vec<Pass>, srgb: bool, d: DrawCmd| {
        let n = passes.len();
        match passes.last_mut() {
            Some(p) if n > first && p.srgb == srgb => p.draws.push(d),
            _ => passes.push(Pass { target, srgb, clear: n == first, draws: vec![d] }),
        }
    };
    let base = |xf: &Affine2, w: f32, h: f32| Uniforms {
        m: [xf.a, xf.b, xf.c, xf.d],
        t: [xf.tx, xf.ty, size.0 as f32, size.1 as f32],
        size: [w, h, 0.0, 0.0],
        uv: [0.0, 0.0, 1.0, 1.0],
        ..Default::default()
    };
    for ((n, li), (ta, tb)) in nodes.iter().zip(layer_index).zip(trans_index) {
        match n {
            Node::Solid { xf, width, height, color, blend, srgb } => {
                let mut u = base(xf, *width, *height);
                u.color = *color;
                uniforms.push(u);
                let d = DrawCmd {
                    shader: Shader::Solid,
                    blend: *blend,
                    srgb: *srgb,
                    point: false,
                    src: Src::None,
                    uniform: uniforms.len() - 1,
                    tex_srgb: *srgb,
                    src_b: Src::None,
                    src_l: Src::None,
                };
                push(passes, *srgb, d);
            }
            Node::Texture { xf, width, height, tex, blend, srgb, point } => {
                uniforms.push(base(xf, *width, *height));
                let d = DrawCmd {
                    shader: Shader::Draw,
                    blend: *blend,
                    srgb: *srgb,
                    point: *point,
                    src: Src::Tex(*tex),
                    uniform: uniforms.len() - 1,
                    tex_srgb: *srgb,
                    src_b: Src::None,
                    src_l: Src::None,
                };
                push(passes, *srgb, d);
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
                    point,
                    src: Src::Layer(i),
                    uniform: uniforms.len() - 1,
                    tex_srgb: l.srgb,
                    src_b: Src::None,
                    src_l: Src::None,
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
                };
                uniforms.push(u);
                let d = DrawCmd {
                    shader,
                    blend: Blend::Premultiplied,
                    srgb,
                    point: false,
                    src: a,
                    uniform: uniforms.len() - 1,
                    tex_srgb,
                    src_b: b,
                    src_l: l,
                };
                push(passes, srgb, d);
            }
        }
    }
    // Cible vide : vidée quand même.
    if passes.len() == first {
        passes.push(Pass { target, srgb: true, clear: true, draws: Vec::new() });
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

#[cfg(test)]
mod tests;
