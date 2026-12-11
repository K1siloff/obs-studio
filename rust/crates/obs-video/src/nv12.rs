//! Conversion des sorties en NV12 sur le GPU (`render_convert_texture`
//! d'`obs-video.c`, techniques `NV12_Y` et `NV12_UV` de
//! `format_conversion.effect`) : la luminance de chaque pixel est lue sans
//! filtrage, la chroma « à gauche » (`VSTexPos_Left`, `PS_UV_Wide`) est la
//! moyenne de deux échantillons bilinéaires aux colonnes 2j−½ et 2j+½,
//! entre les lignes 2i et 2i+1, bords répétés. Les deux plans sont copiés
//! dans un seul tampon : 1,5 octet par pixel à relire au lieu de 4, et
//! plus de conversion des couleurs par le processeur.

use crate::Texture;
use std::collections::HashMap;

const SHADER: &str = r"
struct U { r0: vec4f, r1: vec4f, r2: vec4f, size: vec4f }
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var img: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;

@vertex fn vs(@builtin(vertex_index) id: u32) -> @builtin(position) vec4f {
    let x = f32(id >> 1u) * 4.0 - 1.0;
    let y = f32(id & 1u) * 4.0 - 1.0;
    return vec4f(x, y, 0.0, 1.0);
}

// PS_Y : image.Load, dot(color_vec0.xyz, rgb) + color_vec0.w.
@fragment fn fs_y(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let rgb = textureLoad(img, vec2i(p.xy), 0).rgb;
    return vec4f(dot(u.r0.xyz, rgb) + u.r0.w, 0.0, 0.0, 0.0);
}

// VSTexPos_Left + PS_UV_Wide : u_right = (2j+1)/w, u_left = u_right - 1/w,
// v = (2i+1)/h.
@fragment fn fs_uv(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let ur = 2.0 * p.x * u.size.z;
    let ul = ur - u.size.z;
    let v = 2.0 * p.y * u.size.w;
    let l = textureSampleLevel(img, smp, vec2f(ul, v), 0.0).rgb;
    let r = textureSampleLevel(img, smp, vec2f(ur, v), 0.0).rgb;
    let rgb = (l + r) * 0.5;
    return vec4f(dot(u.r1.xyz, rgb) + u.r1.w, dot(u.r2.xyz, rgb) + u.r2.w, 0.0, 0.0);
}
";

/// Pipelines et plans gardés d'une image à l'autre.
pub(crate) struct Converter {
    layout: wgpu::BindGroupLayout,
    y: wgpu::RenderPipeline,
    uv: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    /// Plans Y (R8) et UV (RG8) par taille.
    planes: HashMap<(u32, u32), (wgpu::Texture, wgpu::Texture)>,
}

/// Rangées de 256 octets (`COPY_BYTES_PER_ROW_ALIGNMENT`).
pub(crate) fn aligned(bytes: u32) -> u32 {
    bytes.div_ceil(256) * 256
}

impl Converter {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("obs-video NV12"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("obs-video NV12"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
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
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("obs-video NV12"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = |entry: &str, format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("obs-video NV12"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    // `gs_enable_blending(false)`.
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let y = pipeline("fs_y", wgpu::TextureFormat::R8Unorm);
        let uv = pipeline("fs_uv", wgpu::TextureFormat::Rg8Unorm);
        // `def_sampler` : linéaire, bords répétés.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("obs-video NV12"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("obs-video NV12"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { layout, y, uv, sampler, uniforms, planes: HashMap::new() }
    }

    /// Rend les deux plans de `src` (RGBA 8 bits, valeurs sRGB) avec les
    /// lignes `rows` (`color_vec0..2`) et les copie dans `buf` (Y puis UV,
    /// rangées alignées) ; rend les longueurs de rangée.
    pub(crate) fn convert(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src: &Texture,
        rows: &[[f32; 4]; 3],
        buf: &wgpu::Buffer,
    ) {
        let (w, h) = (src.width, src.height);
        let plane = |label, width, height, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let (ty, tuv) = self.planes.entry((w, h)).or_insert_with(|| {
            (
                plane("obs-video plan Y", w, h, wgpu::TextureFormat::R8Unorm),
                plane("obs-video plan UV", w / 2, h / 2, wgpu::TextureFormat::Rg8Unorm),
            )
        });
        let (yv, uvv) = (
            ty.create_view(&wgpu::TextureViewDescriptor::default()),
            tuv.create_view(&wgpu::TextureViewDescriptor::default()),
        );
        let (ty, tuv) = (ty.clone(), tuv.clone());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("obs-video NV12") });
        self.passes(device, queue, src, rows, (&yv, &uvv), &mut enc);
        let row = aligned(w);
        for (tex, offset, width, height) in [(&ty, 0u64, w, h), (&tuv, u64::from(row * h), w / 2, h / 2)] {
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
        }
        queue.submit([enc.finish()]);
    }

    /// Les deux passes (`NV12_Y`, `NV12_UV`) de `src` vers les vues des
    /// plans `views` (R8 en `w × h`, RG8 en `w/2 × h/2`), dans `enc`.
    pub(crate) fn passes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src: &Texture,
        rows: &[[f32; 4]; 3],
        views: (&wgpu::TextureView, &wgpu::TextureView),
        enc: &mut wgpu::CommandEncoder,
    ) {
        let (w, h) = (src.width, src.height);
        let mut u = [0f32; 16];
        for (i, r) in rows.iter().enumerate() {
            u[i * 4..i * 4 + 4].copy_from_slice(r);
        }
        u[12..16].copy_from_slice(&[w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32]);
        let bytes: Vec<u8> = u.iter().flat_map(|f| f.to_le_bytes()).collect();
        queue.write_buffer(&self.uniforms, 0, &bytes);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("obs-video NV12"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                // `gs_effect_set_texture` : valeurs telles quelles.
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&src.raw_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        for (view, pipe) in [(views.0, &self.y), (views.1, &self.uv)] {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("obs-video NV12"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Plans gardés qui ne servent plus (changement de taille).
    pub(crate) fn retain_sizes(&mut self, keep: impl Fn((u32, u32)) -> bool) {
        self.planes.retain(|k, _| keep(*k));
    }
}
