//! Conversions implicites de HLSL.
//!
//! Le compilateur de Direct3D accepte ce que le GLSL refuse : un `float`
//! comme condition, `float4 + float3` (tronqué en `float3`), un scalaire
//! rangé dans un vecteur (recopié partout), `lerp(float3, float4, f)`, une
//! constante locale comme taille de tableau. Les shaders d'OBS sous Windows
//! s'en servent ; ici, chaque erreur de naga qui correspond à l'une de ces
//! conversions est corrigée dans le GLSL produit, à l'endroit exact que
//! naga désigne, puis le texte est recompilé.

use naga::front::glsl::{ErrorKind, Frontend, Options, ParseErrors};
use naga::proc::{ResolveError, TypeResolution};
use naga::valid::{
    CallError, EntryPointError, ExpressionError, FunctionError, LocalVariableError, ValidationError, Validator,
};
use naga::{BinaryOperator, Expression, Handle, Module, Scalar, ScalarKind, ShaderStage, TypeInner, UnaryOperator};

/// Corrections au plus : chaque tour en règle une (une erreur de
/// validation à la fois), le texte est recompilé entre deux.
const ROUNDS: usize = 64;

/// Fonctions par composante que HLSL appelle avec des vecteurs de tailles
/// différentes : (nom GLSL, nombre d'arguments, résultat scalaire).
const COMPONENTWISE: [(&str, usize, bool); 14] = [
    ("mix", 3, false),
    ("clamp", 3, false),
    ("smoothstep", 3, false),
    ("min", 2, false),
    ("max", 2, false),
    ("step", 2, false),
    ("atan", 2, false),
    ("mod", 2, false),
    ("reflect", 2, false),
    ("obs_pow", 2, false),
    ("obs_fmod", 2, false),
    ("obs_dot", 2, true),
    ("distance", 2, true),
    ("dot", 2, true),
];

const PREFIX: &str = "obs_hlsl_";

/// Modification du texte : `del` octets remplacés par `ins` à `at`.
struct Edit {
    at: usize,
    del: usize,
    ins: String,
}

fn insert(at: usize, s: &str) -> Edit {
    Edit { at, del: 0, ins: s.to_owned() }
}

/// Enveloppe `range` dans `ctor(…)`.
fn wrap(range: std::ops::Range<usize>, ctor: &str) -> Vec<Edit> {
    vec![insert(range.start, &format!("{ctor}(")), insert(range.end, ")")]
}

fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    // De la fin vers le début : les positions restent justes. À position
    // égale, la parenthèse fermante (insérée après) passe d'abord.
    edits.sort_by_key(|e| std::cmp::Reverse(e.at));
    let mut out = text.to_owned();
    for e in edits {
        out.replace_range(e.at..e.at + e.del, &e.ins);
    }
    out
}

enum Failure {
    Parse(ParseErrors),
    Valid(Box<(Module, naga::WithSpan<ValidationError>)>),
}

fn try_compile(glsl: &str, stage: ShaderStage) -> Result<Module, Failure> {
    let mut fe = Frontend::default();
    let module = fe.parse(&Options::from(stage), glsl).map_err(Failure::Parse)?;
    let mut v = Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
    match v.validate(&module) {
        Ok(_) => Ok(module),
        Err(e) => Err(Failure::Valid(Box::new((module, e)))),
    }
}

/// Compile `glsl` ; en cas d'échec, applique les conversions implicites
/// de HLSL tant qu'une erreur en relève. Rend le module et le texte
/// compilé, ou le message de la première erreur.
pub fn compile(glsl: &str, stage: ShaderStage) -> Result<(Module, String), String> {
    let mut text = glsl.to_owned();
    let mut first: Option<String> = None;
    for _ in 0..ROUNDS {
        let (msg, edits) = match try_compile(&text, stage) {
            Ok(m) => return Ok((m, text)),
            Err(Failure::Parse(e)) => (e.emit_to_string(&text), parse_fixes(&text, &e)),
            Err(Failure::Valid(b)) => (b.1.emit_to_string(&text), valid_fixes(&text, &b.0, &b.1).unwrap_or_default()),
        };
        let first = first.get_or_insert(msg);
        if edits.is_empty() {
            return Err(first.clone());
        }
        text = apply(&text, edits);
    }
    Err(first.unwrap_or_default())
}

fn ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Erreurs du lecteur GLSL : appels sans surcharge et tailles de tableau.
fn parse_fixes(text: &str, e: &ParseErrors) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut helpers: Vec<(&str, usize, bool)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for err in &e.errors {
        let Some(r) = err.meta.to_range() else { continue };
        if !seen.insert(r.start) {
            continue;
        }
        match &err.kind {
            ErrorKind::SemanticError(m) => {
                let Some(name) = m.strip_prefix("Unknown function '").and_then(|s| s.strip_suffix('\'')) else {
                    continue;
                };
                let Some(&f) = COMPONENTWISE.iter().find(|f| f.0 == name) else { continue };
                if !text[r.start..].starts_with(name) {
                    continue;
                }
                edits.push(Edit { at: r.start, del: name.len(), ins: format!("{PREFIX}{name}") });
                if !text.contains(&format!("{PREFIX}{name}(float a0")) && !helpers.contains(&f) {
                    helpers.push(f);
                }
            }
            ErrorKind::UnknownVariable(name) => {
                // `float4 colors[n]` où `n` est une constante locale.
                let before = text[..r.start].trim_end();
                if !before.ends_with('[') {
                    continue;
                }
                if let Some(v) = local_const(&text[..r.start], name) {
                    edits.push(Edit { at: r.start, del: r.end - r.start, ins: v });
                }
            }
            _ => {}
        }
    }
    if !helpers.is_empty() {
        let mut s = String::new();
        for (name, n, scalar) in helpers {
            s.push_str(&overloads(name, n, scalar));
        }
        // Avant les paramètres : les aides n'emploient que les types de
        // base et les fonctions `obs_*` écrites plus haut.
        let at = text.find("\nlayout(").map_or_else(|| text.find('\n').map_or(0, |i| i + 1), |i| i + 1);
        edits.push(insert(at, &s));
    }
    edits
}

/// Valeur de la dernière `const int|uint name = littéral;` avant la fin
/// de `text`.
fn local_const(text: &str, name: &str) -> Option<String> {
    let b = text.as_bytes();
    let mut found = None;
    let mut from = 0;
    while let Some(k) = text[from..].find(name).map(|k| k + from) {
        from = k + name.len();
        if (k > 0 && ident(b[k - 1])) || b.get(from).copied().is_some_and(ident) {
            continue;
        }
        let head = text[..k].trim_end();
        let Some(head) = head.strip_suffix("int").or_else(|| head.strip_suffix("uint")) else { continue };
        if !head.trim_end().ends_with("const") {
            continue;
        }
        let rest = text[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim_start();
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == 'u' || c == 'U')).unwrap_or(rest.len());
        let lit = &rest[..end];
        if !lit.is_empty() && rest[end..].trim_start().starts_with(';') {
            found = Some(lit.trim_end_matches(['u', 'U']).to_owned());
        }
    }
    found
}

/// Surcharges `obs_hlsl_<name>` pour toutes les tailles d'arguments :
/// chacun est ramené à la plus petite taille de vecteur reçue (un scalaire
/// est recopié), comme le fait HLSL.
fn overloads(name: &str, n: usize, scalar_result: bool) -> String {
    let ty = |s: usize| if s == 1 { "float".to_owned() } else { format!("vec{s}") };
    let mut out = String::new();
    for combo in 0..4usize.pow(n as u32) {
        let sizes: Vec<usize> = (0..n).map(|k| combo / 4usize.pow(k as u32) % 4 + 1).collect();
        let r = sizes.iter().copied().filter(|&s| s > 1).min().unwrap_or(1);
        let ret = if scalar_result { "float".to_owned() } else { ty(r) };
        let params: Vec<String> = sizes.iter().enumerate().map(|(k, &s)| format!("{} a{k}", ty(s))).collect();
        let args: Vec<String> = sizes
            .iter()
            .enumerate()
            .map(|(k, &s)| if s == r { format!("a{k}") } else { format!("{}(a{k})", ty(r)) })
            .collect();
        out.push_str(&format!(
            "{ret} {PREFIX}{name}({})\n{{\n\treturn {name}({});\n}}\n\n",
            params.join(", "),
            args.join(", ")
        ));
    }
    out
}

/// Constructeur GLSL d'un type scalaire ou vecteur.
fn ctor(t: &TypeInner) -> Option<String> {
    let kind = |s: Scalar| match s.kind {
        ScalarKind::Float if s.width == 4 => Some(("float", "")),
        ScalarKind::Sint if s.width == 4 => Some(("int", "i")),
        ScalarKind::Uint if s.width == 4 => Some(("uint", "u")),
        ScalarKind::Bool => Some(("bool", "b")),
        _ => None,
    };
    match *t {
        TypeInner::Scalar(s) => kind(s).map(|k| k.0.to_owned()),
        TypeInner::Vector { size, scalar } => kind(scalar).map(|k| format!("{}vec{}", k.1, size as u8)),
        _ => None,
    }
}

/// (taille, scalaire) d'un scalaire (taille 1) ou d'un vecteur.
fn shape(t: &TypeInner) -> Option<(u8, Scalar)> {
    match *t {
        TypeInner::Scalar(s) => Some((1, s)),
        TypeInner::Vector { size, scalar } => Some((size as u8, scalar)),
        _ => None,
    }
}

fn with_shape(size: u8, scalar: Scalar) -> TypeInner {
    match size {
        2 => TypeInner::Vector { size: naga::VectorSize::Bi, scalar },
        3 => TypeInner::Vector { size: naga::VectorSize::Tri, scalar },
        4 => TypeInner::Vector { size: naga::VectorSize::Quad, scalar },
        _ => TypeInner::Scalar(scalar),
    }
}

/// Rang d'un scalaire dans les promotions de HLSL.
fn rank(s: Scalar) -> u8 {
    match s.kind {
        ScalarKind::Bool => 0,
        ScalarKind::Sint => 1,
        ScalarKind::Uint => 2,
        _ => 3,
    }
}

/// HLSL range `from` dans `to` : scalaire recopié, vecteur tronqué,
/// changement de type des composantes.
fn convertible(from: &TypeInner, to: &TypeInner) -> bool {
    match (shape(from), shape(to)) {
        (Some((f, _)), Some((t, _))) => f == 1 || f >= t,
        _ => false,
    }
}

struct Fx<'a> {
    text: &'a str,
    module: &'a Module,
    func: &'a naga::Function,
    /// Types des expressions, dans l'ordre ; `None` pour celles que naga
    /// ne sait pas typer (la fonction est invalide plus loin).
    types: Vec<Option<TypeResolution>>,
}

impl Fx<'_> {
    fn span(&self, h: Handle<Expression>) -> Option<std::ops::Range<usize>> {
        self.func.expressions.get_span(h).to_range()
    }

    /// Type de `h`, en ne typant que les expressions qui le précèdent.
    fn ty(&mut self, h: Handle<Expression>) -> Option<TypeInner> {
        for (_, e) in
            self.func.expressions.iter().skip(self.types.len()).take((h.index() + 1).saturating_sub(self.types.len()))
        {
            let r = {
                let ctx = naga::proc::ResolveContext::with_locals(
                    self.module,
                    &self.func.local_variables,
                    &self.func.arguments,
                );
                let types = &self.types;
                ctx.resolve(e, |p| {
                    types.get(p.index()).and_then(Option::as_ref).ok_or(ResolveError::MissingSpecialType)
                })
                .ok()
            };
            self.types.push(r);
        }
        Some(self.types.get(h.index())?.as_ref()?.inner_with(&self.module.types).clone())
    }

    /// `h` converti en `to`.
    fn convert(&mut self, h: Handle<Expression>, to: &TypeInner) -> Option<Vec<Edit>> {
        let from = self.ty(h)?;
        if !convertible(&from, to) {
            return None;
        }
        Some(wrap(self.span(h)?, &ctor(to)?))
    }

    /// `h` lu comme booléen (non nul).
    fn boolean(&mut self, h: Handle<Expression>) -> Option<Vec<Edit>> {
        let (size, s) = shape(&self.ty(h)?)?;
        if s.kind == ScalarKind::Bool {
            return None;
        }
        let to = with_shape(size, Scalar::BOOL);
        Some(wrap(self.span(h)?, &ctor(&to)?))
    }

    /// Deux opérandes de types différents ramenés à un type commun : la
    /// plus petite taille de vecteur, le scalaire le plus large.
    fn common(&mut self, a: Handle<Expression>, b: Handle<Expression>) -> Option<Vec<Edit>> {
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        let ((sa, ka), (sb, kb)) = (shape(&ta)?, shape(&tb)?);
        let size = match (sa, sb) {
            (1, s) | (s, 1) => s,
            _ => sa.min(sb),
        };
        let scalar = if rank(ka) >= rank(kb) { ka } else { kb };
        // Un scalaire de même type reste tel quel (`v * 2.0`).
        let need = |s: u8, k: Scalar| (s != 1 && s != size) || k != scalar;
        let mut edits = Vec::new();
        for (h, s, k) in [(a, sa, ka), (b, sb, kb)] {
            if need(s, k) {
                let to = with_shape(if s == 1 { 1 } else { size }, scalar);
                edits.extend(wrap(self.span(h)?, &ctor(&to)?));
            }
        }
        (!edits.is_empty()).then_some(edits)
    }

    fn expression(&mut self, handle: Handle<Expression>, e: &ExpressionError) -> Option<Vec<Edit>> {
        match *e {
            ExpressionError::InvalidBinaryOperandTypes { op, lhs_expr, rhs_expr, .. } => match op {
                BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr => {
                    self.boolean(lhs_expr).or_else(|| self.boolean(rhs_expr))
                }
                _ => self.common(lhs_expr, rhs_expr),
            },
            ExpressionError::InvalidUnaryOperandType(UnaryOperator::LogicalNot, h) => self.boolean(h),
            ExpressionError::SelectConditionNotABool { .. } => match self.func.expressions[handle] {
                Expression::Select { condition, .. } => self.boolean(condition),
                _ => None,
            },
            ExpressionError::SelectValuesTypeMismatch { .. } => match self.func.expressions[handle] {
                Expression::Select { accept, reject, .. } => self.common(accept, reject),
                _ => None,
            },
            _ => None,
        }
    }

    fn function(&mut self, e: &FunctionError) -> Option<Vec<Edit>> {
        match *e {
            FunctionError::Expression { handle, ref source } => self.expression(handle, source),
            FunctionError::InvalidIfType(c) => self.boolean(c),
            FunctionError::InvalidStoreTypes { pointer, value } => {
                let to = match self.ty(pointer)? {
                    TypeInner::Pointer { base, .. } => self.module.types[base].inner.clone(),
                    TypeInner::ValuePointer { size, scalar, .. } => match size {
                        Some(size) => TypeInner::Vector { size, scalar },
                        None => TypeInner::Scalar(scalar),
                    },
                    _ => return None,
                };
                let from = self.ty(value)?;
                if !convertible(&from, &to) {
                    return None;
                }
                // Un appel intégré (`mix`…) n'a pas de position : celle de
                // la valeur est prise dans l'affectation.
                let range = self.span(value).or_else(|| {
                    let stmt = store_span(&self.func.body, pointer, value)?;
                    rhs(self.text, stmt)
                })?;
                Some(wrap(range, &ctor(&to)?))
            }
            FunctionError::InvalidReturnType { expression: Some(h), expected_ty: Some(t) } => {
                let to = self.module.types[t].inner.clone();
                self.convert(h, &to)
            }
            FunctionError::InvalidCall { error: CallError::ArgumentType { required, seen_expression, .. }, .. } => {
                let to = self.module.types[required].inner.clone();
                self.convert(seen_expression, &to)
            }
            FunctionError::LocalVariable { handle, source: LocalVariableError::InitializerType, .. } => {
                let var = &self.func.local_variables[handle];
                let to = self.module.types[var.ty].inner.clone();
                self.convert(var.init?, &to)
            }
            _ => None,
        }
    }
}

/// Position de l'instruction qui range `value` dans `pointer`.
fn store_span(
    block: &naga::Block,
    pointer: Handle<Expression>,
    value: Handle<Expression>,
) -> Option<std::ops::Range<usize>> {
    use naga::Statement as S;
    for (st, span) in block.span_iter() {
        let found = match st {
            S::Store { pointer: p, value: v } if *p == pointer && *v == value => span.to_range(),
            S::Block(b) => store_span(b, pointer, value),
            S::If { accept, reject, .. } => {
                store_span(accept, pointer, value).or_else(|| store_span(reject, pointer, value))
            }
            S::Loop { body, continuing, .. } => {
                store_span(body, pointer, value).or_else(|| store_span(continuing, pointer, value))
            }
            S::Switch { cases, .. } => cases.iter().find_map(|c| store_span(&c.body, pointer, value)),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Valeur d'une affectation `… = valeur` : après le premier `=` seul.
fn rhs(text: &str, stmt: std::ops::Range<usize>) -> Option<std::ops::Range<usize>> {
    let s = text.get(stmt.clone())?;
    let b = s.as_bytes();
    let eq = (0..b.len())
        .find(|&k| b[k] == b'=' && b.get(k + 1) != Some(&b'=') && (k == 0 || !b"=!<>+-*/%&|^".contains(&b[k - 1])))?;
    let start = eq + 1 + s[eq + 1..].len() - s[eq + 1..].trim_start().len();
    let end = s.trim_end().trim_end_matches(';').trim_end().len();
    (start < end).then(|| stmt.start + start..stmt.start + end)
}

/// Erreur de validation : conversion à insérer, s'il y en a une.
fn valid_fixes(text: &str, module: &Module, e: &naga::WithSpan<ValidationError>) -> Option<Vec<Edit>> {
    let (func, source) = match e.as_inner() {
        ValidationError::Function { handle, source, .. } => (&module.functions[*handle], source),
        ValidationError::EntryPoint { name, source: EntryPointError::Function(source), .. } => {
            (&module.entry_points.iter().find(|ep| &ep.name == name)?.function, source)
        }
        _ => return None,
    };
    Fx { text, module, func, types: Vec::new() }.function(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(body: &str) -> String {
        let src = format!(
            "#version 450\nlayout(location = 0) out vec4 o;\nlayout(set = 0, binding = 0, std140) uniform U {{ float f; vec2 s; }};\n{body}\nvoid main() {{ o = run(); }}\n"
        );
        let (_, text) = compile(&src, ShaderStage::Fragment).unwrap_or_else(|e| panic!("{e}"));
        text.lines().filter(|l| l.contains("RUN")).collect::<Vec<_>>().join("\n").trim().to_owned()
    }

    #[test]
    fn conversions_de_hlsl() {
        // Condition flottante : non nulle.
        assert_eq!(
            fixed("vec4 run() { if (f) return vec4(1.0); return vec4(0.0); } // RUN"),
            "vec4 run() { if (bool(f)) return vec4(1.0); return vec4(0.0); } // RUN"
        );
        // Vecteur tronqué à la plus petite taille.
        assert_eq!(
            fixed("vec4 run() { vec4 a = vec4(1.0); vec3 b = vec3(2.0); return vec4(a + b, a.w); } // RUN"),
            "vec4 run() { vec4 a = vec4(1.0); vec3 b = vec3(2.0); return vec4(vec3(a) + b, a.w); } // RUN"
        );
        // Scalaire rangé dans un vecteur.
        assert_eq!(
            fixed("vec4 run() { vec4 x; x = f * 2.0; return x; } // RUN"),
            "vec4 run() { vec4 x; x = vec4(f * 2.0); return x; } // RUN"
        );
        // Valeur rendue convertie au type de la fonction.
        assert_eq!(fixed("vec4 run() { return f; } // RUN"), "vec4 run() { return vec4(f); } // RUN");
        // Taille de tableau prise d'une constante locale.
        assert_eq!(
            fixed("vec4 run() { const int n = 3; float t[n]; t[0] = f; return vec4(t[0]); } // RUN"),
            "vec4 run() { const int n = 3; float t[3]; t[0] = f; return vec4(t[0]); } // RUN"
        );
    }

    #[test]
    fn fonctions_aux_tailles_melangees() {
        let t = fixed(
            "vec4 run() { vec2 u = clamp(s, 1.0 / s, 1.0); vec3 c = mix(vec3(f), vec4(u, 0.0, 1.0), f); return vec4(c, 1.0); } // RUN",
        );
        assert_eq!(
            t,
            "vec4 run() { vec2 u = obs_hlsl_clamp(s, 1.0 / s, 1.0); vec3 c = obs_hlsl_mix(vec3(f), vec4(u, 0.0, 1.0), f); return vec4(c, 1.0); } // RUN"
        );
    }

    #[test]
    fn erreur_d_origine_si_rien_ne_convient() {
        let src = "#version 450\nlayout(location = 0) out vec4 o;\nvoid main() { o = inconnue(1.0); }\n";
        let e = compile(src, ShaderStage::Fragment).unwrap_err();
        assert!(e.contains("inconnue"), "{e}");
    }

    #[test]
    fn surcharges() {
        let s = overloads("mix", 3, false);
        assert_eq!(s.matches(" obs_hlsl_mix(").count(), 64);
        assert!(
            s.contains("vec3 obs_hlsl_mix(vec3 a0, vec4 a1, float a2)\n{\n\treturn mix(a0, vec3(a1), vec3(a2));\n}")
        );
        assert!(
            overloads("obs_dot", 2, true)
                .contains("float obs_hlsl_obs_dot(vec4 a0, vec2 a1)\n{\n\treturn obs_dot(vec2(a0), a1);\n}")
        );
    }
}
