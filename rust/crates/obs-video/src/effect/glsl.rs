//! `shader-parser.c` puis `gl-shaderparser.c` : le texte d'un shader
//! d'effet traduit en GLSL 4.50 façon Vulkan (compilé par naga pour
//! wgpu). Le repère est celui de Direct3D (`obs_glsl_compile` faux),
//! comme OBS sous Windows ; là où la traduction OpenGL d'OBS refuse un
//! shader que Direct3D accepte (tableaux, plusieurs entrées, `fmod`), on
//! suit Direct3D.

use super::lexer::{Kind, Level};
use super::parse::{self, CONTINUE, Cf, EOF, SUCCESS, VarType};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Vertex,
    Pixel,
}

/// `struct shader_var`
#[derive(Clone, Debug, Default)]
pub struct SVar {
    pub ty: String,
    pub name: String,
    pub mapping: Option<String>,
    pub var_type: VarType,
    pub is_const: bool,
    pub is_uniform: bool,
    pub array_count: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SStruct {
    pub name: String,
    pub vars: Vec<SVar>,
}

#[derive(Clone, Debug, Default)]
pub struct SSampler {
    pub name: String,
    pub states: Vec<String>,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SFunc {
    pub name: String,
    pub ret: String,
    pub mapping: Option<String>,
    pub params: Vec<SVar>,
    /// Jeton `{` du corps.
    pub start: usize,
}

/// `struct shader_parser`
pub struct ShaderParser {
    pub cfp: Cf,
    pub params: Vec<SVar>,
    pub structs: Vec<SStruct>,
    pub samplers: Vec<SSampler>,
    pub funcs: Vec<SFunc>,
}

impl ShaderParser {
    /// `shader_parse`
    pub fn parse(text: &str, file: &str) -> Option<Self> {
        let cfp = Cf::parse(text, file, &[], &|_| None)?;
        let mut sp =
            ShaderParser { cfp, params: Vec::new(), structs: Vec::new(), samplers: Vec::new(), funcs: Vec::new() };
        while sp.cfp.kind() != Kind::None {
            if sp.cfp.is(";") || parse::is_ws(sp.cfp.cur()) {
                sp.cfp.i += 1;
            } else if sp.cfp.is("struct") {
                sp.parse_struct();
            } else if sp.cfp.is("sampler_state") {
                sp.parse_sampler_state();
            } else if sp.cfp.is("{") {
                sp.cfp.error("Unexpected code segment");
                sp.cfp.pass_pair(b'{', b'}');
            } else {
                sp.parse_other();
            }
        }
        Some(sp)
    }

    fn parse_sampler_state(&mut self) {
        let mut ss = SSampler::default();
        if self.cfp.next_name(&mut ss.name, "name", Some(";")) != SUCCESS {
            return;
        }
        if self.cfp.next_should_be("{", Some(";"), None) != SUCCESS {
            return;
        }
        let Some(mut peek) = self.cfp.peek() else { return };
        while !peek.is("}") {
            // `sp_parse_sampler_state_item`
            let mut state = String::new();
            let r = 'item: {
                let r = self.cfp.next_name(&mut state, "state name", Some(";"));
                if r != SUCCESS {
                    break 'item r;
                }
                let r = self.cfp.next_should_be("=", Some(";"), None);
                if r != SUCCESS {
                    break 'item r;
                }
                if !self.cfp.next_valid() {
                    break 'item EOF;
                }
                let value = self.cfp.text();
                let r = self.cfp.next_should_be(";", Some(";"), None);
                if r != SUCCESS {
                    break 'item r;
                }
                ss.states.push(state);
                ss.values.push(value);
                SUCCESS
            };
            if r == EOF {
                return;
            }
            match self.cfp.peek() {
                Some(t) => peek = t,
                None => return,
            }
        }
        if self.cfp.next_should_be("}", Some(";"), None) != SUCCESS {
            return;
        }
        if self.cfp.next_should_be(";", None, None) != SUCCESS {
            return;
        }
        self.samplers.push(ss);
    }

    fn parse_struct_var(&mut self, var: &mut SVar) -> i32 {
        use parse::{BREAK, UNEXPECTED_BREAK, UNEXPECTED_CONTINUE};
        let p = &mut self.cfp;
        if !p.next_valid() {
            return EOF;
        }
        if p.is(";") {
            return CONTINUE;
        }
        if p.is("}") {
            return BREAK;
        }
        let c = p.is_type(Kind::Name, "type name", Some(";"));
        if c != SUCCESS {
            return c;
        }
        var.ty = p.text();
        if !p.next_valid() {
            return EOF;
        }
        if p.is(";") {
            return UNEXPECTED_CONTINUE;
        }
        if p.is("}") {
            return UNEXPECTED_BREAK;
        }
        let c = p.is_type(Kind::Name, "variable name", Some(";"));
        if c != SUCCESS {
            return c;
        }
        var.name = p.text();
        if !p.next_valid() {
            return EOF;
        }
        if p.is(":") {
            if !p.next_valid() {
                return EOF;
            }
            if p.is(";") {
                return UNEXPECTED_CONTINUE;
            }
            if p.is("}") {
                return UNEXPECTED_BREAK;
            }
            let c = p.is_type(Kind::Name, "mapping name", Some(";"));
            if c != SUCCESS {
                return c;
            }
            var.mapping = Some(p.text());
            if !p.next_valid() {
                return EOF;
            }
        }
        if !p.is(";") {
            if !p.go_to_valid(";", Some("}")) {
                return EOF;
            }
            return CONTINUE;
        }
        SUCCESS
    }

    fn parse_struct(&mut self) {
        use parse::{BREAK, UNEXPECTED_BREAK, UNEXPECTED_CONTINUE};
        let mut ss = SStruct::default();
        if self.cfp.next_name(&mut ss.name, "name", Some(";")) != SUCCESS {
            return;
        }
        if self.cfp.next_should_be("{", Some(";"), None) != SUCCESS {
            return;
        }
        loop {
            let mut var = SVar::default();
            match self.parse_struct_var(&mut var) {
                UNEXPECTED_CONTINUE => {
                    self.cfp.syntax_error();
                    continue;
                }
                CONTINUE => continue,
                UNEXPECTED_BREAK => {
                    self.cfp.syntax_error();
                    break;
                }
                BREAK => break,
                EOF => return,
                _ => ss.vars.push(var),
            }
        }
        if self.cfp.next_should_be(";", None, None) != SUCCESS {
            return;
        }
        self.structs.push(ss);
    }

    fn parse_func_param(&mut self, var: &mut SVar) -> i32 {
        if !self.cfp.next_valid() {
            return EOF;
        }
        let mut kw = false;
        for (k, vt) in
            [("in", VarType::In), ("inout", VarType::InOut), ("out", VarType::Out), ("uniform", VarType::Uniform)]
        {
            if kw {
                break;
            }
            if self.cfp.keyword(k, &mut kw) == EOF {
                return EOF;
            }
            if kw {
                var.var_type = vt;
            }
        }
        let c = self.cfp.get_name(&mut var.ty, "type", Some(")"));
        if c != SUCCESS {
            return c;
        }
        let c = self.cfp.next_name(&mut var.name, "name", Some(")"));
        if c != SUCCESS {
            return c;
        }
        if !self.cfp.next_valid() {
            return EOF;
        }
        if self.cfp.is(":") {
            let mut m = String::new();
            let c = self.cfp.next_name(&mut m, "mapping specifier", Some(")"));
            if c != SUCCESS {
                return c;
            }
            var.mapping = Some(m);
            if !self.cfp.next_valid() {
                return EOF;
            }
        }
        SUCCESS
    }

    fn parse_function(&mut self, ty: String, name: String) {
        let mut f = SFunc { name, ret: ty, ..Default::default() };
        // `sp_parse_func_params`
        let Some(peek) = self.cfp.peek() else { return };
        if peek.first() == b')' {
            self.cfp.next_token();
        } else {
            loop {
                let mut var = SVar::default();
                if !self.cfp.is("(") && !self.cfp.is(",") {
                    self.cfp.syntax_error();
                }
                let c = self.parse_func_param(&mut var);
                if c != SUCCESS {
                    if c == CONTINUE {
                        break;
                    } else if c == EOF {
                        return;
                    }
                } else {
                    f.params.push(var);
                }
                if self.cfp.is(")") {
                    break;
                }
            }
        }
        if !self.cfp.next_valid() {
            return;
        }
        if self.cfp.is(":") {
            let mut m = String::new();
            if self.cfp.next_name(&mut m, "mapping", Some("{")) != SUCCESS {
                return;
            }
            f.mapping = Some(m);
            if !self.cfp.next_valid() {
                return;
            }
        }
        if !self.cfp.is("{") {
            self.cfp.expecting("{");
            return;
        }
        f.start = self.cfp.i;
        if !self.cfp.pass_pair(b'{', b'}') {
            return;
        }
        self.cfp.next_token();
        self.funcs.push(f);
    }

    fn parse_param(&mut self, ty: String, name: String, is_const: bool, is_uniform: bool) {
        let mut v = SVar { ty, name, is_const, is_uniform, ..Default::default() };
        if !self.cfp.is(";") {
            if self.cfp.is("[") {
                // `sp_parse_param_array`
                if !self.cfp.next_valid() {
                    return;
                }
                if self.cfp.kind() != Kind::Num || !parse::valid_int_str(&self.cfp.cur().text) {
                    return;
                }
                v.array_count = parse::strtol(&self.cfp.cur().text) as u32;
                if self.cfp.next_should_be("]", Some(";"), None) == EOF {
                    return;
                }
                if !self.cfp.next_valid() {
                    return;
                }
            }
            if self.cfp.is("=") {
                // Valeur par défaut d'un paramètre de shader : jamais écrite
                // par `ep_write_param`, passée.
                if !self.cfp.go_to(";", None) {
                    return;
                }
            }
            if !self.cfp.is(";") {
                return;
            }
        }
        self.params.push(v);
    }

    fn parse_other(&mut self) {
        let (mut is_const, mut is_uniform) = (false, false);
        loop {
            let c = self.cfp.keyword("const", &mut is_const);
            if c == EOF {
                return;
            } else if c == CONTINUE {
                continue;
            }
            let c = self.cfp.keyword("uniform", &mut is_uniform);
            if c == EOF {
                return;
            } else if c == CONTINUE {
                continue;
            }
            break;
        }
        let mut ty = String::new();
        if self.cfp.get_name(&mut ty, "type", Some(";")) != SUCCESS {
            return;
        }
        let mut name = String::new();
        if self.cfp.next_name(&mut name, "name", Some(";")) != SUCCESS {
            return;
        }
        if !self.cfp.next_valid() {
            return;
        }
        if self.cfp.is("(") {
            for (n, v) in [("const", is_const), ("uniform", is_uniform)] {
                if v {
                    self.cfp.add("'$1' keyword cannot be used with a function", Level::Error, Some(n));
                }
            }
            self.parse_function(ty, name);
        } else {
            self.parse_param(ty, name, is_const, is_uniform);
        }
    }

    pub fn getstruct(&self, n: &str) -> Option<&SStruct> {
        self.structs.iter().find(|s| s.name == n)
    }
}

/// Type GLSL d'un type HLSL d'OBS (`gl_write_type_n`).
pub fn gl_type(ty: &str) -> Option<&'static str> {
    Some(match ty {
        "float2" => "vec2",
        "float3" => "vec3",
        "float4" => "vec4",
        "int2" => "ivec2",
        "int3" => "ivec3",
        "int4" => "ivec4",
        "uint2" => "uvec2",
        "uint3" => "uvec3",
        "uint4" => "uvec4",
        "float3x3" => "mat3x3",
        "float3x4" => "mat3x4",
        "float4x4" => "mat4x4",
        "texture2d" | "texture_rect" => "texture2D",
        "texture3d" => "texture3D",
        "texture_cube" => "textureCube",
        _ => return None,
    })
}

fn sampler_ctor(ty: &str) -> &'static str {
    match ty {
        "texture3d" => "sampler3D",
        "texture_cube" => "samplerCube",
        _ => "sampler2D",
    }
}

fn gl_type_or(ty: &str) -> &str {
    gl_type(ty).unwrap_or(ty)
}

fn is_int_type(ty: &str) -> bool {
    matches!(ty, "int" | "uint" | "bool" | "int2" | "int3" | "int4" | "uint2" | "uint3" | "uint4")
}

/// Liaisons d'un shader : bloc des valeurs, textures et échantillonneurs.
pub trait Bindings {
    fn block(&self) -> u32;
    fn texture(&self, name: &str) -> u32;
    fn sampler(&self, name: &str) -> u32;
}

/// Entrée de sommet : correspondance (`POSITION`, `TEXCOORD0`…), type
/// GLSL et emplacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attrib {
    pub mapping: String,
    pub ty: String,
    pub location: u32,
}

/// Membre du bloc de valeurs (`std140`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub ty: String,
    pub offset: u32,
    pub size: u32,
    pub array: u32,
}

/// Shader traduit.
#[derive(Clone, Debug, Default)]
pub struct Translated {
    pub glsl: String,
    pub members: Vec<Member>,
    pub block_size: u32,
    pub textures: Vec<(String, String)>,
    pub samplers: Vec<SSampler>,
    pub inputs: Vec<Attrib>,
    pub uses_load: bool,
}

/// Taille et alignement `std140` d'un type.
fn std140(ty: &str) -> Option<(u32, u32)> {
    Some(match ty {
        "float" | "int" | "uint" | "bool" => (4, 4),
        "float2" | "int2" | "uint2" => (8, 8),
        "float3" | "int3" | "uint3" => (12, 16),
        "float4" | "int4" | "uint4" => (16, 16),
        "float3x3" => (48, 16),
        "float3x4" => (48, 16),
        "float4x4" => (64, 16),
        _ => return None,
    })
}

struct Writer<'a> {
    sp: &'a ShaderParser,
    stage: Stage,
    out: String,
    sincos: u32,
    uses_load: bool,
    input_loc: u32,
    output_loc: u32,
    inputs: Vec<Attrib>,
}

impl Writer<'_> {
    fn param(&self, name: &str) -> Option<&SVar> {
        self.sp.params.iter().find(|p| p.name == name)
    }
    fn sampler_known(&self, name: &str) -> bool {
        self.sp.samplers.iter().any(|s| s.name == name)
    }

    /// Le jeton `i` commence le dernier argument de l'appel en cours (pas de
    /// virgule avant la parenthèse fermante).
    fn last_arg(&self, i: usize) -> bool {
        self.call_end(i).is_some()
    }

    /// Position de la parenthèse qui ferme l'appel en cours, depuis le
    /// jeton `i` de son dernier argument ; aucune s'il en reste d'autres.
    fn call_end(&self, i: usize) -> Option<usize> {
        let mut depth = 0i32;
        let t = &self.sp.cfp.t;
        for (k, tok) in t.iter().enumerate().skip(i) {
            match &*tok.text {
                "(" | "[" => depth += 1,
                ")" | "]" if depth == 0 => return Some(k),
                ")" | "]" => depth -= 1,
                "," if depth == 0 => return None,
                _ => {}
            }
            if tok.kind == Kind::None {
                break;
            }
        }
        None
    }

    /// L'échantillonneur filtre de la même façon en réduction et en
    /// agrandissement, sans anisotropie : sur les textures du moteur (un
    /// seul niveau de mip), `Sample` y lit exactement le niveau 0.
    fn sampler_lod_free(&self, name: &str) -> bool {
        use super::Filter;
        self.sp.samplers.iter().find(|s| s.name == name).is_some_and(|s| {
            matches!(
                super::sampler_info(&s.states, &s.values).filter,
                Filter::Point | Filter::Linear | Filter::MinMagPointMipLinear | Filter::MinMagLinearMipPoint
            )
        })
    }

    fn write_var(&mut self, v: &SVar) {
        match v.var_type {
            VarType::InOut => self.out.push_str("inout "),
            VarType::Out => self.out.push_str("out "),
            _ => {}
        }
        self.out.push_str(gl_type_or(&v.ty));
        self.out.push(' ');
        self.out.push_str(&v.name);
    }

    /// `gl_write_storage_var`
    fn storage_var(&mut self, v: &SVar, input: bool, prefix: &str) {
        if let Some(st) = self.sp.getstruct(&v.ty) {
            let p = format!("{prefix}{}_", v.name);
            for m in st.vars.clone() {
                self.storage_var(&m, input, &p);
            }
            return;
        }
        let mapping = v.mapping.as_deref().unwrap_or("");
        if input && mapping == "VERTEXID" {
            return;
        }
        if mapping == "POSITION" {
            if !input && self.stage == Stage::Vertex {
                return;
            }
            if input && self.stage == Stage::Pixel {
                return;
            }
        }
        let loc = if input { &mut self.input_loc } else { &mut self.output_loc };
        let l = *loc;
        *loc += 1;
        // Les entiers passent sans interpolation (Direct3D les garde tels
        // quels).
        let varying = (input && self.stage == Stage::Pixel) || (!input && self.stage == Stage::Vertex);
        let flat = if varying && is_int_type(&v.ty) { "flat " } else { "" };
        self.out.push_str(&format!(
            "layout(location = {l}) {flat}{} {} {prefix}{};\n",
            if input { "in" } else { "out" },
            gl_type_or(&v.ty),
            v.name
        ));
        if input && self.stage == Stage::Vertex {
            self.inputs.push(Attrib { mapping: mapping.to_owned(), ty: v.ty.clone(), location: l });
        }
    }

    /// `gl_write_function_contents`
    fn contents(&mut self, i: &mut usize, end: Option<&str>) {
        let t = &self.sp.cfp.t;
        let tok = t[*i].clone();
        if tok.kind != Kind::Name {
            self.out.push_str(&tok.text);
        } else if !self.type_token(&tok.text) && !self.intrinsic(i) {
            self.name(&tok.text);
        }
        while self.sp.cfp.t[*i].kind != Kind::None {
            *i += 1;
            let tok = self.sp.cfp.t[*i].clone();
            if end.is_some_and(|e| tok.is(e)) {
                break;
            }
            if tok.kind == Kind::Name {
                if !self.type_token(&tok.text) && !self.intrinsic(i) {
                    self.name(&tok.text);
                }
            } else if tok.kind == Kind::Other {
                if tok.first() == b'{' {
                    self.contents(i, Some("}"));
                } else if tok.first() == b'(' {
                    self.contents(i, Some(")"));
                }
                let tok = self.sp.cfp.t[*i].clone();
                self.out.push_str(&tok.text);
            } else {
                self.out.push_str(&tok.text);
            }
        }
    }

    /// Nom : un `bool` du bloc est lu par `bool(…)`.
    fn name(&mut self, s: &str) {
        if self.param(s).is_some_and(|p| p.ty == "bool" && p.array_count == 0) {
            self.out.push_str(&format!("bool({s})"));
        } else {
            self.out.push_str(s);
        }
    }

    fn type_token(&mut self, s: &str) -> bool {
        match gl_type(s) {
            Some(g) => {
                self.out.push_str(g);
                true
            }
            None => false,
        }
    }

    /// Jeton suivant (`cf_next_token`) à partir de `i`.
    fn next(&self, i: &mut usize) -> bool {
        let t = &self.sp.cfp.t;
        if !matches!(t[*i].kind, Kind::SpaceTab | Kind::Newline | Kind::None) {
            *i += 1;
        }
        while matches!(t[*i].kind, Kind::SpaceTab | Kind::Newline) {
            *i += 1;
        }
        t[*i].kind != Kind::None
    }

    fn is(&self, i: usize, s: &str) -> bool {
        self.sp.cfp.t[i].is(s)
    }

    /// `gl_write_intrinsic`
    fn intrinsic(&mut self, p: &mut usize) -> bool {
        let name = self.sp.cfp.t[*p].text.clone();
        let mut i = *p;
        let written = match &*name {
            "atan2" => {
                self.out.push_str("atan");
                true
            }
            "ddx" => {
                self.out.push_str("dFdx");
                true
            }
            "ddy" => {
                self.out.push_str("dFdy");
                true
            }
            // `fmod` de HLSL (reste du côté de zéro), pas `mod` de GLSL.
            "fmod" => {
                self.out.push_str("obs_fmod");
                true
            }
            "frac" => {
                self.out.push_str("fract");
                true
            }
            // `dot(float, float)` : accepté par HLSL, pas par naga.
            "dot" => {
                self.out.push_str("obs_dot");
                true
            }
            "lerp" => {
                self.out.push_str("mix");
                true
            }
            // `pow(vecteur, scalaire)` accepté par HLSL.
            "pow" => {
                self.out.push_str("obs_pow");
                true
            }
            "rsqrt" => {
                self.out.push_str("inversesqrt");
                true
            }
            "mad" => self.mad(&mut i),
            "mul" => self.mul(&mut i),
            "saturate" => self.saturate(&mut i),
            "sincos" => self.sincos(&mut i),
            _ => match self.param(&name).cloned() {
                Some(v) if v.ty.starts_with("texture") => self.texture_code(&mut i, &v),
                _ => false,
            },
        };
        if written {
            *p = i;
        }
        written
    }

    fn mad(&mut self, i: &mut usize) -> bool {
        if !self.next(i) || !self.is(*i, "(") {
            return false;
        }
        self.out.push('(');
        self.contents(i, Some(","));
        self.out.push_str(") * (");
        self.next(i);
        self.contents(i, Some(","));
        self.out.push_str(") + (");
        self.next(i);
        self.contents(i, Some(")"));
        self.out.push_str("))");
        true
    }

    fn mul(&mut self, i: &mut usize) -> bool {
        if !self.next(i) || !self.is(*i, "(") {
            return false;
        }
        self.out.push('(');
        self.contents(i, Some(","));
        self.out.push_str(") * (");
        self.next(i);
        self.contents(i, Some(")"));
        self.out.push_str("))");
        true
    }

    fn sincos(&mut self, i: &mut usize) -> bool {
        if !self.next(i) || !self.is(*i, "(") {
            return false;
        }
        let var = format!("sincos_var_internal_{}", self.sincos);
        self.sincos += 1;
        self.out.push_str(&format!("float {var} = "));
        self.contents(i, Some(","));
        self.out.push_str("); ");
        if !self.next(i) {
            return false;
        }
        self.contents(i, Some(","));
        self.out.push_str(&format!(" = sin({var}); "));
        if !self.next(i) {
            return false;
        }
        self.contents(i, Some(")"));
        self.out.push_str(&format!(" = cos({var})"));
        true
    }

    fn saturate(&mut self, i: &mut usize) -> bool {
        if !self.next(i) || !self.is(*i, "(") {
            return false;
        }
        self.out.push_str("clamp");
        self.contents(i, Some(")"));
        self.out.push_str(", 0.0, 1.0)");
        true
    }

    /// `texture.Sample(sampler, uv)` → `texture(sampler2D(texture, sampler), uv)`.
    fn texture_code(&mut self, i: &mut usize, var: &SVar) -> bool {
        if !self.next(i) || !self.is(*i, ".") || !self.next(i) {
            return false;
        }
        let call = match &*self.sp.cfp.t[*i].text {
            "Sample" | "SampleBias" => "texture",
            "SampleGrad" => "textureGrad",
            "SampleLevel" => "textureLod",
            "Load" => {
                if !self.next(i) || !self.is(*i, "(") {
                    return false;
                }
                self.uses_load = true;
                let f = if var.ty == "texture3d" { "obs_load_3d" } else { "obs_load_2d" };
                self.out.push_str(&format!("{f}({}, ", var.name));
                if !self.next(i) {
                    return false;
                }
                self.contents(i, Some(")"));
                self.out.push(')');
                return true;
            }
            _ => return false,
        };
        if !self.next(i) || !self.is(*i, "(") {
            return false;
        }
        if !self.next(i) {
            return false;
        }
        let sampler = self.sp.cfp.t[*i].text.to_string();
        if !self.sampler_known(&sampler) {
            return false;
        }
        if !self.next(i) || !self.is(*i, ",") {
            return false;
        }
        // Dans un shader de sommets, `Sample` lit le niveau 0 (Direct3D le
        // refuse sans niveau ; naga n'y accepte pas les dérivées). Dans un
        // shader de pixels aussi quand c'est le même résultat (un seul
        // niveau de mip, même filtre dans les deux sens) : sans dérivées,
        // FXC (DX12) compile les boucles à nombre de tours variable qui
        // échantillonnent (`drop_shadow.shader`), comme le fait OBS.
        let lod0 = call == "texture"
            && (self.stage == Stage::Vertex || (self.sampler_lod_free(&sampler) && self.last_arg(*i + 1)));
        let call = if lod0 { "textureLod" } else { call };
        self.out.push_str(&format!("{call}({}({}, {sampler}), ", sampler_ctor(&var.ty), var.name));
        if !self.next(i) {
            return false;
        }
        let end = if lod0 { self.call_end(*i) } else { None };
        self.contents(i, Some(")"));
        // `contents` s'arrête à la parenthèse d'un groupe qui ouvre
        // l'argument (`(a + b) / c`) : la suite, jusqu'à la vraie fin, avant
        // le niveau de mip.
        if let Some(end) = end {
            while *i < end {
                self.out.push(')');
                if !self.next(i) {
                    return false;
                }
                if *i < end {
                    self.contents(i, Some(")"));
                }
            }
        }
        self.out.push_str(if lod0 { ", 0.0)" } else { ")" });
        true
    }

    /// `gl_write_main_storage_assign`
    fn main_assign(&mut self, v: &SVar, dst: Option<&str>, src: Option<&str>, input: bool) {
        let (l, r) = if input { ('.', '_') } else { ('_', '.') };
        let dst_copy = match dst {
            Some(d) => format!("{d}{l}{}", v.name),
            None => format!("\t{}", v.name),
        };
        if let Some(st) = self.sp.getstruct(&v.ty) {
            let src_copy = format!("{}{}{r}", src.unwrap_or(""), v.name);
            for m in st.vars.clone() {
                self.main_assign(&m, Some(&dst_copy), Some(&src_copy), input);
            }
            return;
        }
        let mapping = v.mapping.as_deref().unwrap_or("");
        if input || self.stage != Stage::Vertex || mapping != "POSITION" {
            self.out.push_str(&dst_copy);
            self.out.push_str(" = ");
            if input && mapping == "VERTEXID" {
                self.out.push_str("uint(gl_VertexIndex)");
            } else if input && self.stage == Stage::Pixel && mapping == "POSITION" {
                self.out.push_str("gl_FragCoord");
            } else {
                self.out.push_str(src.unwrap_or(""));
                self.out.push_str(&v.name);
            }
            self.out.push_str(";\n");
        }
        if !input && self.stage == Stage::Vertex && mapping == "POSITION" {
            self.out.push_str(&format!("\tgl_Position = {}{};\n", src.unwrap_or(""), v.name));
        }
    }
}

/// `gl_shader_buildstring` : `Err` avec le message d'OBS.
pub fn translate(sp: &ShaderParser, stage: Stage, binds: &dyn Bindings) -> Result<Translated, String> {
    let Some(main) = sp.funcs.iter().find(|f| f.name == "main").cloned() else {
        return Err("function 'main' not found".into());
    };
    let mut w = Writer {
        sp,
        stage,
        out: String::new(),
        sincos: 0,
        uses_load: false,
        input_loc: 0,
        output_loc: 0,
        inputs: Vec::new(),
    };
    w.out.push_str("#version 450\n\n");
    w.out.push_str("const bool obs_glsl_compile = false;\n\n");
    for t in ["float", "vec2", "vec3", "vec4"] {
        let dot = if t == "float" { "a * b" } else { "dot(a, b)" };
        w.out.push_str(&format!("float obs_dot({t} a, {t} b)\n{{\n\treturn {dot};\n}}\n\n"));
        w.out.push_str(&format!("{t} obs_fmod({t} x, {t} y)\n{{\n\treturn x - y * trunc(x / y);\n}}\n\n"));
        w.out.push_str(&format!("{t} obs_pow({t} x, {t} y)\n{{\n\treturn pow(x, y);\n}}\n\n"));
        if t != "float" {
            w.out.push_str(&format!("{t} obs_fmod({t} x, float y)\n{{\n\treturn x - y * trunc(x / y);\n}}\n\n"));
            w.out.push_str(&format!("{t} obs_pow({t} x, float y)\n{{\n\treturn pow(x, {t}(y));\n}}\n\n"));
        }
    }
    // Paramètres : textures liées une à une, le reste dans un bloc `std140`
    // (les globales de HLSL sont des constantes du shader).
    let mut tr = Translated::default();
    let mut members = String::new();
    let mut offset = 0u32;
    let mut textures = String::new();
    for p in &sp.params {
        if p.ty.starts_with("texture") {
            let b = binds.texture(&p.name);
            textures.push_str(&format!("layout(set = 0, binding = {b}) uniform {} {};\n", gl_type_or(&p.ty), p.name));
            tr.textures.push((p.name.clone(), p.ty.clone()));
            continue;
        }
        let Some((size, align)) = std140(&p.ty) else {
            return Err(format!("unsupported parameter type '{}' for '{}'", p.ty, p.name));
        };
        let (size, align) =
            if p.array_count > 0 { (size.div_ceil(16) * 16 * p.array_count, 16) } else { (size, align) };
        offset = offset.div_ceil(align) * align;
        tr.members.push(Member { name: p.name.clone(), ty: p.ty.clone(), offset, size, array: p.array_count });
        offset += size;
        let arr = if p.array_count > 0 { format!("[{}]", p.array_count) } else { String::new() };
        // `bool` n'est pas partageable avec le processeur : `uint`, lu
        // par `bool(…)` dans le code.
        let gty = if p.ty == "bool" { "uint" } else { gl_type_or(&p.ty) };
        members.push_str(&format!("\t{gty} {}{arr};\n", p.name));
    }
    tr.block_size = offset.div_ceil(16) * 16;
    if !members.is_empty() {
        let stage_name = if stage == Stage::Vertex { "vs" } else { "ps" };
        w.out.push_str(&format!(
            "layout(set = 0, binding = {}, std140) uniform obs_params_{stage_name}\n{{\n{members}}};\n\n",
            binds.block()
        ));
    }
    w.out.push_str(&textures);
    for s in &sp.samplers {
        w.out.push_str(&format!("layout(set = 0, binding = {}) uniform sampler {};\n", binds.sampler(&s.name), s.name));
    }
    tr.samplers = sp.samplers.clone();
    w.out.push('\n');
    // Entrées et sorties.
    for v in &main.params {
        w.storage_var(v, true, "inputval_");
    }
    w.out.push('\n');
    let out_var =
        SVar { ty: main.ret.clone(), name: "outputval".into(), mapping: main.mapping.clone(), ..Default::default() };
    // Pixel qui rend une structure (`SV_TARGET0`, `SV_TARGET1`…) : Direct3D
    // range ses membres dans les cibles qui suivent la sémantique de la
    // fonction ; OBS n'en attache qu'une, qui reçoit le premier membre.
    let target0 = match sp.getstruct(&main.ret) {
        Some(st) if stage == Stage::Pixel => {
            st.vars.first().filter(|m| sp.getstruct(&m.ty).is_none()).map(|m| (m.name.clone(), m.ty.clone()))
        }
        _ => None,
    };
    match &target0 {
        Some((m, ty)) => w.out.push_str(&format!("layout(location = 0) out {} outputval_{m};\n", gl_type_or(ty))),
        None => w.storage_var(&out_var, false, ""),
    }
    w.out.push('\n');
    for st in &sp.structs {
        w.out.push_str(&format!("struct {} {{\n", st.name));
        for v in &st.vars {
            w.out.push('\t');
            w.write_var(v);
            w.out.push_str(";\n");
        }
        w.out.push_str("};\n\n");
    }
    let mut body = std::mem::take(&mut w.out);
    for f in &sp.funcs {
        w.out.push_str(gl_type_or(&f.ret));
        w.out.push(' ');
        w.out.push_str(if f.name == "main" { "_main_wrap" } else { &f.name });
        w.out.push('(');
        for (i, p) in f.params.iter().enumerate() {
            if i > 0 {
                w.out.push_str(", ");
            }
            w.write_var(p);
        }
        w.out.push_str(")\n");
        let mut i = f.start;
        w.contents(&mut i, Some("}"));
        w.out.push_str("}\n\n");
    }
    // `gl_write_main`
    w.out.push_str("void main(void)\n{\n");
    for p in &main.params {
        w.out.push_str(&format!("\t{} {};\n", gl_type_or(&p.ty), p.name));
    }
    // Sommet qui rend directement `POSITION` : pas de sortie déclarée.
    let vs_pos = stage == Stage::Vertex && main.mapping.as_deref() == Some("POSITION");
    if main.mapping.is_none() || vs_pos || target0.is_some() {
        w.out.push_str(&format!("\t{} outputval;\n\n", gl_type_or(&main.ret)));
    }
    for p in &main.params {
        w.main_assign(p, None, Some("inputval_"), true);
    }
    w.out.push_str("\n\toutputval = _main_wrap(");
    for (i, p) in main.params.iter().enumerate() {
        if i > 0 {
            w.out.push_str(", ");
        }
        w.out.push_str(&p.name);
    }
    w.out.push_str(");\n");
    if let Some((m, _)) = &target0 {
        w.out.push_str(&format!("\n\toutputval_{m} = outputval.{m};\n"));
    } else if main.mapping.is_none() {
        w.out.push('\n');
        w.main_assign(&out_var, None, None, false);
    } else if vs_pos {
        w.out.push_str("\tgl_Position = outputval;\n");
    }
    w.out.push_str("}\n");
    if w.uses_load {
        body.push_str("layout(set = 0, binding = 999) uniform sampler obs_load_sampler;\n");
        body.push_str("vec4 obs_load_2d(texture2D t, ivec3 p)\n{\n\treturn texelFetch(sampler2D(t, obs_load_sampler), p.xy, p.z);\n}\n\n");
        body.push_str("vec4 obs_load_3d(texture3D t, ivec4 p)\n{\n\treturn texelFetch(sampler3D(t, obs_load_sampler), p.xyz, p.w);\n}\n\n");
    }
    body.push_str(&w.out);
    tr.glsl = fix_syntax(&body);
    tr.inputs = w.inputs;
    tr.uses_load = w.uses_load;
    Ok(tr)
}

/// Mots réservés du GLSL 4.50 (lu par naga) qu'un shader HLSL ou GLSL 3.30
/// peut prendre pour nom : renommés partout.
const RESERVED: [&str; 14] = [
    "sample",
    "patch",
    "subroutine",
    "buffer",
    "shared",
    "coherent",
    "volatile",
    "restrict",
    "readonly",
    "writeonly",
    "precise",
    "resource",
    "partition",
    "active",
];

/// Types GLSL qu'un transtypage à la C de HLSL peut nommer.
const CAST_TYPES: [&str; 20] = [
    "int", "uint", "float", "bool", "vec2", "vec3", "vec4", "ivec2", "ivec3", "ivec4", "uvec2", "uvec3", "uvec4",
    "bvec2", "bvec3", "bvec4", "mat2", "mat3", "mat4", "double",
];

fn ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Fin de la parenthèse (ou du crochet) ouverte en `open`.
fn matching(b: &[u8], open: usize) -> Option<usize> {
    let (o, c) = (b[open], if b[open] == b'(' { b')' } else { b']' });
    let mut depth = 0usize;
    for (k, &x) in b.iter().enumerate().skip(open) {
        if x == o {
            depth += 1;
        } else if x == c {
            depth -= 1;
            if depth == 0 {
                return Some(k);
            }
        }
    }
    None
}

/// Écarts de syntaxe entre le HLSL d'OBS et le GLSL que naga lit, réglés
/// dans le texte produit : mots réservés renommés, transtypages `(int)x`
/// en `int(x)`, condition d'un `for` entre parenthèses (naga y prend
/// `float(x) < n` pour une déclaration).
pub fn fix_syntax(glsl: &str) -> String {
    let b = glsl.as_bytes();
    let mut out = String::with_capacity(glsl.len() + 64);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if ident_char(c) && (i == 0 || !ident_char(b[i - 1])) {
            let end = (i..b.len()).find(|&k| !ident_char(b[k])).unwrap_or(b.len());
            let word = &glsl[i..end];
            if RESERVED.contains(&word) {
                out.push_str("obs_kw_");
                out.push_str(word);
                i = end;
                continue;
            }
            if word == "for" {
                let open = (end..b.len()).find(|&k| !b[k].is_ascii_whitespace());
                if let Some(open) = open.filter(|&k| b[k] == b'(')
                    && let Some(close) = matching(b, open)
                {
                    let inner = &glsl[open + 1..close];
                    let mut parts = Vec::new();
                    let (mut depth, mut start) = (0i32, 0usize);
                    for (k, ch) in inner.bytes().enumerate() {
                        match ch {
                            b'(' | b'[' => depth += 1,
                            b')' | b']' => depth -= 1,
                            b';' if depth == 0 => {
                                parts.push(&inner[start..k]);
                                start = k + 1;
                            }
                            _ => {}
                        }
                    }
                    parts.push(&inner[start..]);
                    if parts.len() == 3 && !parts[1].trim().is_empty() {
                        out.push_str(&glsl[i..=open]);
                        out.push_str(&fix_syntax(parts[0]));
                        out.push_str("; (");
                        out.push_str(&fix_syntax(parts[1].trim()));
                        out.push_str(");");
                        out.push_str(&fix_syntax(parts[2]));
                        out.push(')');
                        i = close + 1;
                        continue;
                    }
                }
            }
            out.push_str(word);
            i = end;
            continue;
        }
        if c == b'(' {
            // `(type)opérande` : ni appel (`f(int)`), ni groupe ordinaire.
            let prev = out.trim_end().bytes().last();
            let call = prev.is_some_and(|p| ident_char(p) || p == b')' || p == b']');
            let ty_start = (i + 1..b.len()).find(|&k| !b[k].is_ascii_whitespace()).unwrap_or(b.len());
            let ty_end = (ty_start..b.len()).find(|&k| !ident_char(b[k])).unwrap_or(b.len());
            let ty = &glsl[ty_start..ty_end];
            let close = (ty_end..b.len()).find(|&k| !b[k].is_ascii_whitespace());
            if !call
                && CAST_TYPES.contains(&ty)
                && let Some(close) = close.filter(|&k| b[k] == b')')
                && let Some(op) = (close + 1..b.len()).find(|&k| !b[k].is_ascii_whitespace())
                && (ident_char(b[op]) || b[op] == b'(')
            {
                // Opérande : groupe, nom ou nombre, puis appels, indices
                // et membres.
                let mut k = if b[op] == b'(' {
                    matching(b, op).map_or(b.len(), |m| m + 1)
                } else {
                    (op..b.len()).find(|&k| !(ident_char(b[k]) || b[k] == b'.')).unwrap_or(b.len())
                };
                loop {
                    match b.get(k) {
                        Some(b'(') | Some(b'[') => k = matching(b, k).map_or(b.len(), |m| m + 1),
                        Some(b'.') => k = (k + 1..b.len()).find(|&j| !ident_char(b[j])).unwrap_or(b.len()),
                        _ => break,
                    }
                }
                out.push_str(ty);
                out.push('(');
                out.push_str(&fix_syntax(&glsl[op..k]));
                out.push(')');
                i = k;
                continue;
            }
        }
        out.push(c as char);
        i += 1;
    }
    out
}

#[cfg(test)]
mod syntax_tests {
    use super::fix_syntax;

    #[test]
    fn syntaxe_hlsl_pour_naga() {
        assert_eq!(fix_syntax("vec4 sample = s; f(sample.x);"), "vec4 obs_kw_sample = s; f(obs_kw_sample.x);");
        assert_eq!(fix_syntax("sample_average(a)"), "sample_average(a)");
        assert_eq!(
            fix_syntax("int p = (int)round(pos.x) + (float)a.b[2];"),
            "int p = int(round(pos.x)) + float(a.b[2]);"
        );
        assert_eq!(fix_syntax("x = (int)(a + b) * 2;"), "x = int((a + b)) * 2;");
        assert_eq!(fix_syntax("f(int) (x) (a)"), "f(int) (x) (a)");
        assert_eq!(fix_syntax("for(int x = 1;float(x)<n ;x++){"), "for(int x = 1; (float(x)<n);x++){");
        assert_eq!(fix_syntax("for(;;){"), "for(;;){");
        assert_eq!(fix_syntax("for (int i = 0; i < 3; i++)"), "for (int i = 0; (i < 3); i++)");
    }
}
