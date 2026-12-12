//! Filtre « User-defined shader » d'obs-shaderfilter 2.6.1 (Exeldro),
//! réécrit ici sans le plugin : `obs-shaderfilter.c` (texte du shader
//! entouré de son gabarit, `#include`, paramètres et leurs annotations,
//! réglages, propriétés), compilé par le port de `gs_effect_create`
//! (`obs_video::effect`) et dessiné en trois passes comme le plugin :
//! cible sans alpha prémultiplié (`DrawAlphaDivide`), shader, puis sortie
//! par `render_output.effect`.

use obs_data::Data;
use obs_video::effect::{self, Effect, ParamType};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const ID: &str = "shader_filter";
/// `obs_module_text("ShaderFilter")` : le plugin n'a pas de traduction
/// française.
pub const NAME: &str = "User-defined shader";

/// `shader_transition` : la transition du même plugin (même nom affiché).
pub const TRANSITION_ID: &str = "shader_transition";

/// `effect_template_default_transition_image_shader`
pub const DEFAULT_TRANSITION_SHADER: &str = "
uniform texture2d image_a;
uniform texture2d image_b;
uniform float transition_time = 0.5;
uniform bool convert_linear = true;

float4 mainImage(VertData v_in) : TARGET
{
\tfloat4 a_val = image_a.Sample(textureSampler, v_in.uv);
\tfloat4 b_val = image_b.Sample(textureSampler, v_in.uv);
\tfloat4 rgba = lerp(a_val, b_val, transition_time);
\tif (convert_linear)
\t\trgba.rgb = srgb_nonlinear_to_linear(rgba.rgb);
\treturn rgba;
}
";

/// Paramètres que la transition pose elle-même (`image_a`, `image_b`,
/// `transition_time`, `convert_linear`) : ni réglages ni valeurs gardées.
const TRANSITION_PARAMS: [&str; 4] = ["image_a", "image_b", "transition_time", "convert_linear"];

/// Paramètres réglables de l'effet (`stored_param_list`).
fn user_params(c: &Compiled, transition: bool) -> impl Iterator<Item = &Param> {
    c.params.iter().filter(move |p| !(transition && TRANSITION_PARAMS.contains(&p.name.as_str())))
}

/// Noms des sources (avec ou sans son) de la collection chargée, pour les
/// réglages de la transition, qui s'ouvrent hors de la fenêtre des filtres.
fn source_names() -> &'static Mutex<Vec<(String, bool)>> {
    static N: std::sync::OnceLock<Mutex<Vec<(String, bool)>>> = std::sync::OnceLock::new();
    N.get_or_init(|| Mutex::new(Vec::new()))
}

/// Sources de `obs_enum_sources` (sources globales d'abord, `OBS_SOURCE_AUDIO`
/// ou non) puis scènes de `obs_enum_scenes`.
pub fn enum_sources(l: &crate::model::Loaded) -> Vec<(String, bool)> {
    use crate::props_filters::{AUDIO, source_flags};
    let (scenes, others): (Vec<_>, Vec<_>) = l.sources.iter().partition(|s| s.is_scene() || s.is_group());
    l.globals
        .iter()
        .map(|(_, g)| g)
        .chain(others)
        .map(|s| (s.name.clone(), source_flags(&s.id) & AUDIO != 0))
        .chain(scenes.iter().map(|s| (s.name.clone(), false)))
        .collect()
}

/// Collection (re)chargée : noms relus.
pub fn sync_sources(l: &crate::model::Loaded) {
    *source_names().lock().unwrap_or_else(|e| e.into_inner()) = enum_sources(l);
}

/// `shader_filter_properties` d'une transition.
pub fn transition_properties(s: &Data) -> obs_properties::Properties {
    let names = source_names().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut p = obs_properties::Properties::new();
    properties_for(&mut p, s, &names, true);
    p
}

/// `shader_transition_defaults` et valeurs par défaut de l'effet.
pub fn transition_defaults(s: &mut Data) {
    s.set_default_string("shader_text", DEFAULT_TRANSITION_SHADER);
    if let Loaded::Ok(c) = load(s) {
        param_defaults_for(&c, s, true);
    }
}

/// `effect_template_begin`
pub const TEMPLATE_BEGIN: &str = "uniform float4x4 ViewProj;
uniform texture2d image;

uniform float2 uv_offset;
uniform float2 uv_scale;
uniform float2 uv_pixel_interval;
uniform float2 uv_size;
uniform float rand_f;
uniform float rand_instance_f;
uniform float rand_activation_f;
uniform float elapsed_time;
uniform float elapsed_time_start;
uniform float elapsed_time_show;
uniform float elapsed_time_active;
uniform float elapsed_time_enable;
uniform int loops;
uniform float loop_second;
uniform float local_time;

sampler_state textureSampler{
\tFilter = Linear;
\tAddressU = Border;
\tAddressV = Border;
\tBorderColor = 00000000;
};

struct VertData {
\tfloat4 pos : POSITION;
\tfloat2 uv : TEXCOORD0;
};

VertData mainTransform(VertData v_in)
{
\tVertData vert_out;
\tvert_out.pos = mul(float4(v_in.pos.xyz, 1.0), ViewProj);
\tvert_out.uv = v_in.uv * uv_scale + uv_offset;
\treturn vert_out;
}

float srgb_nonlinear_to_linear_channel(float u)
{
\treturn (u <= 0.04045) ? (u / 12.92) : pow((u + 0.055) / 1.055, 2.4);
}

float3 srgb_nonlinear_to_linear(float3 v)
{
\treturn float3(srgb_nonlinear_to_linear_channel(v.r),
\t\t      srgb_nonlinear_to_linear_channel(v.g),
\t\t      srgb_nonlinear_to_linear_channel(v.b));
}

";

/// `effect_template_default_image_shader` (valeur par défaut de
/// `shader_text`).
pub const DEFAULT_IMAGE_SHADER: &str = "
float4 mainImage(VertData v_in) : TARGET
{
\treturn image.Sample(textureSampler, v_in.uv);
}
";

/// `effect_template_end`
pub const TEMPLATE_END: &str = "
technique Draw
{
\tpass
\t{
\t\tvertex_shader = mainTransform(v_in);
\t\tpixel_shader = mainImage(v_in);
\t}
}
";

/// `data/internal/render_output.effect` du plugin.
pub const RENDER_OUTPUT: &str = "uniform float4x4 ViewProj;
uniform texture2d image;
uniform texture2d output_image;

sampler_state textureSampler{
    Filter = Linear;
    AddressU = Clamp;
    AddressV = Clamp;
    MinLOD = 0;
    MaxLOD = 0;
};

struct VertData
{
\tfloat4 pos : POSITION;
\tfloat2 uv : TEXCOORD0;
};

VertData mainTransform(VertData v_in)
{
\tv_in.pos = mul(float4(v_in.pos.xyz, 1.0), ViewProj);
\treturn v_in;
}

float srgb_nonlinear_to_linear_channel(float u)
{
\treturn (u <= 0.04045) ? (u / 12.92) : pow((u + 0.055) / 1.055, 2.4);
}

float3 srgb_nonlinear_to_linear(float3 v)
{
\treturn float3(srgb_nonlinear_to_linear_channel(v.r), srgb_nonlinear_to_linear_channel(v.g), srgb_nonlinear_to_linear_channel(v.b));
}

float4 mainImage(VertData v_in) : TARGET
{
\tfloat4 px = output_image.Sample(textureSampler, v_in.uv);
\tpx.xyz = srgb_nonlinear_to_linear(px.xyz);
\treturn px;
}

technique Draw
{
\tpass
\t{
\t\tvertex_shader = mainTransform(v_in);
\t\tpixel_shader = mainImage(v_in);
\t}
}
";

/// Paramètres que le filtre pose lui-même (`shader_filter_reload_effect`).
pub const BUILTINS: [&str; 31] = [
    "uv_offset",
    "uv_scale",
    "uv_pixel_interval",
    "uv_size",
    "current_time_ms",
    "current_time_sec",
    "current_time_min",
    "current_time_hour",
    "current_time_day_of_week",
    "current_time_day_of_month",
    "current_time_month",
    "current_time_day_of_year",
    "current_time_year",
    "elapsed_time",
    "elapsed_time_start",
    "elapsed_time_show",
    "elapsed_time_active",
    "elapsed_time_enable",
    "rand_f",
    "rand_activation_f",
    "rand_instance_f",
    "loops",
    "loop_second",
    "local_time",
    "audio_peak",
    "audio_magnitude",
    "ViewProj",
    "image",
    "previous_image",
    "previous_output",
    // Pour une transition seulement ; un filtre les garde comme
    // paramètres ordinaires.
    "",
];

/// `load_shader_from_file` : texte du fichier, chaque ligne `#include`
/// remplacée par le fichier nommé (relatif au dossier du fichier).
pub fn load_shader_from_file(file_name: &str) -> Option<String> {
    let bytes = std::fs::read(file_name).ok()?;
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes)).into_owned();
    let mut out = String::new();
    for line in text.split('\n') {
        if line.starts_with("#include") {
            let dir = file_name.rfind('/').map_or("", |i| &file_name[..=i]);
            let (Some(a), Some(b)) = (line.find('"'), line.rfind('"')) else { continue };
            let name = line.get(a + 1..b).unwrap_or("");
            if let Some(inner) = load_shader_from_file(&format!("{dir}{name}")) {
                out.push_str(&inner);
            }
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    // `strlist_split` garde la dernière ligne vide : le texte finit par
    // « \n » de plus que le fichier.
    Some(out)
}

/// Valeur numérique d'une annotation (`minimum`, `maximum`, `step`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Num {
    pub i: i64,
    pub f: f64,
}

/// `struct effect_param_data` : un paramètre réglable du shader.
#[derive(Clone, Debug, Default)]
pub struct Param {
    pub name: String,
    pub ty: Option<ParamType>,
    pub display_name: Option<String>,
    pub widget_type: Option<String>,
    pub group: Option<String>,
    pub tooltip: Option<String>,
    pub option_values: Vec<i32>,
    pub option_labels: Vec<String>,
    pub minimum: Num,
    pub maximum: Num,
    pub step: Num,
    /// Valeur par défaut écrite dans le shader (octets de l'effet).
    pub default: Vec<u8>,
}

impl Param {
    pub fn kind(&self) -> ParamType {
        self.ty.unwrap_or(ParamType::Unknown)
    }
}

/// Effet du filtre compilé et ce que le plugin en retient.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub effect: Arc<Effect>,
    /// Clé des pipelines dans le moteur.
    pub key: u64,
    /// `#define USE_PM_ALPHA 1` : l'entrée reste prémultipliée.
    pub pm_alpha: bool,
    pub params: Vec<Param>,
}

impl Compiled {
    pub fn has(&self, name: &str) -> bool {
        self.effect.param(name).is_some()
    }
}

/// Résultat de `shader_filter_reload_effect` : rien à charger (nom de
/// fichier vide), l'effet, ou le texte de `last_error`.
#[derive(Clone, Debug)]
pub enum Loaded {
    Empty,
    Ok(Arc<Compiled>),
    Error(String),
}

/// Texte complet de l'effet tel que le plugin le donne à
/// `gs_effect_create`, et s'il porte le gabarit.
pub fn effect_text(s: &Data) -> Result<Option<(String, bool)>, String> {
    let mut use_template = !s.get_bool("override_entire_effect");
    let shader = if s.get_bool("from_file") {
        let file = s.get_string("shader_file_name");
        if file.is_empty() {
            return Ok(None);
        }
        load_shader_from_file(file).ok_or_else(|| "File Load Failed".to_owned())?
    } else {
        use_template = true;
        let t = s.get_string("shader_text");
        if t.is_empty() && !s.has_user_value("shader_text") { DEFAULT_IMAGE_SHADER.to_owned() } else { t.to_owned() }
    };
    let mut text = String::new();
    if use_template {
        text.push_str(TEMPLATE_BEGIN);
    }
    text.push_str(&shader);
    if use_template {
        text.push_str(TEMPLATE_END);
    }
    Ok(Some((text, use_template)))
}

fn hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// `gs_effect_create` du texte du plugin, avec ce qu'en retient
/// `shader_filter_reload_effect` (annotations des paramètres).
pub fn compile_text(text: &str, use_template: bool) -> Result<Compiled, String> {
    // Le port de `gs_effect_create` traduit en GLSL comme libobs-opengl :
    // le texte reçoit ce que le plugin ajoute pour `GS_DEVICE_OPENGL`.
    let gl = format!(
        "#define OPENGL 1
{}",
        text.replace("[loop]", "")
    );
    let text = gl.as_str();
    let pm_alpha = text.contains("#define USE_PM_ALPHA 1");
    let fx = match effect::create(text, "", &|_| None) {
        Ok(e) => e,
        Err(e) if e.is_empty() => return Err("Unknown".to_owned()),
        Err(e) => return Err(e),
    };
    let mut params = Vec::new();
    for p in &fx.params {
        if BUILTINS.contains(&p.name.as_str()) {
            continue;
        }
        let mut c = Param { name: p.name.clone(), ty: Some(p.ty), default: p.default.clone(), ..Default::default() };
        let string = |v: &[u8]| String::from_utf8_lossy(v.strip_suffix(&[0]).unwrap_or(v)).into_owned();
        let f32_of = |v: &[u8]| v.get(..4).map_or(0.0, |b| f64::from(f32::from_le_bytes(b.try_into().unwrap())));
        let i32_of = |v: &[u8]| v.get(..4).map_or(0, |b| i64::from(i32::from_le_bytes(b.try_into().unwrap())));
        for a in &p.annotations {
            let is_float = matches!(a.ty, ParamType::Float | ParamType::Vec2 | ParamType::Vec3 | ParamType::Vec4);
            let num = |n: &mut Num| {
                if is_float {
                    n.f = f32_of(&a.default);
                } else if a.ty == ParamType::Int {
                    n.i = i32_of(&a.default);
                }
            };
            match a.name.as_str() {
                "name" | "label" if a.ty == ParamType::String => c.display_name = Some(string(&a.default)),
                "widget_type" if a.ty == ParamType::String => c.widget_type = Some(string(&a.default)),
                "group" if a.ty == ParamType::String => c.group = Some(string(&a.default)),
                "tooltip" if a.ty == ParamType::String => c.tooltip = Some(string(&a.default)),
                "minimum" => num(&mut c.minimum),
                "maximum" => num(&mut c.maximum),
                "step" => num(&mut c.step),
                n if n.starts_with("option_") => {
                    // `atoi` puis `da_insert_new` à cette place.
                    let digits: String = n[7..].chars().take_while(char::is_ascii_digit).collect();
                    let id = digits.parse::<usize>().unwrap_or(0);
                    if a.ty == ParamType::Int {
                        let v = i32_of(&a.default) as i32;
                        let at = id.min(c.option_values.len());
                        c.option_values.insert(at, v);
                    } else if a.ty == ParamType::String {
                        let at = id.min(c.option_labels.len());
                        c.option_labels.insert(at, string(&a.default));
                    }
                }
                _ => {}
            }
        }
        params.push(c);
    }
    // Avec ou sans gabarit, le plugin dessine le même rectangle (sprite ou
    // tampon de sommets de `build_sprite_norm`).
    let _ = use_template;
    Ok(Compiled { effect: Arc::new(fx), key: (1 << 57) | (hash(text) >> 8), pm_alpha, params })
}

/// Effets déjà compilés, par texte : plusieurs filtres sur le même
/// fichier partagent le leur.
fn cache() -> &'static Mutex<HashMap<u64, Loaded>> {
    static C: std::sync::OnceLock<Mutex<HashMap<u64, Loaded>>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// Effet chargé pour des réglages : relu seulement quand le fichier, le
/// texte ou le mode change, ou par « Reload effect » (`reload_effect`).
fn loaded_for() -> &'static Mutex<HashMap<u64, Loaded>> {
    static C: std::sync::OnceLock<Mutex<HashMap<u64, Loaded>>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// Ce qui décide du texte de l'effet.
pub(crate) fn settings_key(s: &Data) -> u64 {
    let from_file = s.get_bool("from_file");
    let text = if from_file { "" } else { s.get_string("shader_text") };
    hash(&format!(
        "{from_file}\u{1}{}\u{1}{}\u{1}{text}\u{1}{}",
        s.get_string("shader_file_name"),
        s.get_bool("override_entire_effect"),
        s.has_user_value("shader_text")
    ))
}

/// « Reload effect » : les fichiers seront relus.
pub fn reload() {
    loaded_for().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// `shader_filter_reload_effect` pour ces réglages.
pub fn load(s: &Data) -> Loaded {
    let sk = settings_key(s);
    if let Some(l) = loaded_for().lock().unwrap_or_else(|e| e.into_inner()).get(&sk) {
        return l.clone();
    }
    let l = match effect_text(s) {
        Ok(Some((text, use_template))) => {
            let k = hash(&text) ^ u64::from(use_template);
            let hit = cache().lock().unwrap_or_else(|e| e.into_inner()).get(&k).cloned();
            match hit {
                Some(l) => l,
                None => {
                    let l = match compile_text(&text, use_template) {
                        Ok(c) => Loaded::Ok(Arc::new(c)),
                        Err(e) => {
                            log::warn!("[obs-shaderfilter] Unable to create effect. Errors returned from parser:\n{e}");
                            Loaded::Error(e)
                        }
                    };
                    cache().lock().unwrap_or_else(|e| e.into_inner()).insert(k, l.clone());
                    l
                }
            }
        }
        Ok(None) => Loaded::Empty,
        Err(e) => {
            log::warn!("[obs-shaderfilter] failed to read file: {}", s.get_string("shader_file_name"));
            Loaded::Error(e)
        }
    };
    loaded_for().lock().unwrap_or_else(|e| e.into_inner()).insert(sk, l.clone());
    l
}

/// `shader_texture_file_filter`
const TEXTURE_FILTER: &str = "Textures (*.bmp *.tga *.png *.jpeg *.jpg *.gif);;";

/// `shader_filter_properties` (filtre, pas transition) ; `sources` :
/// [`enum_sources`].
pub fn properties(p: &mut obs_properties::Properties, s: &Data, sources: &[(String, bool)]) {
    properties_for(p, s, sources, false);
}

fn properties_for(p: &mut obs_properties::Properties, s: &Data, sources: &[(String, bool)], transition: bool) {
    use obs_properties::{ComboFormat, ComboType, GroupType, PathType, PropertyContainer, TextInfoType, TextType};
    if !transition {
        for (k, d) in [
            ("expand_left", "Extra pixels on left"),
            ("expand_right", "Extra pixels on right"),
            ("expand_top", "Extra pixels on top"),
            ("expand_bottom", "Extra pixels on bottom"),
        ] {
            p.add_int(k, d, 0, 9999, 1);
        }
    }
    p.add_bool("override_entire_effect", "Use Effect File (.effect)");
    let from_file = s.get_bool("from_file");
    if let Some(b) = p.add_bool("from_file", "Load shader text from file") {
        // `shader_filter_from_file_changed`
        b.set_modified_callback(|props, _, settings| {
            let f = settings.get_bool("from_file");
            if let Some(t) = props.get_mut("shader_text") {
                t.set_visible(!f);
            }
            if let Some(t) = props.get_mut("shader_file_name") {
                t.set_visible(f);
            }
            true
        });
    }
    if let Some(t) = p.add_text("shader_text", "Shader text", TextType::Multiline) {
        t.set_visible(!from_file);
        // `shader_filter_text_changed` : « Convert Shader » seulement pour un
        // texte GLSL que le plugin sait réécrire.
        t.set_modified_callback(|props, _, settings| {
            let shown = props.get("shader_text").is_some_and(|t| t.visible());
            let can = crate::shader_convert::can_convert(settings.get_string("shader_text")) && shown;
            match props.get_mut(crate::shader_convert::BUTTON) {
                Some(b) if b.visible() != can => {
                    b.set_visible(can);
                    true
                }
                _ => false,
            }
        });
    }
    if let Some(b) = p.add_button(crate::shader_convert::BUTTON, "Convert Shader", |_, _| true) {
        b.set_visible(!from_file && crate::shader_convert::can_convert(s.get_string("shader_text")));
    }
    let examples = data_dir().map(|d| abs_path(&d.join("examples").to_string_lossy()));
    if let Some(f) = p.add_path("shader_file_name", "Shader text file", PathType::File, None, examples.as_deref()) {
        f.set_visible(from_file);
        // `shader_filter_file_name_changed` : l'extension choisit le mode.
        f.set_modified_callback(|_, _, settings| {
            let name = settings.get_string("shader_file_name").to_owned();
            if name.len() > 7 && name.ends_with(".effect") {
                settings.set_bool("override_entire_effect", true);
            } else if name.len() > 7 && name.ends_with(".shader") {
                settings.set_bool("override_entire_effect", false);
            }
            false
        });
    }
    let loaded = load(s);
    if let Loaded::Error(e) = &loaded
        && let Some(t) = p.add_text("last_error", "Error", TextType::Info)
    {
        t.text_set_info_type(TextInfoType::Error);
        t.set_long_description(Some(e));
    }
    p.add_button("reload_effect", "Reload effect", |_, _| {
        reload();
        false
    });
    let Loaded::Ok(c) = loaded else {
        p.add_text("plugin_info", "obs-shaderfilter (2.6.1) by Exeldro", TextType::Info);
        return;
    };
    if (c.has("audio_peak") || c.has("audio_magnitude"))
        && let Some(l) = p.add_list("audio_source", "Audio source", ComboType::List, ComboFormat::String)
    {
        l.list_add_string("None", "");
        for (n, _) in sources.iter().filter(|(_, audio)| *audio) {
            l.list_add_string(n, n);
        }
    }
    // Ordre de premier niveau : paramètres et groupes à la place de leur
    // premier paramètre.
    enum Slot {
        Param(usize),
        Group(String),
    }
    let mut slots: Vec<Slot> = Vec::new();
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, prm) in c.params.iter().enumerate() {
        if transition && TRANSITION_PARAMS.contains(&prm.name.as_str()) {
            continue;
        }
        match prm.group.as_deref().filter(|g| !g.is_empty()) {
            Some(g) => match groups.iter_mut().find(|(n, _)| n == g) {
                Some((_, v)) => v.push(i),
                None => {
                    groups.push((g.to_owned(), vec![i]));
                    slots.push(Slot::Group(g.to_owned()));
                }
            },
            None => slots.push(Slot::Param(i)),
        }
    }
    let add = |group: &mut obs_properties::Properties, prm: &Param| {
        let name = prm.name.as_str();
        let display = prm.display_name.clone().unwrap_or_else(|| name.replace('_', " "));
        let widget = prm.widget_type.as_deref();
        let slider = widget == Some("slider");
        let tooltip = prm.tooltip.clone().filter(|t| !t.is_empty());
        let frange = || {
            if prm.minimum.f == prm.maximum.f {
                (-1000.0, 1000.0, 0.0001)
            } else {
                (prm.minimum.f, prm.maximum.f, prm.step.f)
            }
        };
        let mut named: Vec<String> = Vec::new();
        match prm.kind() {
            ParamType::Bool => {
                group.add_bool(name, &display);
                named.push(name.into());
            }
            ParamType::Float => {
                let (a, b, st) = frange();
                if slider {
                    group.add_float_slider(name, &display, a, b, st);
                } else {
                    group.add_float(name, &display, a, b, st);
                }
                named.push(name.into());
            }
            ParamType::Int => {
                let (a, b, st) = if prm.minimum.i == prm.maximum.i {
                    (-1000, 1000, 1)
                } else {
                    (prm.minimum.i as i32, prm.maximum.i as i32, prm.step.i as i32)
                };
                if slider {
                    group.add_int_slider(name, &display, a, b, st);
                } else if widget == Some("select") {
                    if let Some(l) = group.add_list(name, &display, ComboType::List, ComboFormat::Int) {
                        for (k, v) in prm.option_values.iter().enumerate() {
                            l.list_add_int(prm.option_labels.get(k).map_or("", String::as_str), i64::from(*v));
                        }
                    }
                } else {
                    group.add_int(name, &display, a, b, st);
                }
                named.push(name.into());
            }
            ParamType::Vec2 | ParamType::Vec3 | ParamType::Vec4 => {
                let n = match prm.kind() {
                    ParamType::Vec2 => 2,
                    ParamType::Vec3 => 3,
                    _ => 4,
                };
                if n == 2 || slider {
                    let (a, b, st) = frange();
                    for i in 0..n {
                        let sub = format!("{name}_{i}");
                        let label = prm.option_labels.get(i).cloned().unwrap_or_else(|| display.clone());
                        if slider {
                            group.add_float_slider(&sub, &label, a, b, st);
                        } else {
                            group.add_float(&sub, &label, a, b, st);
                        }
                        named.push(sub);
                    }
                } else {
                    if n == 3 {
                        group.add_color(name, &display);
                    } else {
                        group.add_color_alpha(name, &display);
                    }
                    named.push(name.into());
                }
            }
            ParamType::Texture => {
                let list = format!("{name}_source");
                // `add_source_to_list` : rangées par `strcmp`.
                let mut names: Vec<&str> = sources.iter().map(|(n, _)| n.as_str()).collect();
                names.sort_unstable();
                let fill = |l: &mut obs_properties::Property, first: bool| {
                    if first {
                        l.list_add_string("", "");
                    }
                    for n in &names {
                        l.list_add_string(n, n);
                    }
                };
                if widget == Some("source") {
                    if let Some(l) = group.add_list(&list, &display, ComboType::Editable, ComboFormat::String) {
                        fill(l, true);
                    }
                    named.push(list);
                } else if widget == Some("file") {
                    group.add_path(name, &display, PathType::File, Some(TEXTURE_FILTER), None);
                    named.push(name.into());
                } else {
                    if let Some(l) = group.add_list(&list, &display, ComboType::Editable, ComboFormat::String) {
                        fill(l, true);
                    }
                    named.push(list);
                    group.add_path(name, &display, PathType::File, Some(TEXTURE_FILTER), None);
                    named.push(name.into());
                }
            }
            ParamType::String => {
                let ty = if widget == Some("info") { TextType::Info } else { TextType::Multiline };
                group.add_text(name, &display, ty);
                named.push(name.into());
            }
            _ => {}
        }
        if let Some(t) = &tooltip {
            for n in &named {
                if let Some(pr) = group.get_mut(n) {
                    pr.set_long_description(Some(t));
                }
            }
        }
    };
    for slot in slots {
        match slot {
            Slot::Param(i) => add(p, &c.params[i]),
            Slot::Group(g) => {
                let mut content = obs_properties::Properties::new();
                for &i in &groups.iter().find(|(n, _)| *n == g).map(|(_, v)| v.clone()).unwrap_or_default() {
                    add(&mut content, &c.params[i]);
                }
                p.add_group(&g, &g, GroupType::Normal, content);
            }
        }
    }
    p.add_text("plugin_info", "obs-shaderfilter (2.6.1) by Exeldro", TextType::Info);
}

/// `rand_interval(0, 10000) / 10000`.
fn rand01() -> f32 {
    (getrandom::u32().unwrap_or(0) % 10001) as f32 / 10000.0
}

/// État d'un filtre d'une image à l'autre (`struct shader_filter_data`).
#[derive(Default)]
pub(crate) struct State {
    /// Effet en place (`key` de [`Compiled`]) : un autre remet l'horloge
    /// du shader à zéro (`shader_start_time = 0`).
    key: u64,
    created: bool,
    elapsed_time: f32,
    elapsed_time_loop: f32,
    loops: i32,
    shader_start_time: f32,
    shader_show_time: f32,
    shader_active_time: f32,
    shader_enable_time: f32,
    enabled: bool,
    rand_f: f32,
    rand_instance_f: f32,
    rand_activation_f: f32,
}

impl State {
    /// `shader_filter_tick` : horloges, boucles, aléa ; `seconds` depuis
    /// l'image précédente, `shown` : la source vient d'être affichée.
    pub fn tick(&mut self, key: u64, seconds: f32, shown: bool) {
        if !self.created {
            self.created = true;
            self.rand_instance_f = rand01();
            self.rand_activation_f = rand01();
        }
        if key != self.key {
            self.key = key;
            self.shader_start_time = 0.0;
        }
        if self.shader_start_time == 0.0 {
            self.shader_start_time = self.elapsed_time + seconds;
        }
        self.elapsed_time += seconds;
        self.elapsed_time_loop += seconds;
        if self.elapsed_time_loop > 1.0 {
            self.elapsed_time_loop -= 1.0;
            self.loops += 1;
            if self.loops >= 4_194_304 {
                self.loops = -self.loops;
            }
        }
        if !self.enabled {
            self.enabled = true;
            self.shader_enable_time = self.elapsed_time;
        }
        // Rendu à cette image : la source est active et affichée.
        if shown {
            self.shader_active_time = 0.0;
            self.shader_show_time = 0.0;
        } else {
            self.shader_active_time += seconds;
            self.shader_show_time += seconds;
        }
        self.rand_f = rand01();
    }
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn i32b(v: i32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// `vec4_from_rgba`
fn from_rgba(c: u32) -> [f32; 4] {
    [0, 8, 16, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0)
}

/// `vec4_to_rgba` (`gs_float_to_u8` : arrondi).
fn to_rgba(v: [f32; 4]) -> u32 {
    v.iter().enumerate().fold(0u32, |acc, (i, f)| acc | (u32::from((f * 255.0 + 0.5) as u8) << (8 * i)))
}

fn floats_of(v: &[u8], n: usize) -> Option<Vec<f32>> {
    (0..n).map(|i| v.get(i * 4..i * 4 + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap()))).collect()
}

/// `shader_filter_update` : valeurs par défaut que l'effet donne à ses
/// paramètres (posées dans les réglages, comme `obs_data_set_default_*`).
pub fn param_defaults(c: &Compiled, s: &mut Data) {
    param_defaults_for(c, s, false);
}

fn param_defaults_for(c: &Compiled, s: &mut Data, transition: bool) {
    for p in user_params(c, transition) {
        let d = &p.default;
        let has = !d.is_empty();
        let slider = p.widget_type.as_deref() == Some("slider");
        match p.kind() {
            ParamType::Bool if has => s.set_default_bool(&p.name, d[0] != 0),
            ParamType::Float if has => {
                if let Some(v) = floats_of(d, 1) {
                    s.set_default_double(&p.name, f64::from(v[0]));
                }
            }
            ParamType::Int if has => {
                if let Some(b) = d.get(..4) {
                    s.set_default_int(&p.name, i64::from(i32::from_le_bytes(b.try_into().unwrap())));
                }
            }
            ParamType::Vec2 if has => {
                for (i, v) in floats_of(d, 2).unwrap_or_default().into_iter().enumerate() {
                    s.set_default_double(&format!("{}_{i}", p.name), f64::from(v));
                }
            }
            ParamType::Vec3 | ParamType::Vec4 => {
                let n = if p.kind() == ParamType::Vec3 { 3 } else { 4 };
                let v = if has { floats_of(d, n) } else { None };
                if slider {
                    for (i, v) in v.unwrap_or_default().into_iter().enumerate() {
                        s.set_default_double(&format!("{}_{i}", p.name), f64::from(v));
                    }
                } else {
                    // `vec4_from_vec3` met w à 0 ; sans défaut, blanc.
                    let c = match v {
                        Some(v) => to_rgba([v[0], v[1], v[2], v.get(3).copied().unwrap_or(0.0)]),
                        None => 0xFFFF_FFFF,
                    };
                    s.set_default_int(&p.name, i64::from(c));
                }
            }
            ParamType::Texture if has && !s.has_user_value(&p.name) => {
                let path = String::from_utf8_lossy(d.strip_suffix(&[0]).unwrap_or(d)).into_owned();
                if path.is_empty() {
                    continue;
                }
                if std::path::Path::new(&path).is_file() {
                    s.set_default_string(&p.name, &abs_path(&path));
                } else if let Some(dir) = data_dir() {
                    let t = format!("{}/textures/{path}", dir.to_string_lossy().replace('\\', "/"));
                    if std::path::Path::new(&t).is_file() {
                        s.set_default_string(&p.name, &abs_path(&t));
                    }
                }
            }
            ParamType::String if has => {
                s.set_default_string(&p.name, &String::from_utf8_lossy(d.strip_suffix(&[0]).unwrap_or(d)));
            }
            _ => {}
        }
    }
}

/// `os_get_abs_path_ptr` (barres obliques d'OBS).
fn abs_path(p: &str) -> String {
    std::path::absolute(p).map_or_else(|_| p.to_owned(), |a| a.to_string_lossy().replace('\\', "/"))
}

/// Dossier de données du plugin installé avec OBS
/// (`obs_get_module_data_path`).
pub fn data_dir() -> Option<std::path::PathBuf> {
    let root = crate::encoder_props::installed_obs_bin_dir()?.parent()?.parent()?.to_path_buf();
    let d = root.join("data").join("obs-plugins").join("obs-shaderfilter");
    d.is_dir().then_some(d)
}

/// `get_defaults` du filtre et valeurs par défaut de son effet.
pub fn defaults(s: &mut Data) {
    s.set_default_string("shader_text", DEFAULT_IMAGE_SHADER);
    if let Loaded::Ok(c) = load(s) {
        param_defaults(&c, s);
    }
}

/// Effet `render_output.effect`, compilé une fois.
fn output_effect() -> Option<Arc<Effect>> {
    static E: std::sync::OnceLock<Option<Arc<Effect>>> = std::sync::OnceLock::new();
    E.get_or_init(|| match effect::create(RENDER_OUTPUT, "render_output.effect", &|_| None) {
        Ok(e) => Some(Arc::new(e)),
        Err(e) => {
            log::warn!("[obs-shaderfilter] Unable to load render_output.effect file.  Errors:\n{e}");
            None
        }
    })
    .clone()
}

/// Ce qu'il faut au rendu : image d'un fichier (texture du moteur) et
/// source nommée (rang dans les sources lues, taille).
pub(crate) trait Inputs {
    fn image(&mut self, param: &str, path: &str) -> Option<(obs_video::TexId, (u32, u32))>;
    fn source(&mut self, name: &str) -> Option<(usize, (u32, u32))>;
    /// Textures gardées d'une image à l'autre (`which` : 0 l'entrée, 1 la
    /// sortie) : celle de l'image précédente (`None` tant qu'aucune n'a été
    /// rendue) et celle où rendre l'image en cours (`previous_input_texrender`
    /// / `input_texrender` échangées à chaque image).
    fn previous(&mut self, which: usize, size: (u32, u32)) -> Option<(Option<obs_video::TexId>, obs_video::TexId)>;
    /// Derniers niveaux du vumètre de la source audio nommée, sinon de la
    /// source du filtre (`None` : pas de source avec du son).
    fn audio(&mut self, name: &str) -> Option<obs_audio::Levels>;
}

const MIN_AUDIO_THRESHOLD: f32 = -60.0;

/// `convert_db_to_linear` du plugin.
fn db_to_linear(db: f32) -> f32 {
    if db <= MIN_AUDIO_THRESHOLD || db > 0.0 {
        return 0.0;
    }
    ((db - MIN_AUDIO_THRESHOLD) / -MIN_AUDIO_THRESHOLD).clamp(0.0, 1.0)
}

/// `shader_filter_audio_callback` : canal le plus fort (0 dB exact ignoré).
fn loudest(v: &[f32]) -> f32 {
    db_to_linear(v.iter().fold(MIN_AUDIO_THRESHOLD, |m, &x| if x > m && x != 0.0 { x } else { m }))
}

/// Dessins à rendre dans une texture gardée avant ceux du filtre : texture,
/// taille, dessins (la cible du filtre y est encore `FILTER_INPUT`), format.
pub(crate) type Capture = (obs_video::TexId, (u32, u32), Vec<obs_video::Node>, obs_video::Depth);

/// Rendu d'un filtre : taille de sortie, dessins et textures à rendre
/// d'abord, dans l'ordre.
pub(crate) struct Rendered {
    pub size: (u32, u32),
    pub nodes: Vec<obs_video::Node>,
    pub captures: Vec<Capture>,
}

/// Mélange coupé, ONE / ZERO (`gs_enable_blending(false)`).
const NO_BLEND: obs_video::Blend =
    obs_video::Blend::Funcs { enabled: false, src_c: 1, dst_c: 0, src_a: 1, dst_a: 0, op: 0 };
/// `gs_reset_blend_state`
const RESET_BLEND: obs_video::Blend =
    obs_video::Blend::Funcs { enabled: true, src_c: 4, dst_c: 5, src_a: 1, dst_a: 5, op: 0 };

/// Clé des pipelines de `render_output.effect`.
const OUTPUT_KEY: u64 = 1 << 58;

/// Une passe de chaque technique `tech` de l'effet, sur `[0, w] × [0, h]`.
#[allow(clippy::too_many_arguments)]
fn passes(
    effect: &Arc<Effect>,
    key: u64,
    tech: &str,
    values: &[(String, Vec<u8>)],
    textures: &[(String, obs_video::FxTex, bool)],
    size: (u32, u32),
    blend: obs_video::Blend,
    srgb: bool,
) -> Vec<obs_video::Node> {
    let Some(ti) = effect.techniques.iter().position(|t| t.name == tech) else { return Vec::new() };
    (0..effect.techniques[ti].passes.len())
        .map(|pi| {
            obs_video::Node::Effect(Box::new(obs_video::EffectNode {
                effect: effect.clone(),
                key,
                technique: ti,
                pass: pi,
                values: values.to_vec(),
                textures: textures.to_vec(),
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

/// Valeurs posées (`gs_effect_set_*`) et textures d'un dessin d'effet.
type Values = Vec<(String, Vec<u8>)>;
type Textures = Vec<(String, obs_video::FxTex, bool)>;

/// Valeurs de l'effet (`shader_filter_set_effect_params`) : uniformes du
/// plugin puis paramètres réglables, textures comprises ; `base` taille de
/// la cible, `total` avec les marges.
#[allow(clippy::too_many_arguments)]
fn shader_values(
    c: &Compiled,
    st: &State,
    s: &Data,
    base: (u32, u32),
    total: (u32, u32),
    (left, top): (i32, i32),
    transition: bool,
    inputs: &mut dyn Inputs,
) -> (Values, Textures) {
    use crate::scripting_lua::gfx::SOURCE_REF;
    use obs_video::FxTex;
    let (bwf, bhf) = (base.0 as f32, base.1 as f32);
    let (tw, th) = (total.0 as f32, total.1 as f32);
    let mut values: Vec<(String, Vec<u8>)> = Vec::new();
    let mut set = |name: &str, v: Vec<u8>| {
        if c.has(name) {
            values.push((name.to_owned(), v));
        }
    };
    set("uv_scale", f32s(&[tw / bwf, th / bhf]));
    set("uv_offset", f32s(&[-left as f32 / bwf, -top as f32 / bhf]));
    set("uv_pixel_interval", f32s(&[1.0 / bwf, 1.0 / bhf]));
    // `current_time_*` : heure de Windows (UTC pour les millisecondes,
    // heure locale pour le reste, comme `GetSystemTime` et `localtime`).
    {
        use chrono::{Datelike, Timelike};
        let utc = chrono::Utc::now();
        let lt = chrono::Local::now();
        set("current_time_ms", i32b((utc.timestamp_subsec_millis() % 1000) as i32));
        set("current_time_sec", i32b(lt.second() as i32));
        set("current_time_min", i32b(lt.minute() as i32));
        set("current_time_hour", i32b(lt.hour() as i32));
        set("current_time_day_of_week", i32b(lt.weekday().num_days_from_sunday() as i32));
        set("current_time_day_of_month", i32b(lt.day() as i32));
        set("current_time_month", i32b(lt.month0() as i32));
        set("current_time_day_of_year", i32b(lt.ordinal0() as i32));
        set("current_time_year", i32b(lt.year() - 1900));
    }
    set("elapsed_time", f32s(&[st.elapsed_time]));
    set("elapsed_time_start", f32s(&[st.elapsed_time - st.shader_start_time]));
    set("elapsed_time_show", f32s(&[st.shader_show_time]));
    set("elapsed_time_active", f32s(&[st.shader_active_time]));
    set("elapsed_time_enable", f32s(&[st.elapsed_time - st.shader_enable_time]));
    set("uv_size", f32s(&[tw, th]));
    // `os_gettime_ns() / 1e9` : horloge monotone, pas l'heure Unix (qu'un
    // `float` ne tiendrait qu'à la minute près).
    set("local_time", f32s(&[(crate::scripting_lua::gettime_ns() as f64 / 1e9) as f32]));
    // Vumètre (`OBS_FADER_LOG`) de « Audio source » ou de la source du
    // filtre, seulement si l'effet en lit les valeurs.
    let (peak, magnitude) = if c.has("audio_peak") || c.has("audio_magnitude") {
        inputs.audio(s.get_string("audio_source")).map_or((0.0, 0.0), |l| (loudest(&l.peak), loudest(&l.magnitude)))
    } else {
        (0.0, 0.0)
    };
    set("audio_peak", f32s(&[peak]));
    set("audio_magnitude", f32s(&[magnitude]));
    set("loops", i32b(st.loops));
    set("loop_second", f32s(&[st.elapsed_time_loop]));
    set("rand_f", f32s(&[st.rand_f]));
    set("rand_activation_f", f32s(&[st.rand_activation_f]));
    set("rand_instance_f", f32s(&[st.rand_instance_f]));
    // Paramètres du shader (`shader_filter_set_effect_params`).
    let mut textures: Vec<(String, FxTex, bool)> = Vec::new();
    let slider = |p: &Param| p.widget_type.as_deref() == Some("slider");
    for p in user_params(c, transition) {
        let n = p.name.as_str();
        match p.kind() {
            ParamType::Bool => values.push((n.into(), i32b(i32::from(s.get_bool(n))))),
            ParamType::Float => values.push((n.into(), f32s(&[s.get_double(n) as f32]))),
            ParamType::Int => values.push((n.into(), i32b(s.get_int(n) as i32))),
            ParamType::Vec2 => {
                let v: Vec<f32> = (0..2).map(|i| s.get_double(&format!("{n}_{i}")) as f32).collect();
                values.push((n.into(), f32s(&v)));
            }
            ParamType::Vec3 | ParamType::Vec4 => {
                let k = if p.kind() == ParamType::Vec3 { 3 } else { 4 };
                let v: Vec<f32> = if slider(p) {
                    (0..k).map(|i| s.get_double(&format!("{n}_{i}")) as f32).collect()
                } else {
                    from_rgba(s.get_int(n) as u32)[..k].to_vec()
                };
                values.push((n.into(), f32s(&v)));
            }
            ParamType::Texture => {
                let src = s.get_string(&format!("{n}_source"));
                if !src.is_empty()
                    && let Some((k, size)) = inputs.source(src)
                {
                    // Rendu de la source à sa taille, sur fond transparent.
                    let node = obs_video::Node::Texture {
                        xf: obs_scene::Affine2::IDENTITY,
                        width: 0.0,
                        height: 0.0,
                        tex: SOURCE_REF + k as obs_video::TexId,
                        blend: obs_video::Blend::Straight,
                        srgb: true,
                        point: false,
                    };
                    textures.push((n.into(), FxTex::Nodes { width: size.0, height: size.1, nodes: vec![node] }, false));
                } else {
                    let path = s.get_string(n);
                    if let Some((id, _)) = (!path.is_empty()).then(|| inputs.image(n, path)).flatten() {
                        textures.push((n.into(), FxTex::Tex(id), false));
                    }
                }
            }
            _ => {}
        }
    }
    (values, textures)
}

/// `shader_filter_tick` puis `shader_filter_render` : taille de sortie et
/// dessin (la cible du filtre y est `FILTER_INPUT`, une source lue par un
/// paramètre `SOURCE_REF` + son rang) ; `None` : le filtre passe
/// (`obs_source_skip_video_filter`).
pub(crate) fn render(
    st: &mut State,
    s: &Data,
    base: (u32, u32),
    seconds: f32,
    shown: bool,
    inputs: &mut dyn Inputs,
) -> Option<Rendered> {
    use crate::scripting_lua::gfx::FILTER_INPUT;
    use obs_video::FxTex;
    let Loaded::Ok(c) = load(s) else { return None };
    let (bw, bh) = base;
    if bw == 0 || bh == 0 {
        return None;
    }
    // `shader_filter_update` : marges.
    let geti = |k: &str| s.get_int(k) as i32;
    let (left, right, top, bottom) =
        (geti("expand_left"), geti("expand_right"), geti("expand_top"), geti("expand_bottom"));
    let tw = left + bw as i32 + right;
    let th = top + bh as i32 + bottom;
    if tw <= 0 || th <= 0 {
        return None;
    }
    let total = (tw as u32, th as u32);
    st.tick(c.key, seconds, shown);
    let mut s = s.clone();
    param_defaults(&c, &mut s);
    let (values, mut textures) = shader_values(&c, st, &s, base, total, (left, top), false, inputs);
    // Cible sans alpha prémultiplié (sauf `USE_PM_ALPHA`), étirée aux
    // marges (`get_input_source`).
    let base_fx = crate::scripting_lua::gfx::base_effect(crate::scripting_lua::gfx::EFFECT_DEFAULT)?;
    let input = passes(
        &base_fx,
        crate::scripting_lua::gfx::fx_key(crate::scripting_lua::gfx::EFFECT_DEFAULT),
        if c.pm_alpha { "Draw" } else { "DrawAlphaDivide" },
        &[],
        &[("image".into(), FxTex::Tex(FILTER_INPUT), true)],
        total,
        NO_BLEND,
        true,
    );
    // `previous_image`, `previous_output` : entrée et sortie rendues dans
    // des textures gardées, celles de l'image précédente lues par le shader
    // (aucune encore : texture vide).
    let empty = || FxTex::Nodes { width: total.0, height: total.1, nodes: Vec::new() };
    let mut captures = Vec::new();
    let image = match c.has("previous_image").then(|| inputs.previous(0, total)).flatten() {
        Some((read, write)) => {
            captures.push((write, total, input, obs_video::Depth::Unorm8));
            textures.push(("previous_image".into(), read.map_or_else(empty, FxTex::Tex), false));
            FxTex::Tex(write)
        }
        None => FxTex::Nodes { width: total.0, height: total.1, nodes: input },
    };
    textures.insert(0, ("image".into(), image, false));
    let prev_out = c.has("previous_output").then(|| inputs.previous(1, total)).flatten();
    if let Some((read, _)) = prev_out {
        textures.push(("previous_output".into(), read.map_or_else(empty, FxTex::Tex), false));
    }
    // Le shader (`render_shader`).
    let shaded = passes(&c.effect, c.key, "Draw", &values, &textures, total, NO_BLEND, false);
    let output = match prev_out {
        Some((_, write)) => {
            captures.push((write, total, shaded, obs_video::Depth::Unorm8));
            FxTex::Tex(write)
        }
        None => FxTex::Nodes { width: total.0, height: total.1, nodes: shaded },
    };
    // Sortie (`draw_output`) : `render_output.effect`.
    let out = output_effect()?;
    let nodes =
        passes(&out, OUTPUT_KEY, "Draw", &[], &[("output_image".into(), output, false)], total, RESET_BLEND, true);
    Some(Rendered { size: total, nodes, captures })
}

/// Mélange d'`obs_transition_video_render2` : ONE, INVSRCALPHA.
const TRANSITION_BLEND: obs_video::Blend =
    obs_video::Blend::Funcs { enabled: true, src_c: 1, dst_c: 5, src_a: 1, dst_a: 5, op: 0 };

/// `shader_filter_tick` puis `shader_transition_video_callback` au temps
/// `t` : A et B rendus à `size` sur fond vidé (absents : texture
/// transparente), lus tels quels (espace sRGB : `convert_linear`), le
/// shader dessiné une fois, cible en sRGB. Effet qui ne compile pas : rien
/// n'est dessiné, comme le plugin.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_transition(
    st: &mut State,
    s: &Data,
    size: (u32, u32),
    seconds: f32,
    t: f32,
    a: Option<Vec<obs_video::Node>>,
    b: Option<Vec<obs_video::Node>>,
    inputs: &mut dyn Inputs,
) -> Vec<obs_video::Node> {
    use obs_video::FxTex;
    let Loaded::Ok(c) = load(s) else { return Vec::new() };
    if size.0 == 0 || size.1 == 0 {
        return Vec::new();
    }
    // `shader_filter_tick` : marges lues dans les réglages (la transition
    // ne les propose pas : 0), pas de source parente (temps d'affichage et
    // d'activité à 0).
    let geti = |k: &str| s.get_int(k) as i32;
    let (left, right, top, bottom) =
        (geti("expand_left"), geti("expand_right"), geti("expand_top"), geti("expand_bottom"));
    let total = ((left + size.0 as i32 + right).max(0) as u32, (top + size.1 as i32 + bottom).max(0) as u32);
    st.tick(c.key, seconds, true);
    let mut s = s.clone();
    param_defaults_for(&c, &mut s, true);
    let (mut values, mut textures) = shader_values(&c, st, &s, size, total, (left, top), true, inputs);
    let tex =
        |n: Option<Vec<obs_video::Node>>| FxTex::Nodes { width: size.0, height: size.1, nodes: n.unwrap_or_default() };
    if c.has("image") {
        let half = if t < 0.5 { a.clone() } else { b.clone() };
        textures.push(("image".into(), tex(half), false));
    }
    if c.has("image_a") {
        textures.push(("image_a".into(), tex(a), false));
    }
    if c.has("image_b") {
        textures.push(("image_b".into(), tex(b), false));
    }
    if c.has("convert_linear") {
        values.push(("convert_linear".into(), i32b(1)));
    }
    if c.has("transition_time") {
        values.push(("transition_time".into(), f32s(&[t])));
    }
    passes(&c.effect, c.key, "Draw", &values, &textures, size, TRANSITION_BLEND, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn examples() -> Option<std::path::PathBuf> {
        let d = crate::settings_general::obs_data_dir()?.parent()?.join("obs-plugins").join("obs-shaderfilter");
        d.is_dir().then_some(d)
    }

    /// Les exemples livrés avec le plugin se compilent, sauf ceux qui
    /// demandent les conversions implicites de HLSL (scalaire en booléen ou
    /// en vecteur, vecteur tronqué), plusieurs sorties ou une constante
    /// locale comme taille de tableau.
    #[test]
    fn exemples_compiles() {
        let Some(dir) = examples() else { return };
        let mut all: Vec<_> = std::fs::read_dir(dir.join("examples")).unwrap().flatten().map(|e| e.path()).collect();
        all.sort();
        let mut failed = Vec::new();
        for p in &all {
            let file = p.to_string_lossy().replace('\\', "/");
            let mut s = Data::new();
            s.set_bool("from_file", true);
            s.set_string("shader_file_name", &file);
            s.set_bool("override_entire_effect", file.ends_with(".effect"));
            let (text, t) = effect_text(&s).unwrap().unwrap();
            if let Err(e) = compile_text(&text, t) {
                if std::env::var_os("OBS_SF_ERRORS").is_some() {
                    eprintln!("=== {}\n{}", p.display(), e.lines().take(40).collect::<Vec<_>>().join("\n"));
                }
                failed.push(p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
        println!("{} / {} compilés", all.len() - failed.len(), all.len());
        assert!(all.len() >= 160, "{}", all.len());
        assert!(failed.is_empty(), "{failed:?}");
    }
}
