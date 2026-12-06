//! `cf-parser.h` et `effect-parser.c` : paramètres, structures,
//! échantillonneurs, fonctions et techniques d'un effet, puis le texte du
//! shader de chaque passe (`ep_makeshaderstring`).

use super::lexer::{self, Kind, Level, Message, Token};

pub const SUCCESS: i32 = 0;
pub const EOF: i32 = -1;
pub const CONTINUE: i32 = -2;
pub const BREAK: i32 = -3;
pub const UNEXPECTED_CONTINUE: i32 = -4;
pub const UNEXPECTED_BREAK: i32 = -5;

/// `struct cf_parser`
pub struct Cf {
    pub t: Vec<Token>,
    pub i: usize,
    pub errors: Vec<Message>,
}

impl Cf {
    /// `cf_parser_parse` : jetons, préprocesseur ; `None` pour un
    /// commentaire non fermé.
    pub fn parse(text: &str, file: &str, defines: &[&str], read: lexer::Reader) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let (toks, ok) = lexer::lex(text, file);
        if !ok {
            return None;
        }
        let mut pp = lexer::Pre::new(file, read);
        for d in defines {
            pp.add_name(d);
        }
        pp.run(&toks);
        Some(Cf { t: pp.out, i: 0, errors: pp.errors })
    }

    pub fn cur(&self) -> &Token {
        &self.t[self.i]
    }
    pub fn kind(&self) -> Kind {
        self.t[self.i].kind
    }
    pub fn is(&self, s: &str) -> bool {
        self.t[self.i].is(s)
    }
    pub fn text(&self) -> String {
        self.t[self.i].text.to_string()
    }

    pub fn add(&mut self, msg: &str, level: Level, v: Option<&str>) {
        let t = &self.t[self.i];
        let text = match v {
            Some(v) => lexer::fmt(msg, v),
            None => msg.to_owned(),
        };
        self.errors.push(Message { file: t.file.clone(), row: t.row, col: t.col, text, level });
    }
    pub fn error(&mut self, msg: &str) {
        self.add(msg, Level::Error, None);
    }
    pub fn expecting(&mut self, what: &str) {
        self.add("Expected '$1'", Level::Error, Some(what));
    }
    pub fn syntax_error(&mut self) {
        self.error("Syntax error");
    }
    pub fn has_errors(&self) -> bool {
        self.errors.iter().any(|e| e.level == Level::Error)
    }

    pub fn next_token(&mut self) -> bool {
        let k = self.kind();
        if k != Kind::SpaceTab && k != Kind::Newline && k != Kind::None {
            self.i += 1;
        }
        while matches!(self.kind(), Kind::SpaceTab | Kind::Newline) {
            self.i += 1;
        }
        self.kind() != Kind::None
    }
    pub fn next_valid(&mut self) -> bool {
        if !self.next_token() {
            self.error("Unexpected EOF");
            return false;
        }
        true
    }
    pub fn go_to(&mut self, a: &str, b: Option<&str>) -> bool {
        while self.next_token() {
            if self.is(a) || b.is_some_and(|b| self.is(b)) {
                return true;
            } else if self.cur().first() == b'{' && !self.pass_pair(b'{', b'}') {
                break;
            }
        }
        false
    }
    pub fn go_to_valid(&mut self, a: &str, b: Option<&str>) -> bool {
        if !self.go_to(a, b) {
            self.error("Unexpected EOF");
            return false;
        }
        true
    }
    pub fn next_should_be(&mut self, s: &str, g1: Option<&str>, g2: Option<&str>) -> i32 {
        if !self.next_token() {
            self.error("Unexpected EOF");
            return EOF;
        } else if self.is(s) {
            return SUCCESS;
        }
        if let Some(g1) = g1
            && !self.go_to(g1, g2)
        {
            return EOF;
        }
        self.expecting(s);
        CONTINUE
    }
    pub fn peek(&mut self) -> Option<Token> {
        let i = self.i;
        let ok = self.next_token();
        let t = self.cur().clone();
        self.i = i;
        if !ok {
            self.error("Unexpected EOF");
            return None;
        }
        Some(t)
    }
    pub fn is_type(&mut self, k: Kind, expected: &str, goto: Option<&str>) -> i32 {
        if self.kind() != k {
            self.expecting(expected);
            if let Some(g) = goto
                && !self.go_to_valid(g, None)
            {
                return EOF;
            }
            return CONTINUE;
        }
        SUCCESS
    }
    pub fn get_name(&mut self, dst: &mut String, name: &str, goto: Option<&str>) -> i32 {
        let c = self.is_type(Kind::Name, name, goto);
        if c != SUCCESS {
            return c;
        }
        *dst = self.text();
        SUCCESS
    }
    pub fn next_name(&mut self, dst: &mut String, name: &str, goto: Option<&str>) -> i32 {
        if !self.next_valid() {
            return EOF;
        }
        self.get_name(dst, name, goto)
    }
    /// `cf_pass_pair`
    pub fn pass_pair(&mut self, open: u8, close: u8) -> bool {
        if self.kind() != Kind::Other || self.cur().first() != open {
            return self.kind() != Kind::None;
        }
        self.i += 1;
        while self.kind() != Kind::None {
            let c = self.cur().first();
            if c == open {
                if !self.pass_pair(open, close) {
                    break;
                }
                continue;
            } else if c == close {
                self.i += 1;
                return true;
            }
            self.i += 1;
        }
        false
    }
    /// `sp_check_for_keyword` / `ep_check_for_keyword`
    pub fn keyword(&mut self, kw: &str, val: &mut bool) -> i32 {
        if self.is(kw) {
            if !self.next_valid() {
                return EOF;
            }
            if *val {
                self.add("'$1' keyword already specified", Level::Warning, Some(kw));
            }
            *val = true;
            return CONTINUE;
        }
        SUCCESS
    }
}

pub fn is_ws(t: &Token) -> bool {
    matches!(t.first(), b' ' | b'\r' | b'\t' | b'\n')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VarType {
    #[default]
    In,
    InOut,
    Out,
    Uniform,
}

/// `struct ep_var`
#[derive(Clone, Debug, Default)]
pub struct Var {
    pub ty: String,
    pub name: String,
    pub mapping: Option<String>,
    pub var_type: VarType,
}

/// `struct ep_param`
#[derive(Clone, Debug, Default)]
pub struct Param {
    pub ty: String,
    pub name: String,
    pub is_property: bool,
    pub is_const: bool,
    pub is_uniform: bool,
    pub is_texture: bool,
    pub array_count: u32,
    pub default: Vec<u8>,
    pub annotations: Vec<Param>,
    written: bool,
}

impl Param {
    fn new(ty: String, name: String, is_property: bool, is_const: bool, is_uniform: bool) -> Self {
        let is_texture = ty.starts_with("texture");
        Param { ty, name, is_property, is_const, is_uniform, is_texture, ..Default::default() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Struct {
    pub name: String,
    pub vars: Vec<Var>,
    written: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Sampler {
    pub name: String,
    pub states: Vec<String>,
    pub values: Vec<String>,
    written: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Func {
    pub name: String,
    pub ret_type: String,
    pub mapping: Option<String>,
    pub contents: String,
    pub params: Vec<Var>,
    func_deps: Vec<String>,
    struct_deps: Vec<String>,
    param_deps: Vec<String>,
    sampler_deps: Vec<String>,
    written: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Pass {
    pub name: Option<String>,
    pub vertex: Vec<Token>,
    pub pixel: Vec<Token>,
}

#[derive(Clone, Debug, Default)]
pub struct Technique {
    pub name: String,
    pub passes: Vec<Pass>,
}

/// `struct effect_parser`
pub struct EffectParser {
    pub cfp: Cf,
    pub params: Vec<Param>,
    pub structs: Vec<Struct>,
    pub funcs: Vec<Func>,
    pub samplers: Vec<Sampler>,
    pub techniques: Vec<Technique>,
}

impl EffectParser {
    fn getparam(&self, n: &str) -> Option<usize> {
        self.params.iter().position(|p| p.name == n)
    }
    fn getstruct(&self, n: &str) -> Option<usize> {
        self.structs.iter().position(|p| p.name == n)
    }
    fn getsampler(&self, n: &str) -> Option<usize> {
        self.samplers.iter().position(|p| p.name == n)
    }
    fn getfunc(&self, n: &str) -> Option<usize> {
        self.funcs.iter().position(|p| p.name == n)
    }

    /// `ep_parse` (sans la compilation des passes).
    pub fn parse(cfp: Cf) -> Self {
        let mut ep = EffectParser {
            cfp,
            params: Vec::new(),
            structs: Vec::new(),
            funcs: Vec::new(),
            samplers: Vec::new(),
            techniques: Vec::new(),
        };
        while ep.cfp.kind() != Kind::None {
            if ep.cfp.is(";") || is_ws(ep.cfp.cur()) {
                ep.cfp.i += 1;
            } else if ep.cfp.is("struct") {
                ep.parse_struct();
            } else if ep.cfp.is("technique") {
                ep.parse_technique();
            } else if ep.cfp.is("sampler_state") {
                ep.parse_sampler_state();
            } else if ep.cfp.is("{") {
                ep.cfp.error("Unexpected code segment");
                ep.cfp.pass_pair(b'{', b'}');
            } else {
                ep.parse_other();
            }
        }
        ep
    }

    fn parse_struct_var(&mut self, var: &mut Var) -> i32 {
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
        let mut st = Struct::default();
        if self.cfp.next_name(&mut st.name, "name", Some(";")) != SUCCESS {
            return;
        }
        if self.cfp.next_should_be("{", Some(";"), None) != SUCCESS {
            return;
        }
        loop {
            let mut var = Var::default();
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
                _ => st.vars.push(var),
            }
        }
        if self.cfp.next_should_be(";", None, None) != SUCCESS {
            return;
        }
        self.structs.push(st);
    }

    fn parse_annotation_var(&mut self, var: &mut Param) -> i32 {
        let p = &mut self.cfp;
        if !p.next_valid() {
            return EOF;
        }
        if p.is(";") {
            return CONTINUE;
        }
        if p.is(">") {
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
            p.expecting("variable name");
            return UNEXPECTED_CONTINUE;
        }
        if p.is(">") {
            p.expecting("variable name");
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
        if p.is(":") || p.is(">") {
            p.expecting("= or ;");
            return UNEXPECTED_BREAK;
        } else if p.is("=") {
            // `ep_param_init` a vu un type vide : `is_texture` reste faux.
            if !self.parse_param_assign(var) {
                self.cfp.expecting("assignment value");
                return UNEXPECTED_BREAK;
            }
        }
        let p = &mut self.cfp;
        if !p.is(";") {
            if !p.go_to_valid(";", Some(">")) {
                p.expecting("; or >");
                return EOF;
            }
            return CONTINUE;
        }
        SUCCESS
    }

    fn parse_annotations(&mut self, out: &mut Vec<Param>) -> bool {
        if !self.cfp.is("<") {
            self.cfp.expecting("<");
            return false;
        }
        loop {
            let mut var = Param::new(String::new(), String::new(), false, false, false);
            match self.parse_annotation_var(&mut var) {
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
                EOF => return false,
                _ => out.push(var),
            }
        }
        if !self.cfp.is(">") {
            self.cfp.expecting(">");
            return false;
        }
        self.cfp.next_valid()
    }

    fn parse_pass_command(&mut self, pass: &mut Pass) -> i32 {
        let p = &mut self.cfp;
        if !p.next_valid() {
            return EOF;
        }
        let vertex = if p.is("vertex_shader") || p.is("vertex_program") {
            true
        } else if p.is("pixel_shader") || p.is("pixel_program") {
            false
        } else {
            p.syntax_error();
            if !p.go_to_valid(";", Some("}")) {
                return EOF;
            }
            return CONTINUE;
        };
        if p.next_should_be("=", Some(";"), Some("}")) != SUCCESS {
            return CONTINUE;
        }
        if !p.next_valid() {
            return EOF;
        }
        if p.is("compile") {
            p.add("compile keyword not necessary", Level::Warning, None);
            if !p.next_valid() {
                return EOF;
            }
        }
        // `ep_parse_pass_command_call`
        let mut call = Vec::new();
        while !p.is(";") {
            if p.is("}") {
                p.expecting(";");
                return CONTINUE;
            }
            call.push(p.cur().clone());
            if !p.next_valid() {
                return EOF;
            }
        }
        call.push(p.cur().clone());
        let mut end = p.cur().clone();
        end.kind = Kind::None;
        end.text = std::rc::Rc::from("");
        call.push(end);
        if vertex {
            pass.vertex = call;
        } else {
            pass.pixel = call;
        }
        SUCCESS
    }

    fn parse_pass(&mut self, pass: &mut Pass) -> i32 {
        if !self.cfp.is("pass") {
            return UNEXPECTED_CONTINUE;
        }
        if !self.cfp.next_valid() {
            return EOF;
        }
        if !self.cfp.is("{") {
            pass.name = Some(self.cfp.text());
            if !self.cfp.next_valid() {
                return EOF;
            }
        }
        let Some(mut peek) = self.cfp.peek() else { return EOF };
        while !peek.is("}") {
            let r = self.parse_pass_command(pass);
            if r < 0 && r != CONTINUE {
                return r;
            }
            match self.cfp.peek() {
                Some(t) => peek = t,
                None => return EOF,
            }
        }
        self.cfp.next_token();
        SUCCESS
    }

    fn parse_technique(&mut self) {
        let mut tech = Technique::default();
        if self.cfp.next_name(&mut tech.name, "name", Some(";")) != SUCCESS {
            self.cfp.next_token();
            return;
        }
        if !self.cfp.next_valid() {
            return;
        }
        if !self.cfp.is("{") {
            if !self.cfp.go_to(";", None) {
                self.cfp.expecting(";");
                return;
            }
            self.cfp.expecting("{");
            self.cfp.next_token();
            return;
        }
        if !self.cfp.next_valid() {
            self.cfp.next_token();
            return;
        }
        while !self.cfp.is("}") {
            let mut pass = Pass::default();
            match self.parse_pass(&mut pass) {
                UNEXPECTED_CONTINUE => {
                    if !self.cfp.go_to("}", None) {
                        self.cfp.next_token();
                        return;
                    }
                    continue;
                }
                EOF => {
                    self.cfp.next_token();
                    return;
                }
                _ => {}
            }
            tech.passes.push(pass);
            if !self.cfp.next_valid() {
                self.cfp.next_token();
                return;
            }
        }
        self.cfp.next_token();
        self.techniques.push(tech);
    }

    fn parse_sampler_state(&mut self) {
        let mut s = Sampler::default();
        if self.cfp.next_name(&mut s.name, "name", Some(";")) != SUCCESS {
            return;
        }
        if self.cfp.next_should_be("{", Some(";"), None) != SUCCESS {
            return;
        }
        let Some(mut peek) = self.cfp.peek() else { return };
        while !peek.is("}") {
            // `ep_parse_sampler_state_item`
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
                let mut value = String::new();
                loop {
                    if !self.cfp.next_valid() {
                        return;
                    }
                    if self.cfp.cur().first() == b';' {
                        break;
                    }
                    value.push_str(&self.cfp.cur().text);
                }
                if !value.is_empty() {
                    s.states.push(state);
                    s.values.push(value);
                }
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
        self.samplers.push(s);
    }

    fn parse_func_param(&mut self, func: &mut Func, var: &mut Var) -> i32 {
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
        if self.getstruct(&var.ty).is_some() {
            func.struct_deps.push(var.ty.clone());
        } else if self.getsampler(&var.ty).is_some() {
            func.sampler_deps.push(var.ty.clone());
        }
        SUCCESS
    }

    fn parse_func_params(&mut self, func: &mut Func) -> bool {
        let Some(peek) = self.cfp.peek() else { return false };
        if peek.first() == b')' {
            self.cfp.next_token();
            return true;
        }
        loop {
            let mut var = Var::default();
            if !self.cfp.is("(") && !self.cfp.is(",") {
                self.cfp.syntax_error();
            }
            let c = self.parse_func_param(func, &mut var);
            if c != SUCCESS {
                if c == CONTINUE {
                    return true;
                } else if c == EOF {
                    return false;
                }
            } else {
                func.params.push(var);
            }
            if self.cfp.is(")") {
                break;
            }
        }
        true
    }

    fn parse_func_contents(&mut self, func: &mut Func) -> bool {
        let mut braces = 1;
        func.contents.push_str(&self.cfp.cur().text);
        while braces > 0 {
            let was_none = self.cfp.kind() == Kind::None;
            self.cfp.i += 1;
            if was_none {
                return false;
            }
            let k = self.cfp.kind();
            if k == Kind::SpaceTab || k == Kind::Newline {
            } else if self.cfp.is("{") {
                braces += 1;
            } else if self.cfp.is("}") {
                braces -= 1;
            } else {
                let name = self.cfp.text();
                if let Some(s) = self.getstruct(&name) {
                    func.struct_deps.push(self.structs[s].name.clone());
                } else if let Some(f) = self.getfunc(&name) {
                    func.func_deps.push(self.funcs[f].name.clone());
                } else if let Some(s) = self.getsampler(&name) {
                    func.sampler_deps.push(self.samplers[s].name.clone());
                } else if let Some(p) = self.getparam(&name) {
                    func.param_deps.push(self.params[p].name.clone());
                }
            }
            func.contents.push_str(&self.cfp.cur().text);
        }
        true
    }

    fn parse_function(&mut self, ty: String, name: String) {
        let mut func = Func { name, ret_type: ty, ..Default::default() };
        if self.getstruct(&func.ret_type).is_some() {
            func.struct_deps.push(func.ret_type.clone());
        }
        if !self.parse_func_params(&mut func) {
            return;
        }
        if !self.cfp.next_valid() {
            return;
        }
        if self.cfp.is(":") {
            let mut m = String::new();
            let c = self.cfp.next_name(&mut m, "mapping specifier", Some("{"));
            if c == EOF {
                return;
            } else if c != CONTINUE {
                func.mapping = Some(m);
                if !self.cfp.next_valid() {
                    return;
                }
            }
        }
        if !self.cfp.is("{") {
            self.cfp.expecting("{");
            return;
        }
        if !self.parse_func_contents(&mut func) {
            return;
        }
        self.cfp.next_token();
        self.funcs.push(func);
    }

    fn parse_param_array(&mut self, param: &mut Param) -> bool {
        if !self.cfp.next_valid() {
            return false;
        }
        if self.cfp.kind() != Kind::Num || !valid_int_str(&self.cfp.cur().text) {
            return false;
        }
        param.array_count = strtol(&self.cfp.cur().text) as u32;
        if self.cfp.next_should_be("]", Some(";"), None) == EOF {
            return false;
        }
        self.cfp.next_valid()
    }

    fn assign_intfloat(&mut self, param: &mut Param, is_float: bool) -> i32 {
        if !self.cfp.next_valid() {
            return EOF;
        }
        let mut neg = false;
        if self.cfp.is("-") {
            neg = true;
            if !self.cfp.next_token() {
                return EOF;
            }
        }
        let c = self.cfp.is_type(Kind::Num, "numeric value", Some(";"));
        if c != SUCCESS {
            return c;
        }
        let s = self.cfp.text();
        if is_float {
            let mut f = strtod(&s) as f32;
            if neg {
                f = -f;
            }
            param.default.extend_from_slice(&f.to_le_bytes());
        } else {
            let mut l = strtol(&s) as i32;
            if neg {
                l = l.wrapping_neg();
            }
            param.default.extend_from_slice(&l.to_le_bytes());
        }
        SUCCESS
    }

    fn assign_intfloat_array(&mut self, param: &mut Param, is_float: bool) -> i32 {
        let ty = param.ty.clone();
        let tb = &ty.as_bytes()[if is_float { 5 } else { 3 }..];
        let a = tb.first().copied().unwrap_or(0);
        if !(b'1'..=b'4').contains(&a) {
            self.cfp.error("Invalid row count");
        }
        let mut count = i32::from(a) - i32::from(b'0');
        if tb.get(1) == Some(&b'x') {
            let b = tb.get(2).copied().unwrap_or(0);
            if !(b'1'..=b'4').contains(&b) {
                self.cfp.error("Invalid column count");
            }
            count *= i32::from(b) - i32::from(b'0');
        }
        if !self.cfp.next_token() {
            self.cfp.error("Unexpected EOF");
            return EOF;
        }
        let end = if self.cfp.is("{") {
            "}"
        } else if self.cfp.is(&ty) {
            let c = self.cfp.next_should_be("(", Some(";"), None);
            if c != SUCCESS {
                return c;
            }
            ")"
        } else if !self.cfp.go_to(";", None) {
            return EOF;
        } else {
            self.cfp.expecting("{");
            return CONTINUE;
        };
        for i in 0..count {
            let next = if i + 1 < count { "," } else { end };
            let c = self.assign_intfloat(param, is_float);
            if c != SUCCESS {
                return c;
            }
            let c = self.cfp.next_should_be(next, Some(";"), None);
            if c != SUCCESS {
                return c;
            }
        }
        SUCCESS
    }

    fn assign_string(&mut self, param: &mut Param, what: &str) -> i32 {
        if !self.cfp.next_valid() {
            return EOF;
        }
        let c = self.cfp.is_type(Kind::Str, what, Some(";"));
        if c != SUCCESS {
            return c;
        }
        if let Some(s) = lexer::literal_to_str(&self.cfp.text()) {
            param.default = s.into_bytes();
            param.default.push(0);
        }
        SUCCESS
    }

    fn assignment_val(&mut self, param: &mut Param) -> i32 {
        if param.is_texture {
            return self.assign_string(param, "texture path string");
        }
        let ty = param.ty.clone();
        if ty == "int" {
            self.assign_intfloat(param, false)
        } else if ty == "float" {
            self.assign_intfloat(param, true)
        } else if ty.starts_with("int") {
            self.assign_intfloat_array(param, false)
        } else if ty.starts_with("float") {
            self.assign_intfloat_array(param, true)
        } else if ty.starts_with("string") {
            self.assign_string(param, "string")
        } else if ty == "bool" {
            if !self.cfp.next_valid() {
                return EOF;
            }
            let v: i32 = if self.cfp.is("true") {
                1
            } else if self.cfp.is("false") {
                0
            } else {
                self.cfp.expecting("true or false");
                return EOF;
            };
            param.default.extend_from_slice(&v.to_le_bytes());
            SUCCESS
        } else {
            self.cfp.add("Invalid type '$1' used for assignment", Level::Error, Some(&ty));
            CONTINUE
        }
    }

    fn parse_param_assign(&mut self, param: &mut Param) -> bool {
        if self.assignment_val(param) != SUCCESS {
            return false;
        }
        self.cfp.next_valid()
    }

    fn parse_param(&mut self, ty: String, name: String, is_property: bool, is_const: bool, is_uniform: bool) {
        let mut param = Param::new(ty, name, is_property, is_const, is_uniform);
        if !self.cfp.is(";") {
            if self.cfp.is("[") && !self.parse_param_array(&mut param) {
                return;
            }
            if self.cfp.is("<") {
                let mut ann = Vec::new();
                let ok = self.parse_annotations(&mut ann);
                param.annotations = ann;
                if !ok {
                    return;
                }
            }
            if self.cfp.is("=") && !self.parse_param_assign(&mut param) {
                return;
            }
            if !self.cfp.is(";") {
                return;
            }
        }
        self.params.push(param);
    }

    fn parse_other(&mut self) {
        let (mut is_property, mut is_const, mut is_uniform) = (false, false, false);
        loop {
            let c = self.cfp.keyword("property", &mut is_property);
            if c == EOF {
                return;
            } else if c == CONTINUE {
                continue;
            }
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
            for (n, v) in [("property", is_property), ("const", is_const), ("uniform", is_uniform)] {
                if v {
                    self.cfp.add("'$1' keyword cannot be used with a function", Level::Error, Some(n));
                }
            }
            self.parse_function(ty, name);
        } else {
            self.parse_param(ty, name, is_property, is_const, is_uniform);
        }
    }

    // ------------------------------------------------------------------
    // `ep_makeshaderstring`

    fn write_param(&mut self, shader: &mut String, idx: usize, used: &mut Vec<String>) {
        let p = &mut self.params[idx];
        if p.written {
            return;
        }
        if p.is_const {
            shader.push_str("const ");
        } else if p.is_uniform {
            used.push(p.name.clone());
            shader.push_str("uniform ");
        }
        shader.push_str(&p.ty);
        shader.push(' ');
        shader.push_str(&p.name);
        if p.array_count > 0 {
            shader.push_str(&format!("[{}]", p.array_count));
        }
        shader.push_str(";\n");
        p.written = true;
    }

    fn write_var(shader: &mut String, var: &Var) {
        match var.var_type {
            VarType::InOut => shader.push_str("inout "),
            VarType::Out => shader.push_str("out "),
            VarType::Uniform => shader.push_str("uniform "),
            VarType::In => {}
        }
        shader.push_str(&var.ty);
        shader.push(' ');
        shader.push_str(&var.name);
        if let Some(m) = &var.mapping {
            shader.push_str(" : ");
            shader.push_str(m);
        }
    }

    fn write_func(&mut self, shader: &mut String, fi: usize, used: &mut Vec<String>) {
        self.funcs[fi].written = true;
        let f = self.funcs[fi].clone();
        for name in &f.param_deps {
            if let Some(p) = self.getparam(name) {
                self.write_param(shader, p, used);
            }
        }
        if !f.param_deps.is_empty() {
            shader.push_str("\n\n");
        }
        for name in &f.sampler_deps {
            if let Some(si) = self.getsampler(name) {
                let s = &mut self.samplers[si];
                if !s.written {
                    shader.push_str("sampler_state ");
                    shader.push_str(&s.name);
                    shader.push_str(" {");
                    for (st, v) in s.states.iter().zip(&s.values) {
                        shader.push_str("\n\t");
                        shader.push_str(st);
                        shader.push_str(" = ");
                        shader.push_str(v);
                        shader.push_str(";\n");
                    }
                    shader.push_str("\n};\n");
                    s.written = true;
                }
            }
            shader.push('\n');
        }
        for name in &f.struct_deps {
            if let Some(si) = self.getstruct(name)
                && !self.structs[si].written
            {
                let st = &mut self.structs[si];
                shader.push_str("struct ");
                shader.push_str(&st.name);
                shader.push_str(" {");
                for v in &st.vars {
                    shader.push_str("\n\t");
                    Self::write_var(shader, v);
                    shader.push(';');
                }
                shader.push_str("\n};\n");
                st.written = true;
                shader.push('\n');
            }
        }
        for name in &f.func_deps {
            if let Some(d) = self.getfunc(name)
                && !self.funcs[d].written
            {
                self.write_func(shader, d, used);
                shader.push_str("\n\n");
            }
        }
        shader.push_str(&f.ret_type);
        shader.push(' ');
        shader.push_str(&f.name);
        shader.push('(');
        for (i, v) in f.params.iter().enumerate() {
            if i > 0 {
                shader.push_str(", ");
            }
            Self::write_var(shader, v);
        }
        shader.push_str(")\n");
        shader.push_str(&f.contents);
        shader.push('\n');
    }

    fn write_main(&self, shader: &mut String, f: &Func, call: &str) {
        let mut param_str = String::new();
        shader.push('\n');
        shader.push_str(&f.ret_type);
        shader.push_str(" main(");
        // `ep_write_main_params`
        for v in &f.params {
            let mut st = None;
            let mut mapped = v.mapping.is_some();
            if !mapped {
                st = self.getstruct(&v.ty);
                if let Some(s) = st {
                    mapped = self.structs[s].vars.first().is_some_and(|x| x.mapping.is_some());
                }
            }
            if mapped {
                shader.push_str(&v.ty);
                shader.push(' ');
                shader.push_str(&v.name);
                if st.is_none() {
                    shader.push_str(" : ");
                    shader.push_str(v.mapping.as_deref().unwrap_or(""));
                }
                if !param_str.is_empty() {
                    param_str.push_str(", ");
                }
                param_str.push_str(&v.name);
            }
        }
        shader.push(')');
        if let Some(m) = &f.mapping {
            shader.push_str(" : ");
            shader.push_str(m);
        }
        shader.push_str("\n{\n\treturn ");
        shader.push_str(call);
        shader.push_str("\n}\n");
    }

    /// `ep_makeshaderstring` : texte du shader et paramètres uniformes
    /// utilisés, ou `None` sans appel (`NULL`).
    pub fn make_shader_string(&mut self, call: &[Token]) -> Option<(String, Vec<String>)> {
        let mut used = Vec::new();
        let mut shader = String::new();
        let mut i = 0;
        if call.is_empty() {
            return None;
        }
        while call[i].kind != Kind::None && is_ws(&call[i]) {
            i += 1;
        }
        if call[i].kind == Kind::None || call[i].is("NULL") {
            return None;
        }
        let fname = call[i].text.to_string();
        let mut call_str = String::new();
        while call[i].kind != Kind::None {
            if let Some(p) = self.getparam(&call[i].text) {
                self.write_param(&mut shader, p, &mut used);
            }
            call_str.push_str(&call[i].text);
            i += 1;
        }
        let fi = self.getfunc(&fname)?;
        self.write_func(&mut shader, fi, &mut used);
        let f = self.funcs[fi].clone();
        self.write_main(&mut shader, &f, &call_str);
        // `ep_reset_written`
        self.params.iter_mut().for_each(|p| p.written = false);
        self.structs.iter_mut().for_each(|p| p.written = false);
        self.funcs.iter_mut().for_each(|p| p.written = false);
        self.samplers.iter_mut().for_each(|p| p.written = false);
        Some((shader, used))
    }
}

/// `valid_int_str`
pub fn valid_int_str(s: &str) -> bool {
    let b = s.as_bytes();
    let b = if b.first() == Some(&b'-') || b.first() == Some(&b'+') { &b[1..] } else { b };
    !b.is_empty() && b.iter().all(|c| c.is_ascii_digit())
}

/// `strtol(…, 10)` : chiffres de tête.
pub fn strtol(s: &str) -> i64 {
    let b = s.trim_start().as_bytes();
    let (neg, b) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        Some(b'+') => (false, &b[1..]),
        _ => (false, b),
    };
    let mut v: i64 = 0;
    for c in b.iter().take_while(|c| c.is_ascii_digit()) {
        v = v.saturating_mul(10).saturating_add(i64::from(c - b'0'));
    }
    if neg { -v } else { v }
}

/// `os_strtod` : nombre de tête (`1.5f` → 1,5).
pub fn strtod(s: &str) -> f64 {
    let b = s.as_bytes();
    let mut n = 0;
    let mut seen_e = false;
    while n < b.len() {
        let c = b[n];
        if c.is_ascii_digit()
            || c == b'.'
            || ((c == b'-' || c == b'+') && (n == 0 || seen_e && matches!(b[n - 1], b'e' | b'E')))
        {
            n += 1;
        } else if (c == b'e' || c == b'E') && !seen_e && n > 0 {
            seen_e = true;
            n += 1;
        } else {
            break;
        }
    }
    let mut t = &s[..n];
    while !t.is_empty() && t.parse::<f64>().is_err() {
        t = &t[..t.len() - 1];
    }
    t.parse().unwrap_or(0.0)
}
