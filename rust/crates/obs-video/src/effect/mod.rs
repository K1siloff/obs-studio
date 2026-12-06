//! Effets d'OBS (`.effect`) : `gs_effect_create` de libobs (lexer,
//! préprocesseur, `effect-parser.c`, `shader-parser.c`) puis chaque passe
//! traduite en GLSL et compilée par naga pour wgpu.

pub mod glsl;
pub mod lexer;
pub mod parse;

use glsl::{Bindings, ShaderParser, Stage, Translated};

/// `enum gs_shader_param_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamType {
    Unknown,
    Bool,
    Float,
    Int,
    String,
    Vec2,
    Vec3,
    Vec4,
    Int2,
    Int3,
    Int4,
    Matrix4x4,
    Texture,
}

/// `get_effect_param_type`
pub fn param_type(ty: &str) -> ParamType {
    match ty {
        "float" => ParamType::Float,
        "float2" => ParamType::Vec2,
        "float3" => ParamType::Vec3,
        "float4" => ParamType::Vec4,
        "int2" => ParamType::Int2,
        "int3" => ParamType::Int3,
        "int4" => ParamType::Int4,
        t if t.starts_with("texture") => ParamType::Texture,
        "float4x4" => ParamType::Matrix4x4,
        "bool" => ParamType::Bool,
        "int" => ParamType::Int,
        "string" => ParamType::String,
        _ => ParamType::Unknown,
    }
}

/// `struct gs_effect_param`
#[derive(Clone, Debug)]
pub struct EffectParam {
    pub name: String,
    pub ty: ParamType,
    pub default: Vec<u8>,
    pub annotations: Vec<EffectParam>,
}

/// `struct gs_sampler_info`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SamplerInfo {
    pub filter: Filter,
    pub address_u: Address,
    pub address_v: Address,
    pub address_w: Address,
    pub max_anisotropy: i32,
    pub border_color: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Filter {
    Point,
    Linear,
    Anisotropic,
    MinMagPointMipLinear,
    MinPointMagLinearMipPoint,
    MinPointMagMipLinear,
    MinLinearMagMipPoint,
    MinLinearMagPointMipLinear,
    MinMagLinearMipPoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Address {
    Clamp,
    Wrap,
    Mirror,
    Border,
    MirrorOnce,
}

/// `get_sample_filter`
fn sample_filter(f: &str) -> Filter {
    let i = |a: &str| f.eq_ignore_ascii_case(a);
    if i("Anisotropy") {
        Filter::Anisotropic
    } else if i("Point") || f == "MIN_MAG_MIP_POINT" {
        Filter::Point
    } else if i("Linear") || f == "MIN_MAG_MIP_LINEAR" {
        Filter::Linear
    } else {
        match f {
            "MIN_MAG_POINT_MIP_LINEAR" => Filter::MinMagPointMipLinear,
            "MIN_POINT_MAG_LINEAR_MIP_POINT" => Filter::MinPointMagLinearMipPoint,
            "MIN_POINT_MAG_MIP_LINEAR" => Filter::MinPointMagMipLinear,
            "MIN_LINEAR_MAG_MIP_POINT" => Filter::MinLinearMagMipPoint,
            "MIN_LINEAR_MAG_POINT_MIP_LINEAR" => Filter::MinLinearMagPointMipLinear,
            "MIN_MAG_LINEAR_MIP_POINT" => Filter::MinMagLinearMipPoint,
            _ => Filter::Linear,
        }
    }
}

/// `get_address_mode`
fn address_mode(m: &str) -> Address {
    let i = |a: &str| m.eq_ignore_ascii_case(a);
    if i("Wrap") || i("Repeat") {
        Address::Wrap
    } else if i("Clamp") || i("None") {
        Address::Clamp
    } else if i("Mirror") {
        Address::Mirror
    } else if i("Border") {
        Address::Border
    } else if i("MirrorOnce") {
        Address::MirrorOnce
    } else {
        Address::Clamp
    }
}

/// `shader_sampler_convert`
pub fn sampler_info(states: &[String], values: &[String]) -> SamplerInfo {
    // `memset(info, 0)` : filtre 0 = `GS_FILTER_POINT`, adresse 0 =
    // `GS_ADDRESS_CLAMP`.
    let mut info = SamplerInfo {
        filter: Filter::Point,
        address_u: Address::Clamp,
        address_v: Address::Clamp,
        address_w: Address::Clamp,
        max_anisotropy: 1,
        border_color: 0,
    };
    for (s, v) in states.iter().zip(values) {
        let i = |a: &str| s.eq_ignore_ascii_case(a);
        if i("Filter") {
            info.filter = sample_filter(v);
        } else if i("AddressU") {
            info.address_u = address_mode(v);
        } else if i("AddressV") {
            info.address_v = address_mode(v);
        } else if i("AddressW") {
            info.address_w = address_mode(v);
        } else if i("MaxAnisotropy") {
            info.max_anisotropy = parse::strtol(v) as i32;
        } else if i("BorderColor") {
            info.border_color = u32::from_str_radix(v.get(1..).unwrap_or("").trim_start_matches("0x"), 16).unwrap_or(0);
        }
    }
    info
}

/// Shader d'une passe : GLSL, module naga validé, paramètres de l'effet
/// qu'il lit.
#[derive(Clone, Debug)]
pub struct Shader {
    pub tr: Translated,
    pub module: naga::Module,
    pub used: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Pass {
    pub name: Option<String>,
    pub vertex: Shader,
    pub pixel: Shader,
}

#[derive(Clone, Debug)]
pub struct Technique {
    pub name: String,
    pub passes: Vec<Pass>,
}

/// Effet compilé (`gs_effect_t`).
#[derive(Clone, Debug)]
pub struct Effect {
    pub file: String,
    pub params: Vec<EffectParam>,
    pub samplers: Vec<String>,
    pub techniques: Vec<Technique>,
}

/// Liaisons : 0 bloc du sommet, 1 bloc du pixel, puis une par paramètre
/// de l'effet (textures), puis une par échantillonneur ; 999 pour `Load`.
pub const VS_BLOCK: u32 = 0;
pub const PS_BLOCK: u32 = 1;
pub const LOAD_SAMPLER: u32 = 999;

struct Binds<'a> {
    block: u32,
    params: &'a [String],
    samplers: &'a [String],
}

impl Bindings for Binds<'_> {
    fn block(&self) -> u32 {
        self.block
    }
    fn texture(&self, name: &str) -> u32 {
        2 + self.params.iter().position(|p| p == name).unwrap_or(self.params.len()) as u32
    }
    fn sampler(&self, name: &str) -> u32 {
        let n = self.params.len() as u32 + 3;
        n + self.samplers.iter().position(|p| p == name).unwrap_or(self.samplers.len()) as u32
    }
}

impl Effect {
    pub fn texture_binding(&self, name: &str) -> u32 {
        let names: Vec<String> = self.params.iter().map(|p| p.name.clone()).collect();
        Binds { block: 0, params: &names, samplers: &self.samplers }.texture(name)
    }
    pub fn sampler_binding(&self, name: &str) -> u32 {
        let names: Vec<String> = self.params.iter().map(|p| p.name.clone()).collect();
        Binds { block: 0, params: &names, samplers: &self.samplers }.sampler(name)
    }
    pub fn technique(&self, name: &str) -> Option<&Technique> {
        self.techniques.iter().find(|t| t.name == name)
    }
    pub fn param(&self, name: &str) -> Option<usize> {
        self.params.iter().position(|p| p.name == name)
    }
}

/// `gs_preprocessor_name` d'OBS sous Windows.
pub const PREPROCESSOR_NAME: &str = "_D3D11";

/// GLSL → module naga validé ; `Err` avec le message du compilateur.
pub fn compile_glsl(glsl: &str, stage: Stage) -> Result<naga::Module, String> {
    let st = match stage {
        Stage::Vertex => naga::ShaderStage::Vertex,
        Stage::Pixel => naga::ShaderStage::Fragment,
    };
    let mut fe = naga::front::glsl::Frontend::default();
    let module = fe.parse(&naga::front::glsl::Options::from(st), glsl).map_err(|e| e.emit_to_string(glsl))?;
    let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
    v.validate(&module).map_err(|e| e.emit_to_string(glsl))?;
    Ok(module)
}

/// `gs_effect_create` : effet compilé, ou le texte des erreurs
/// (`error_data_buildstring`). `read` lit les fichiers de `#include`.
pub fn create(text: &str, file: &str, read: lexer::Reader) -> Result<Effect, String> {
    let Some(cfp) = parse::Cf::parse(text, file, &[PREPROCESSOR_NAME], read) else {
        return Err(String::new());
    };
    let mut ep = parse::EffectParser::parse(cfp);
    if ep.cfp.has_errors() {
        return Err(lexer::build_string(&ep.cfp.errors));
    }
    // `ep_compile`
    let params: Vec<EffectParam> = ep
        .params
        .iter()
        .map(|p| EffectParam {
            name: p.name.clone(),
            ty: param_type(&p.ty),
            default: p.default.clone(),
            annotations: p
                .annotations
                .iter()
                .map(|a| EffectParam {
                    name: a.name.clone(),
                    ty: param_type(&a.ty),
                    default: a.default.clone(),
                    annotations: Vec::new(),
                })
                .collect(),
        })
        .collect();
    let names: Vec<String> = ep.params.iter().map(|p| p.name.clone()).collect();
    let samplers: Vec<String> = ep.samplers.iter().map(|s| s.name.clone()).collect();
    let mut techniques = Vec::new();
    let mut ok = true;
    for tech in ep.techniques.clone() {
        let mut passes = Vec::new();
        for (idx, pass) in tech.passes.iter().enumerate() {
            let stage_shader = |call: &[lexer::Token], stage: Stage, ep: &mut parse::EffectParser| -> Option<Shader> {
                let location = format!(
                    "{file} ({} shader, technique {}, pass {idx})",
                    if stage == Stage::Vertex { "Vertex" } else { "Pixel" },
                    tech.name
                );
                let (text, used) = ep.make_shader_string(call)?;
                let block = if stage == Stage::Vertex { VS_BLOCK } else { PS_BLOCK };
                let binds = Binds { block, params: &names, samplers: &samplers };
                let result = (|| -> Result<(Translated, naga::Module), String> {
                    let sp = ShaderParser::parse(&text, &location).ok_or_else(String::new)?;
                    if !sp.cfp.errors.is_empty() {
                        log::warn!("Shader parser errors/warnings:\n{}\n", lexer::build_string(&sp.cfp.errors));
                    }
                    if sp.cfp.has_errors() {
                        return Err(String::new());
                    }
                    let tr = glsl::translate(&sp, stage, &binds)?;
                    let module = compile_glsl(&tr.glsl, stage)?;
                    Ok((tr, module))
                })();
                match result {
                    Ok((tr, module)) => {
                        // `ep_compile_pass_shaderparams` : chaque paramètre
                        // uniforme utilisé existe dans le shader.
                        let missing = used.iter().any(|u| {
                            !tr.members.iter().any(|m| &m.name == u) && !tr.textures.iter().any(|(t, _)| t == u)
                        });
                        if missing {
                            log::error!("Effect shader parameter not found");
                            return None;
                        }
                        Some(Shader { tr, module, used })
                    }
                    Err(e) => {
                        if !e.is_empty() {
                            ep.cfp.add("Error creating shader: $1", lexer::Level::Error, Some(&e));
                        }
                        None
                    }
                }
            };
            let vs = stage_shader(&pass.vertex, Stage::Vertex, &mut ep);
            if vs.is_none() {
                ok = false;
                log::error!("Pass ({idx}) <{}> missing vertex shader!", pass.name.as_deref().unwrap_or(""));
            }
            let ps = stage_shader(&pass.pixel, Stage::Pixel, &mut ep);
            if ps.is_none() {
                ok = false;
                log::error!("Pass ({idx}) <{}> missing pixel shader!", pass.name.as_deref().unwrap_or(""));
            }
            if let (Some(vertex), Some(pixel)) = (vs, ps) {
                passes.push(Pass { name: pass.name.clone(), vertex, pixel });
            }
        }
        techniques.push(Technique { name: tech.name.clone(), passes });
    }
    if !ok {
        return Err(lexer::build_string(&ep.cfp.errors));
    }
    Ok(Effect { file: file.to_owned(), params, samplers, techniques })
}

/// `gs_effect_create_from_file` : `#include` relatifs au fichier.
pub fn create_from_file(path: &str) -> Result<Effect, String> {
    let read = |p: &str| {
        std::fs::read(p)
            .ok()
            .map(|b| String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).into_owned())
    };
    let Some(text) = read(path) else {
        return Err(format!("Could not open file '{path}'"));
    };
    create(&text, &path.replace('\\', "/"), &read)
}

#[cfg(test)]
mod tests;
