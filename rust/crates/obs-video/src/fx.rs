//! Dessin avec un effet compilé (`gs_effect_create` des scripts et des
//! filtres) : `gs_effect_loop` / `gs_draw_sprite` de libobs, avec les
//! valeurs posées par `gs_effect_set_*` et `ViewProj` calculé comme
//! `UpdateViewProjMatrix` de Direct3D 11.

use crate::effect::{self, Address, Filter, SamplerInfo};
use crate::{Affine2, Blend, Engine, Node, TexId};
use std::collections::HashMap;
use std::sync::Arc;

/// Texture d'un paramètre : une texture du moteur, ou un rendu à part
/// (`gs_texrender`, `obs_source_process_filter_begin`).
#[derive(Clone, Debug)]
pub enum FxTex {
    Tex(TexId),
    Nodes { width: u32, height: u32, nodes: Vec<Node> },
}

/// Un `gs_draw_sprite` (ou `obs_source_draw`) avec un effet.
#[derive(Clone)]
pub struct EffectNode {
    pub effect: Arc<effect::Effect>,
    /// Identifiant de l'effet (caches des pipelines).
    pub key: u64,
    pub technique: usize,
    pub pass: usize,
    /// Valeurs posées (`gs_effect_set_*`), octets comme `cur_val`.
    pub values: Vec<(String, Vec<u8>)>,
    /// Textures posées, lues en sRGB ou brutes.
    pub textures: Vec<(String, FxTex, bool)>,
    pub xf: Affine2,
    pub width: f32,
    pub height: f32,
    /// `GS_FLIP_U` (1) / `GS_FLIP_V` (2).
    pub flip: u32,
    pub blend: Blend,
    /// `gs_enable_framebuffer_srgb`
    pub srgb: bool,
    /// `ViewProj` posé tel quel (déjà transposé, comme
    /// `UpdateViewProjMatrix`) quand le dessin a sa propre projection
    /// (`gs_perspective`, `gs_matrix_*` en 3D) ; sinon calculé de `xf`.
    pub view_proj: Option<[f32; 16]>,
}

impl std::fmt::Debug for EffectNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectNode")
            .field("effect", &self.effect.file)
            .field("technique", &self.technique)
            .field("pass", &self.pass)
            .field("xf", &self.xf)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}

/// Dessin d'effet enregistré : nœud, textures résolues, `ViewProj`.
pub(crate) struct FxDraw {
    pub node: EffectNode,
    pub srcs: Vec<(String, crate::Src)>,
    pub view_proj: [f32; 16],
}

/// Ressources d'un dessin : blocs de valeurs et sommets.
pub(crate) struct FxRes {
    vs: Option<wgpu::Buffer>,
    ps: Option<wgpu::Buffer>,
    vertices: wgpu::Buffer,
}

struct Prog {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    vs: wgpu::ShaderModule,
    ps: wgpu::ShaderModule,
    stride: u64,
    attrs: Vec<wgpu::VertexAttribute>,
    /// (liaison, texture, dimension) et (liaison, échantillonneur).
    textures: Vec<(u32, String, wgpu::TextureViewDimension)>,
    samplers: Vec<(u32, SamplerInfo)>,
    load: bool,
}

/// Caches des effets du moteur.
#[derive(Default)]
pub(crate) struct FxCache {
    progs: HashMap<(u64, usize, usize), Prog>,
    pipes: HashMap<(u64, usize, usize, Blend, bool, crate::Depth), wgpu::RenderPipeline>,
    samplers: HashMap<SamplerInfo, wgpu::Sampler>,
    blank_cube: Option<wgpu::TextureView>,
}

/// Matrice ligne 4×4 de libobs d'une transformation du plan.
fn mat(xf: &Affine2) -> [[f32; 4]; 4] {
    [[xf.a, xf.b, 0.0, 0.0], [xf.c, xf.d, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [xf.tx, xf.ty, 0.0, 1.0]]
}

fn mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut r = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            r[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

/// `UpdateViewProjMatrix` : vue (colonne z inversée) × `device_ortho(0,
/// cx, 0, cy, -100, 100)`, transposée.
pub(crate) fn view_proj(xf: &Affine2, target: (u32, u32)) -> [f32; 16] {
    let mut view = mat(xf);
    for row in &mut view {
        row[2] = -row[2];
    }
    let (l, r, t, b, zn, zf) = (0.0f32, target.0 as f32, 0.0f32, target.1 as f32, -100.0f32, 100.0f32);
    let (rml, bmt, fmn) = (r - l, b - t, zf - zn);
    let mut proj = [[0.0f32; 4]; 4];
    proj[0][0] = 2.0 / rml;
    proj[3][0] = (l + r) / -rml;
    proj[1][1] = 2.0 / -bmt;
    proj[3][1] = (b + t) / bmt;
    proj[2][2] = 1.0 / fmn;
    proj[3][2] = zn / -fmn;
    proj[3][3] = 1.0;
    let vp = mul(&view, &proj);
    let mut out = [0.0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            out[i * 4 + j] = vp[j][i];
        }
    }
    out
}

fn vertex_format(ty: &str) -> (wgpu::VertexFormat, usize, u8) {
    use wgpu::VertexFormat as F;
    match ty {
        "float" => (F::Float32, 1, b'f'),
        "float2" => (F::Float32x2, 2, b'f'),
        "float3" => (F::Float32x3, 3, b'f'),
        "int" => (F::Sint32, 1, b'i'),
        "int2" => (F::Sint32x2, 2, b'i'),
        "int3" => (F::Sint32x3, 3, b'i'),
        "int4" => (F::Sint32x4, 4, b'i'),
        "uint" => (F::Uint32, 1, b'i'),
        "uint2" => (F::Uint32x2, 2, b'i'),
        "uint3" => (F::Uint32x3, 3, b'i'),
        "uint4" => (F::Uint32x4, 4, b'i'),
        _ => (F::Float32x4, 4, b'f'),
    }
}

fn address(a: Address) -> wgpu::AddressMode {
    match a {
        Address::Clamp => wgpu::AddressMode::ClampToEdge,
        Address::Wrap => wgpu::AddressMode::Repeat,
        Address::Mirror | Address::MirrorOnce => wgpu::AddressMode::MirrorRepeat,
        Address::Border => wgpu::AddressMode::ClampToBorder,
    }
}

impl Engine {
    fn fx_prog(&mut self, key: u64, e: &effect::Effect, tech: usize, pass: usize) -> Option<&Prog> {
        let k = (key, tech, pass);
        if !self.fx.progs.contains_key(&k) {
            let p = e.techniques.get(tech)?.passes.get(pass)?;
            let module = |m: &naga::Module, label: &str| {
                self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(m.clone())),
                })
            };
            let vs = module(&p.vertex.module, "effet sommet");
            let ps = module(&p.pixel.module, "effet pixel");
            let mut entries: Vec<wgpu::BindGroupLayoutEntry> = Vec::new();
            let mut add = |binding: u32, vis: wgpu::ShaderStages, ty: wgpu::BindingType| match entries
                .iter_mut()
                .find(|x| x.binding == binding)
            {
                Some(x) => x.visibility |= vis,
                None => entries.push(wgpu::BindGroupLayoutEntry { binding, visibility: vis, ty, count: None }),
            };
            let buf = wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            };
            if p.vertex.tr.block_size > 0 {
                add(effect::VS_BLOCK, wgpu::ShaderStages::VERTEX, buf);
            }
            if p.pixel.tr.block_size > 0 {
                add(effect::PS_BLOCK, wgpu::ShaderStages::FRAGMENT, buf);
            }
            let mut textures = Vec::new();
            let mut samplers = Vec::new();
            let mut load = false;
            for (sh, vis) in [(&p.vertex, wgpu::ShaderStages::VERTEX), (&p.pixel, wgpu::ShaderStages::FRAGMENT)] {
                for (name, ty) in &sh.tr.textures {
                    let dim = match ty.as_str() {
                        "texture3d" => wgpu::TextureViewDimension::D3,
                        "texture_cube" => wgpu::TextureViewDimension::Cube,
                        _ => wgpu::TextureViewDimension::D2,
                    };
                    let b = e.texture_binding(name);
                    add(
                        b,
                        vis,
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: dim,
                            multisampled: false,
                        },
                    );
                    if !textures.iter().any(|(x, _, _)| *x == b) {
                        textures.push((b, name.clone(), dim));
                    }
                }
                for s in &sh.tr.samplers {
                    let b = e.sampler_binding(&s.name);
                    add(b, vis, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering));
                    if !samplers.iter().any(|(x, _)| *x == b) {
                        samplers.push((b, effect::sampler_info(&s.states, &s.values)));
                    }
                }
                if sh.tr.uses_load {
                    load = true;
                    add(effect::LOAD_SAMPLER, vis, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering));
                }
            }
            let layout = self
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("effet"), entries: &entries });
            let pipeline_layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("effet"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let mut attrs = Vec::new();
            let mut stride = 0u64;
            let mut inputs = p.vertex.tr.inputs.clone();
            inputs.sort_by_key(|a| a.location);
            for a in &inputs {
                let (format, _, _) = vertex_format(&a.ty);
                attrs.push(wgpu::VertexAttribute { format, offset: stride, shader_location: a.location });
                stride += format.size();
            }
            self.fx.progs.insert(
                k,
                Prog { layout, pipeline_layout, vs, ps, stride: stride.max(4), attrs, textures, samplers, load },
            );
        }
        self.fx.progs.get(&k)
    }

    /// Pipeline d'un dessin d'effet (créé au besoin).
    pub(crate) fn fx_prepare(&mut self, d: &FxDraw, blend: Blend, srgb: bool, depth: crate::Depth) {
        let n = &d.node;
        let pk = (n.key, n.technique, n.pass, blend, srgb && depth == crate::Depth::Unorm8, depth);
        if self.fx.pipes.contains_key(&pk) {
            return;
        }
        if self.fx_prog(n.key, &n.effect, n.technique, n.pass).is_none() {
            return;
        }
        let prog = &self.fx.progs[&(n.key, n.technique, n.pass)];
        let format = depth.format(srgb);
        let p = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("effet"),
            layout: Some(&prog.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &prog.vs,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: prog.stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &prog.attrs,
                })],
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &prog.ps,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: depth.blend(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.fx.pipes.insert(pk, p);
        // Échantillonneurs de l'effet.
        let infos: Vec<SamplerInfo> =
            self.fx.progs[&(n.key, n.technique, n.pass)].samplers.iter().map(|(_, s)| *s).collect();
        for info in infos {
            if !self.fx.samplers.contains_key(&info) {
                let (mag, min, mip) = match info.filter {
                    Filter::Point => {
                        (wgpu::FilterMode::Nearest, wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest)
                    }
                    Filter::Linear | Filter::Anisotropic => {
                        (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear)
                    }
                    Filter::MinMagPointMipLinear => {
                        (wgpu::FilterMode::Nearest, wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Linear)
                    }
                    Filter::MinPointMagLinearMipPoint => {
                        (wgpu::FilterMode::Linear, wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest)
                    }
                    Filter::MinPointMagMipLinear => {
                        (wgpu::FilterMode::Linear, wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Linear)
                    }
                    Filter::MinLinearMagMipPoint => {
                        (wgpu::FilterMode::Nearest, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest)
                    }
                    Filter::MinLinearMagPointMipLinear => {
                        (wgpu::FilterMode::Nearest, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear)
                    }
                    Filter::MinMagLinearMipPoint => {
                        (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest)
                    }
                };
                let border = self.device.features().contains(wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER);
                let addr = |a: Address| {
                    let m = address(a);
                    if m == wgpu::AddressMode::ClampToBorder && !border { wgpu::AddressMode::ClampToEdge } else { m }
                };
                let aniso =
                    if info.filter == Filter::Anisotropic { info.max_anisotropy.clamp(1, 16) as u16 } else { 1 };
                let s = self.device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("effet"),
                    address_mode_u: addr(info.address_u),
                    address_mode_v: addr(info.address_v),
                    address_mode_w: addr(info.address_w),
                    mag_filter: mag,
                    min_filter: min,
                    mipmap_filter: mip,
                    anisotropy_clamp: aniso,
                    border_color: (border
                        && [info.address_u, info.address_v, info.address_w].contains(&Address::Border))
                    .then_some(if info.border_color >> 24 == 0 {
                        wgpu::SamplerBorderColor::TransparentBlack
                    } else if info.border_color & 0x00FF_FFFF == 0 {
                        wgpu::SamplerBorderColor::OpaqueBlack
                    } else {
                        wgpu::SamplerBorderColor::OpaqueWhite
                    }),
                    ..Default::default()
                });
                self.fx.samplers.insert(info, s);
            }
        }
        if self.fx.blank_cube.is_none() {
            let t = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("effet cube vide"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 6 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.fx.blank_cube = Some(t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            }));
        }
    }

    /// Blocs de valeurs et sommets d'un dessin.
    pub(crate) fn fx_resources(&self, d: &FxDraw) -> Option<FxRes> {
        use wgpu::util::DeviceExt;
        let n = &d.node;
        let p = n.effect.techniques.get(n.technique)?.passes.get(n.pass)?;
        let prog = self.fx.progs.get(&(n.key, n.technique, n.pass))?;
        let vp: Vec<u8> = d.view_proj.iter().flat_map(|f| f.to_le_bytes()).collect();
        let block = |sh: &effect::Shader| -> Option<wgpu::Buffer> {
            if sh.tr.block_size == 0 {
                return None;
            }
            let mut data = vec![0u8; sh.tr.block_size as usize];
            for m in &sh.tr.members {
                let v: Option<&[u8]> = if m.name == "ViewProj" {
                    Some(vp.as_slice())
                } else {
                    n.values
                        .iter()
                        .find(|(k, _)| *k == m.name)
                        .map(|(_, v)| v.as_slice())
                        .or_else(|| n.effect.param(&m.name).map(|i| n.effect.params[i].default.as_slice()))
                };
                if let Some(v) = v {
                    let len = v.len().min(m.size as usize);
                    data[m.offset as usize..][..len].copy_from_slice(&v[..len]);
                }
            }
            Some(self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("effet valeurs"),
                contents: &data,
                usage: wgpu::BufferUsages::UNIFORM,
            }))
        };
        // `gs_draw_sprite` : quatre sommets en bande.
        let (su, eu) = if n.flip & 1 != 0 { (1.0, 0.0) } else { (0.0, 1.0) };
        let (sv, ev) = if n.flip & 2 != 0 { (1.0, 0.0) } else { (0.0, 1.0) };
        let pts = [(0.0, 0.0, su, sv), (n.width, 0.0, eu, sv), (0.0, n.height, su, ev), (n.width, n.height, eu, ev)];
        let mut inputs = p.vertex.tr.inputs.clone();
        inputs.sort_by_key(|a| a.location);
        let mut verts: Vec<u8> = Vec::new();
        for (x, y, u, v) in pts {
            let start = verts.len();
            for a in &inputs {
                let (_, count, kind) = vertex_format(&a.ty);
                let vals: [f32; 4] = match a.mapping.as_str() {
                    "POSITION" => [x, y, 0.0, 1.0],
                    "TEXCOORD0" | "TEXCOORD" => [u, v, 0.0, 0.0],
                    _ => [0.0; 4],
                };
                for c in vals.iter().take(count) {
                    if kind == b'f' {
                        verts.extend_from_slice(&c.to_le_bytes());
                    } else {
                        verts.extend_from_slice(&(*c as i32).to_le_bytes());
                    }
                }
            }
            verts.resize(start + prog.stride as usize, 0);
        }
        let vertices = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("effet sommets"),
            contents: &verts,
            usage: wgpu::BufferUsages::VERTEX,
        });
        Some(FxRes { vs: block(&p.vertex), ps: block(&p.pixel), vertices })
    }

    pub(crate) fn fx_bind_group<'v>(
        &'v self,
        d: &FxDraw,
        res: &FxRes,
        view: &dyn Fn(crate::Src, bool) -> &'v wgpu::TextureView,
    ) -> Option<wgpu::BindGroup> {
        let n = &d.node;
        let prog = self.fx.progs.get(&(n.key, n.technique, n.pass))?;
        let mut entries = Vec::new();
        if let Some(b) = &res.vs {
            entries.push(wgpu::BindGroupEntry { binding: effect::VS_BLOCK, resource: b.as_entire_binding() });
        }
        if let Some(b) = &res.ps {
            entries.push(wgpu::BindGroupEntry { binding: effect::PS_BLOCK, resource: b.as_entire_binding() });
        }
        for (binding, name, dim) in &prog.textures {
            let v = match dim {
                wgpu::TextureViewDimension::D3 => &self.blank_3d,
                wgpu::TextureViewDimension::Cube => self.fx.blank_cube.as_ref()?,
                _ => {
                    let src = d.srcs.iter().find(|(k, _)| k == name).map(|(_, s)| *s).unwrap_or(crate::Src::None);
                    let srgb = n.textures.iter().find(|(k, _, _)| k == name).is_some_and(|(_, _, s)| *s);
                    view(src, srgb)
                }
            };
            entries.push(wgpu::BindGroupEntry { binding: *binding, resource: wgpu::BindingResource::TextureView(v) });
        }
        for (binding, info) in &prog.samplers {
            entries.push(wgpu::BindGroupEntry {
                binding: *binding,
                resource: wgpu::BindingResource::Sampler(self.fx.samplers.get(info)?),
            });
        }
        if prog.load {
            entries.push(wgpu::BindGroupEntry {
                binding: effect::LOAD_SAMPLER,
                resource: wgpu::BindingResource::Sampler(&self.point),
            });
        }
        Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("effet"),
            layout: &prog.layout,
            entries: &entries,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fx_draw(
        &self,
        rp: &mut wgpu::RenderPass<'_>,
        d: &FxDraw,
        res: &FxRes,
        group: &wgpu::BindGroup,
        blend: Blend,
        srgb: bool,
        depth: crate::Depth,
    ) {
        let n = &d.node;
        let Some(p) =
            self.fx.pipes.get(&(n.key, n.technique, n.pass, blend, srgb && depth == crate::Depth::Unorm8, depth))
        else {
            return;
        };
        rp.set_pipeline(p);
        rp.set_bind_group(0, group, &[]);
        rp.set_vertex_buffer(0, res.vertices.slice(..));
        rp.draw(0..4, 0..1);
    }
}
