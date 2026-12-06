//! « Move Value » de Move (`move-value-filter.c`) : un réglage de la
//! source du filtre, ou d'un autre de ses filtres, glisse d'une valeur à
//! l'autre (nombre, couleur, texte formaté, saisie lettre à lettre), ou
//! tous ses réglages à la fois.

use super::value_fmt::{
    printf_double, rand_between, rand_between_double, rand_between_float, scan_uints, sscanf_double, strftime_gm,
    to_linear, to_nonlinear, vec4_from_rgba, vec4_to_rgba,
};
use super::*;
use obs_data::Number;
use obs_properties::{Property, PropertyKind, PropertyType};

pub const VALUE_ID: &str = "move_value_filter";
pub const AUDIO_VALUE_ID: &str = "move_audio_value_filter";
pub const VALUE_NAME: &str = "Move Value";

const VOLUME: &str = "source_volume";
const BALANCE: &str = "source_balance";

pub const VALUE_UNKNOWN: i64 = 0;
pub const VALUE_INT: i64 = 1;
pub const VALUE_FLOAT: i64 = 2;
pub const VALUE_COLOR: i64 = 3;
pub const VALUE_TEXT: i64 = 4;
pub const VALUE_COLOR_ALPHA: i64 = 5;

pub const FORMAT_DECIMALS: i64 = 0;
pub const FORMAT_FLOAT: i64 = 1;
pub const FORMAT_TIME: i64 = 2;

pub const TYPE_SINGLE: i64 = 0;
pub const TYPE_SETTINGS: i64 = 1;
pub const TYPE_RANDOM: i64 = 2;
pub const TYPE_ADD: i64 = 3;
pub const TYPE_TYPING: i64 = 4;

/// Réglages d'un « Move Source » vus comme des nombres : nom, objet, clé,
/// réel (sinon entier), libellé.
const MOVE_SOURCE_VALUES: [(&str, Option<&str>, &str, bool, &str); 11] = [
    ("pos.x", Some("pos"), "x", true, "Position X"),
    ("pos.y", Some("pos"), "y", true, "Position Y"),
    ("scale.x", Some("scale"), "x", true, "Échelle X"),
    ("scale.y", Some("scale"), "y", true, "Échelle Y"),
    ("bounds.x", Some("bounds"), "x", true, "Cadre X"),
    ("bounds.y", Some("bounds"), "y", true, "Cadre Y"),
    ("crop.left", Some("crop"), "left", false, "Rognage gauche"),
    ("crop.top", Some("crop"), "top", false, "Rognage haut"),
    ("crop.right", Some("crop"), "right", false, "Rognage droite"),
    ("crop.bottom", Some("crop"), "bottom", false, "Rognage bas"),
    ("rot", None, "rot", true, "Rotation"),
];

pub(super) fn is_value_filter(id: &str) -> bool {
    id == VALUE_ID || id == AUDIO_VALUE_ID
}

/// Un réglage suivi en mode « Réglages » (élément du tableau `settings`).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub value_type: i64,
    pub from: Number,
    pub to: Number,
}

/// `struct move_value_info`
#[derive(Clone, Debug, Default)]
pub struct MoveValue {
    /// Filtre visé (son uuid ; `None` : la source du filtre).
    pub filter: Option<String>,
    pub setting_filter_name: Option<String>,
    pub setting_name: String,
    pub int_to: i64,
    pub int_value: i64,
    pub int_from: i64,
    pub int_min: i64,
    pub int_max: i64,
    pub decimals: i32,
    pub double_to: f64,
    pub double_value: f64,
    pub double_from: f64,
    pub double_min: f64,
    pub double_max: f64,
    pub color_to: [f32; 4],
    pub color_value: [f32; 4],
    pub color_from: [f32; 4],
    pub color_min: [f32; 4],
    pub color_max: [f32; 4],
    /// Textes en UTF-16 (`wchar_t` de Windows).
    pub text_from: Vec<u16>,
    pub text_to: Vec<u16>,
    pub text_same: usize,
    pub text_step: usize,
    pub text_steps: usize,
    pub settings: Option<Vec<Entry>>,
    pub move_value_type: i64,
    pub value_type: i64,
    pub format_type: i64,
    pub format: String,
}

/// `move_value_defaults`
pub fn value_defaults(s: &mut Data) {
    base_defaults(s);
    s.set_default_bool("single_setting", true);
    s.set_default_bool("custom_duration", true);
    s.set_default_int("easing_match", EASE_IN_OUT);
    s.set_default_int("easing_function_match", EASING_CUBIC);
}

/// `parse_text` : nombre lu dans le texte selon le format.
pub fn parse_text(format_type: i64, format: &str, text: &str) -> f64 {
    let (f, t) = (format.as_bytes(), text.as_bytes());
    let find = |pat: &str| format.find(pat);
    match format_type {
        FORMAT_FLOAT => {
            // Premier « % » suivi d'un chiffre ou d'un point.
            let numeric = |k: usize| f.get(k + 1).is_some_and(|c| c.is_ascii_digit() || *c == b'.');
            let mut pos = find("%");
            while let Some(k) = pos
                && !numeric(k)
            {
                pos = format[k + 1..].find('%').map(|x| x + k + 1);
            }
            match pos {
                Some(len) if t.len() > len && t[..len] == f[..len] => {
                    sscanf_double(&String::from_utf8_lossy(&t[len..]), "%lf")
                }
                _ => sscanf_double(text, format),
            }
        }
        FORMAT_TIME => {
            let (mut hour, mut min, mut sec) = (0u32, 0u32, 0u32);
            let at = |k: usize| (k < t.len()).then(|| &t[k..]);
            if let Some(k) = find("%X").or_else(|| find("%H:%M:%S")) {
                if let Some(r) = at(k) {
                    let v = scan_uints(r, 3);
                    for (dst, x) in [&mut hour, &mut min, &mut sec].into_iter().zip(v) {
                        *dst = x;
                    }
                }
            } else if let Some(k) = find("%R").or_else(|| find("%H:%M")) {
                if let Some(r) = at(k) {
                    let v = scan_uints(r, 2);
                    for (dst, x) in [&mut hour, &mut min].into_iter().zip(v) {
                        *dst = x;
                    }
                }
            } else if let Some(k) = find("%M:%S") {
                if let Some(r) = at(k) {
                    let v = scan_uints(r, 2);
                    for (dst, x) in [&mut min, &mut sec].into_iter().zip(v) {
                        *dst = x;
                    }
                }
            } else {
                // Sans contrôle de longueur dans le plugin : un texte trop
                // court ne donne rien ici.
                for (code, dst) in [("%S", &mut sec), ("%M", &mut min), ("%H", &mut hour)] {
                    if let Some(k) = find(code)
                        && k <= t.len()
                        && let Some(&x) = scan_uints(&t[k..], 1).first()
                    {
                        *dst = x;
                    }
                }
            }
            f64::from(hour.wrapping_mul(3600).wrapping_add(min.wrapping_mul(60)).wrapping_add(sec))
        }
        _ => obs_util::cfmt::strtod(text),
    }
}

/// Texte du réglage à `v` (`move_value_tick`, `MOVE_VALUE_TEXT`).
pub fn format_text(format_type: i64, format: &str, decimals: i32, v: f64) -> String {
    match format_type {
        FORMAT_FLOAT => printf_double(format, v),
        FORMAT_TIME => strftime_gm(format, v as i64),
        _ if decimals >= 0 => printf_double(&format!("%.{decimals}f"), v),
        _ => {
            let factor = 10f64.powf(-f64::from(decimals));
            printf_double("%.0f", (v / factor).floor() * factor)
        }
    }
}

/// Une écriture dans les réglages de la cible.
type Write = Box<dyn FnOnce(&mut Data)>;

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Mélange de deux couleurs linéaires, alpha compris.
fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|k| (1.0 - t) * a[k] + t * b[k])
}

/// `load_move_source_setting`
fn load_move_source_setting(
    list: &mut Vec<Entry>,
    to: &Data,
    from: &Data,
    obj: Option<&str>,
    var: &str,
    name: &str,
    float: bool,
) {
    let o = match obj {
        Some(o) => from.get_obj(o).cloned(),
        None => Some(from.clone()),
    };
    let o = o.unwrap_or_default();
    let k = match list.iter().position(|e| e.name == name) {
        Some(k) => k,
        None => {
            list.push(Entry {
                name: name.to_owned(),
                value_type: VALUE_UNKNOWN,
                from: Number::Int(0),
                to: Number::Int(0),
            });
            list.len() - 1
        }
    };
    let e = &mut list[k];
    if float {
        e.value_type = VALUE_FLOAT;
        e.to = Number::Double(to.get_double(name));
        e.from = Number::Double(o.get_double(var));
    } else {
        e.value_type = VALUE_INT;
        e.to = Number::Int(to.get_int(name));
        e.from = Number::Int(o.get_int(var));
    }
}

/// `load_move_source_properties`
fn load_move_source_properties(list: &mut Vec<Entry>, to: &Data, from: &Data) {
    for (name, obj, var, float, _) in MOVE_SOURCE_VALUES {
        load_move_source_setting(list, to, from, obj, var, name, float);
    }
}

/// `load_properties` : chaque propriété visible de la cible donne (ou
/// met à jour) un élément du tableau ; `to` reçoit les valeurs par défaut
/// de la cible.
fn load_properties(props: &Properties, list: &mut Vec<Entry>, to: &mut Data, from: &Data) {
    for p in props.iter() {
        let name = p.name();
        if !p.visible() {
            continue;
        }
        let ty = p.property_type();
        if ty == PropertyType::Group {
            if let Some(g) = p.group_content() {
                load_properties(g, list, to, from);
            }
            continue;
        }
        let value_type = match ty {
            PropertyType::Int => VALUE_INT,
            PropertyType::Float => VALUE_FLOAT,
            PropertyType::Color => VALUE_COLOR,
            PropertyType::ColorAlpha => VALUE_COLOR_ALPHA,
            _ => continue,
        };
        let k = match list.iter().position(|e| e.name == name) {
            Some(k) => k,
            None => {
                list.push(Entry { name: name.to_owned(), value_type, from: Number::Int(0), to: Number::Int(0) });
                list.len() - 1
            }
        };
        let e = &mut list[k];
        e.value_type = value_type;
        if value_type == VALUE_FLOAT {
            if from.has_default_value(name) {
                to.set_default_double(name, from.get_default_double(name));
            }
            e.to = Number::Double(to.get_double(name));
            e.from = Number::Double(from.get_double(name));
        } else {
            if from.has_default_value(name) {
                to.set_default_int(name, from.get_default_int(name));
            }
            e.to = Number::Int(to.get_int(name));
            e.from = Number::Int(from.get_int(name));
        }
    }
}

/// Valeur d'un réglage de « Move Source » (`pos.x`…) lue dans ses réglages.
fn move_source_value(ss: &Data, name: &str) -> Option<Number> {
    let (_, obj, var, float, _) = MOVE_SOURCE_VALUES.iter().find(|v| v.0 == name)?;
    let o = match obj {
        Some(o) => ss.get_obj(o)?,
        None => ss,
    };
    Some(if *float { Number::Double(o.get_double(var)) } else { Number::Int(o.get_int(var)) })
}

impl MoveFilters {
    fn mv(&mut self, i: usize) -> Option<&mut MoveValue> {
        match &mut self.list[i].kind {
            Kind::Value(v) => Some(v),
            _ => None,
        }
    }

    /// Filtre de `parent` nommé `name`.
    fn filter_uuid(w: &dyn World, parent: &str, name: &str) -> Option<String> {
        w.filters(parent).into_iter().find(|(_, n, _)| n == name).map(|(u, ..)| u)
    }

    fn filter_exists(w: &dyn World, parent: &str, uuid: &str) -> bool {
        w.filters(parent).iter().any(|(u, ..)| u == uuid)
    }

    /// Source du réglage au départ : le filtre nommé s'il y en a un (et
    /// qu'il existe encore), sinon la source du filtre. `None` : rien.
    fn named_target(&mut self, w: &dyn World, i: usize) -> Option<Option<String>> {
        let parent = self.list[i].parent.clone();
        let mv = self.mv(i)?;
        if mv.setting_filter_name.as_deref().is_some_and(|n| !n.is_empty()) {
            let f = mv.filter.clone()?;
            Self::filter_exists(w, &parent, &f).then_some(Some(f))
        } else {
            Some(None)
        }
    }

    /// Source du réglage pendant le mouvement : le filtre retenu s'il
    /// existe encore, sinon la source du filtre.
    fn kept_target(&mut self, w: &dyn World, i: usize) -> Option<Option<String>> {
        let parent = self.list[i].parent.clone();
        match self.mv(i)?.filter.clone() {
            Some(f) => Self::filter_exists(w, &parent, &f).then_some(Some(f)),
            None => Some(None),
        }
    }

    pub(super) fn write_settings(&mut self, w: &mut dyn World, i: usize, s: &Data) {
        self.list[i].settings = s.clone();
        let (p, u) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        w.set_filter_settings(&p, &u, s);
    }

    /// `move_values_load_properties` : le tableau suit les propriétés de
    /// la cible ; vidé sans cible (ou si c'est le filtre lui-même).
    fn load_values(&mut self, w: &dyn World, i: usize, src: Option<Option<String>>, s: &mut Data) {
        let (parent, me) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        let target =
            src.filter(|f| f.as_deref() != Some(me.as_str())).and_then(|f| w.value_target(&parent, f.as_deref(), true));
        let Some(mv) = self.mv(i) else { return };
        let list = mv.settings.get_or_insert_with(Vec::new);
        match target {
            Some(t) => {
                list.retain(|e| t.props.as_ref().is_some_and(|p| p.get(&e.name).is_some()));
                if t.id == SOURCE_ID {
                    load_move_source_properties(list, s, &t.settings);
                }
                if let Some(p) = &t.props {
                    load_properties(p, list, s, &t.settings);
                }
            }
            None => list.clear(),
        }
    }

    /// `move_value_update`
    pub(super) fn value_update(&mut self, w: &mut dyn World, i: usize) {
        let mut s = self.eff(i);
        self.base_update(w, i, &s);
        let parent = self.list[i].parent.clone();
        let mut user = self.list[i].settings.clone();
        let mut write = false;
        let fname = s.get_string("filter").to_owned();
        let found = Self::filter_uuid(w, &parent, &fname);
        let Some(mv) = self.mv(i) else { return };
        if mv.setting_filter_name.as_deref() != Some(fname.as_str()) {
            mv.setting_filter_name = Some(fname.clone());
            mv.filter = found;
        }
        mv.setting_name = s.get_string("setting_name").to_owned();
        // Ancien réglage « single_setting ».
        if s.has_user_value("single_setting") {
            let t = if s.get_bool("single_setting") { TYPE_SINGLE } else { TYPE_SETTINGS };
            s.set_int("move_value_type", t);
            s.unset_user_value("single_setting");
            user.set_int("move_value_type", t);
            user.unset_user_value("single_setting");
            write = true;
        }
        if s.get_int("move_value_type") != TYPE_SETTINGS {
            mv.settings = None;
        } else {
            mv.settings.get_or_insert_with(Vec::new);
            let src = self.named_target(w, i);
            self.load_values(w, i, src, &mut s);
        }
        let Some(mv) = self.mv(i) else { return };
        mv.move_value_type = s.get_int("move_value_type");
        mv.value_type = s.get_int("value_type");
        mv.format_type = s.get_int("setting_format_type");
        let mut format = s.get_string("setting_format").to_owned();
        let default_format = match mv.format_type {
            FORMAT_FLOAT => Some("%f"),
            FORMAT_TIME => Some("%X"),
            _ => None,
        };
        if let Some(d) = default_format
            && format.is_empty()
        {
            format = d.to_owned();
            user.set_string("setting_format", d);
            write = true;
        }
        mv.format = format;
        mv.decimals = s.get_int("setting_decimals") as i32;
        mv.int_value = s.get_int("setting_int");
        mv.int_min = s.get_int("setting_int_min");
        mv.int_max = s.get_int("setting_int_max");
        mv.double_value = s.get_double("setting_float");
        mv.double_min = s.get_double("setting_float_min");
        mv.double_max = s.get_double("setting_float_max");
        let color = |k: &str| vec4_from_rgba(s.get_int(k) as u32);
        if mv.value_type == VALUE_COLOR {
            mv.color_value = color("setting_color");
            mv.color_min = color("setting_color_min");
            mv.color_max = color("setting_color_max");
        } else if mv.value_type == VALUE_COLOR_ALPHA {
            mv.color_value = color("setting_color_alpha");
            mv.color_min = color("setting_color_alpha_min");
            mv.color_max = color("setting_color_alpha_max");
        }
        mv.text_to = utf16(s.get_string("setting_text"));
        if write {
            self.write_settings(w, i, &user);
        }
        if self.list[i].base.start_trigger == TRIGGER_LOAD {
            self.value_start(w, i);
        }
    }

    /// `move_value_start`
    pub(super) fn value_start(&mut self, w: &mut dyn World, i: usize) {
        let parent = self.list[i].parent.clone();
        let Some(mv) = self.mv(i) else { return };
        if mv.filter.is_none()
            && let Some(n) = mv.setting_filter_name.clone().filter(|n| !n.is_empty())
        {
            let f = Self::filter_uuid(w, &parent, &n);
            if let Some(mv) = self.mv(i) {
                mv.filter = f;
            }
        }
        if !self.start_internal(w, i) || self.list[i].base.reverse {
            return;
        }
        let src = self.named_target(w, i);
        let Some(mv) = self.mv(i) else { return };
        if mv.settings.is_some() {
            let mut s = self.eff(i);
            self.load_values(w, i, src, &mut s);
            return;
        }
        let target = src.and_then(|f| w.value_target(&parent, f.as_deref(), false));
        let (vol, bal) = target.as_ref().map_or((0.0, 0.5), |t| (t.volume, t.balance));
        let ss = target.map(|t| t.settings).unwrap_or_default();
        let Some(mv) = self.mv(i) else { return };
        let name = mv.setting_name.clone();
        match mv.value_type {
            VALUE_INT => {
                mv.int_from = match name.as_str() {
                    VOLUME => (vol * 100.0) as i64,
                    BALANCE => (bal * 100.0) as i64,
                    _ => ss.get_int(&name),
                };
                mv.int_to = match mv.move_value_type {
                    TYPE_RANDOM => rand_between(mv.int_min, mv.int_max),
                    TYPE_ADD => mv.int_from + mv.int_value,
                    _ => mv.int_value,
                };
            }
            VALUE_FLOAT => {
                mv.double_from = match name.as_str() {
                    VOLUME => f64::from(vol) * 100.0,
                    BALANCE => f64::from(bal) * 100.0,
                    _ => ss.get_double(&name),
                };
                mv.double_to = match mv.move_value_type {
                    TYPE_RANDOM => rand_between_double(mv.double_min, mv.double_max),
                    TYPE_ADD => mv.double_from + mv.double_value,
                    _ => mv.double_value,
                };
            }
            VALUE_COLOR | VALUE_COLOR_ALPHA => {
                mv.color_from = to_linear(vec4_from_rgba(ss.get_int(&name) as u32));
                let to = match mv.move_value_type {
                    TYPE_RANDOM => {
                        // Tirés dans l'ordre du plugin : alpha, puis rouge,
                        // vert, bleu.
                        let a = rand_between_float(mv.color_min[3], mv.color_max[3]);
                        let r = rand_between_float(mv.color_min[0], mv.color_max[0]);
                        let g = rand_between_float(mv.color_min[1], mv.color_max[1]);
                        let b = rand_between_float(mv.color_min[2], mv.color_max[2]);
                        [r, g, b, a]
                    }
                    TYPE_ADD => [0, 1, 2, 3].map(|k| mv.color_from[k] + mv.color_value[k]),
                    _ => mv.color_value,
                };
                mv.color_to = to_linear(to);
            }
            VALUE_TEXT => {
                let text = ss.get_string(&name);
                mv.double_from = parse_text(mv.format_type, &mv.format, text);
                match mv.move_value_type {
                    TYPE_RANDOM => mv.double_to = rand_between_double(mv.double_min, mv.double_max),
                    TYPE_ADD => mv.double_to = mv.double_from + mv.double_value,
                    TYPE_TYPING => {
                        mv.text_from = utf16(text);
                        mv.text_step = 0;
                        mv.text_same = mv.text_from.iter().zip(&mv.text_to).take_while(|(a, b)| a == b).count();
                        mv.text_steps = (mv.text_from.len() - mv.text_same) + (mv.text_to.len() - mv.text_same);
                    }
                    _ => mv.double_to = mv.double_value,
                }
            }
            _ => {
                match name.as_str() {
                    VOLUME => {
                        mv.int_from = (vol * 100.0) as i64;
                        mv.double_from = f64::from(vol) * 100.0;
                    }
                    BALANCE => {
                        mv.int_from = (bal * 100.0) as i64;
                        mv.double_from = f64::from(bal) * 100.0;
                    }
                    _ => {
                        mv.int_from = ss.get_int(&name);
                        mv.double_from = ss.get_double(&name);
                    }
                }
                mv.int_to = mv.int_value;
                mv.double_to = mv.double_value;
            }
        }
    }

    /// `move_value_tick`
    pub(super) fn value_tick(&mut self, w: &mut dyn World, i: usize, seconds: f32) {
        let Some(t) = self.base_tick(w, i, seconds) else { return };
        let parent = self.list[i].parent.clone();
        let Some(src) = self.kept_target(w, i) else { return };
        let Some(target) = w.value_target(&parent, src.as_deref(), false) else { return };
        let is_move_source = target.id == SOURCE_ID;
        let (moving, reverse) = (self.list[i].base.moving, self.list[i].base.reverse);
        let Some(mv) = self.mv(i) else { return };
        let name = mv.setting_name.clone();
        let td = f64::from(t);
        let lerp_i = |a: i64, b: i64| ((1.0 - td) * a as f64 + td * b as f64) as i64;
        let lerp_f = |a: f64, b: f64| (1.0 - td) * a + td * b;
        // Écritures dans les réglages de la cible, ou volume et balance.
        let mut writes: Vec<Write> = Vec::new();
        let mut volume: Option<f32> = None;
        let mut balance: Option<f32> = None;
        if let Some(list) = &mv.settings {
            if is_move_source {
                writes.push(Box::new(|d: &mut Data| d.set_string("transform_text", "")));
            }
            for e in list.clone() {
                match e.value_type {
                    VALUE_INT => {
                        let v = lerp_i(e.from.as_int(), e.to.as_int());
                        writes.push(Box::new(move |d: &mut Data| d.set_int(&e.name, v)));
                    }
                    VALUE_FLOAT => {
                        let v = lerp_f(e.from.as_double(), e.to.as_double());
                        writes.push(Box::new(move |d: &mut Data| d.set_double(&e.name, v)));
                    }
                    VALUE_COLOR | VALUE_COLOR_ALPHA => {
                        let a = to_linear(vec4_from_rgba(e.from.as_int() as u32));
                        let b = to_linear(vec4_from_rgba(e.to.as_int() as u32));
                        let v = i64::from(vec4_to_rgba(to_nonlinear(mix(a, b, t))));
                        writes.push(Box::new(move |d: &mut Data| d.set_int(&e.name, v)));
                    }
                    _ => {}
                }
            }
        } else if mv.value_type == VALUE_INT {
            let v = lerp_i(mv.int_from, mv.int_to);
            match name.as_str() {
                VOLUME => volume = Some(v as f32 / 100.0),
                BALANCE => balance = Some(v as f32 / 100.0),
                n => {
                    if is_move_source {
                        writes.push(Box::new(|d: &mut Data| d.set_string("transform_text", "")));
                    }
                    let crop = ["crop.left", "crop.top", "crop.right", "crop.bottom"];
                    match n.strip_prefix("crop.").filter(|_| is_move_source && crop.contains(&n)) {
                        Some(k) => {
                            let k = k.to_owned();
                            writes.push(Box::new(move |d: &mut Data| {
                                if let Some(o) = d.get_obj_mut("crop") {
                                    o.set_int(&k, v);
                                }
                            }));
                        }
                        None => {
                            let n = n.to_owned();
                            writes.push(Box::new(move |d: &mut Data| d.set_int(&n, v)));
                        }
                    }
                }
            }
        } else if mv.value_type == VALUE_FLOAT {
            let v = lerp_f(mv.double_from, mv.double_to);
            match name.as_str() {
                VOLUME => volume = Some((v / 100.0) as f32),
                BALANCE => balance = Some((v / 100.0) as f32),
                n => {
                    if is_move_source {
                        writes.push(Box::new(|d: &mut Data| d.set_string("transform_text", "")));
                    }
                    let nested = ["pos.x", "pos.y", "scale.x", "scale.y", "bounds.x", "bounds.y"];
                    match n.split_once('.').filter(|_| is_move_source && nested.contains(&n)) {
                        Some((o, k)) => {
                            let (o, k) = (o.to_owned(), k.to_owned());
                            writes.push(Box::new(move |d: &mut Data| {
                                if let Some(x) = d.get_obj_mut(&o) {
                                    x.set_double(&k, v);
                                }
                            }));
                        }
                        None => {
                            let n = n.to_owned();
                            writes.push(Box::new(move |d: &mut Data| d.set_double(&n, v)));
                        }
                    }
                }
            }
        } else if mv.value_type == VALUE_COLOR || mv.value_type == VALUE_COLOR_ALPHA {
            let v = i64::from(vec4_to_rgba(to_nonlinear(mix(mv.color_from, mv.color_to, t))));
            writes.push(Box::new(move |d: &mut Data| d.set_int(&name, v)));
        } else if mv.value_type == VALUE_TEXT && mv.move_value_type == TYPE_TYPING {
            let steps = mv.text_steps as f32;
            if moving
                && ((!reverse && t * steps <= mv.text_step as f32) || (reverse && t * steps > mv.text_step as f32))
            {
                return;
            }
            mv.text_step = (t * steps) as usize;
            let removed = mv.text_from.len() - mv.text_same;
            let text = if mv.text_step < removed {
                String::from_utf16_lossy(&mv.text_from[..mv.text_from.len() - mv.text_step])
            } else {
                let len = (mv.text_same + mv.text_step - removed).min(mv.text_to.len());
                String::from_utf16_lossy(&mv.text_to[..len])
            };
            writes.push(Box::new(move |d: &mut Data| d.set_string(&name, &text)));
        } else if mv.value_type == VALUE_TEXT {
            let text = format_text(mv.format_type, &mv.format, mv.decimals, lerp_f(mv.double_from, mv.double_to));
            writes.push(Box::new(move |d: &mut Data| d.set_string(&name, &text)));
        } else {
            let n = name.clone();
            match target.settings.number_type(&name) {
                obs_data::NumberType::Int => {
                    let v = lerp_i(mv.int_from, mv.int_to);
                    match name.as_str() {
                        VOLUME => volume = Some(v as f32 / 100.0),
                        BALANCE => balance = Some(v as f32 / 100.0),
                        _ => writes.push(Box::new(move |d: &mut Data| d.set_int(&n, v))),
                    }
                }
                obs_data::NumberType::Double => {
                    let v = lerp_f(mv.double_from, mv.double_to);
                    match name.as_str() {
                        VOLUME => volume = Some(v as f32 / 100.0),
                        BALANCE => balance = Some(v as f32 / 100.0),
                        _ => writes.push(Box::new(move |d: &mut Data| d.set_double(&n, v))),
                    }
                }
                obs_data::NumberType::Invalid => {}
            }
        }
        // Volume et balance : ceux de la source (un filtre n'a pas de son
        // à lui).
        if src.is_none() {
            if let Some(v) = volume {
                w.set_volume(&parent, v);
            }
            if let Some(b) = balance {
                w.set_balance(&parent, b);
            }
        }
        if !writes.is_empty() {
            w.edit_value_target(&parent, src.as_deref(), &mut |d| {
                for f in std::mem::take(&mut writes) {
                    f(d);
                }
            });
        }
        if !self.list[i].base.moving {
            self.ended(w, i);
        }
    }

    /// Cible des boutons : `None` si elle manque ou si c'est le filtre.
    fn button_target(&mut self, w: &dyn World, i: usize) -> Option<(Option<String>, ValueTarget)> {
        let (parent, me) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        let src = self.kept_target(w, i)?;
        if src.as_deref() == Some(me.as_str()) {
            return None;
        }
        let t = w.value_target(&parent, src.as_deref(), true)?;
        Some((src, t))
    }

    /// « Lire la valeur » (`move_value_get_value`) : valeur, minimum et
    /// maximum repris de la cible.
    pub(super) fn value_get(&mut self, w: &mut dyn World, i: usize) {
        let Some((_, t)) = self.button_target(w, i) else { return };
        let Some(mv) = self.mv(i) else { return };
        let (name, mvt, ft, format) = (mv.setting_name.clone(), mv.move_value_type, mv.format_type, mv.format.clone());
        let mut s = self.list[i].settings.clone();
        let set3f = |s: &mut Data, v: f64| {
            for k in ["setting_float", "setting_float_min", "setting_float_max"] {
                s.set_double(k, v);
            }
        };
        let set3i = |s: &mut Data, keys: [&str; 3], v: i64| {
            for k in keys {
                s.set_int(k, v);
            }
        };
        let ints = ["setting_int", "setting_int_min", "setting_int_max"];
        let changed = match name.as_str() {
            VOLUME => {
                set3f(&mut s, f64::from(t.volume) * 100.0);
                true
            }
            BALANCE => {
                set3f(&mut s, f64::from(t.balance) * 100.0);
                true
            }
            _ => match t.props.as_ref().and_then(|p| p.get(&name)).map(Property::property_type) {
                None => match move_source_value(&t.settings, &name).filter(|_| t.id == SOURCE_ID) {
                    Some(Number::Double(v)) => {
                        set3f(&mut s, v);
                        true
                    }
                    Some(Number::Int(v)) => {
                        set3i(&mut s, ints, v);
                        true
                    }
                    None => false,
                },
                Some(PropertyType::Int) => {
                    set3i(&mut s, ints, t.settings.get_int(&name));
                    true
                }
                Some(PropertyType::Float) => {
                    set3f(&mut s, t.settings.get_double(&name));
                    true
                }
                Some(PropertyType::Color) => {
                    set3i(
                        &mut s,
                        ["setting_color", "setting_color_min", "setting_color_max"],
                        t.settings.get_int(&name),
                    );
                    true
                }
                Some(PropertyType::ColorAlpha) => {
                    let keys = ["setting_color_alpha", "setting_color_alpha_min", "setting_color_alpha_max"];
                    set3i(&mut s, keys, t.settings.get_int(&name));
                    true
                }
                Some(PropertyType::Text) => {
                    let text = t.settings.get_string(&name);
                    if mvt == TYPE_TYPING {
                        s.set_string("setting_text", text);
                    } else {
                        set3f(&mut s, parse_text(ft, &format, text));
                    }
                    true
                }
                Some(_) => false,
            },
        };
        if changed {
            self.list[i].settings = s.clone();
            self.update(w, i);
            let (p, u) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
            w.set_filter_settings(&p, &u, &s);
        }
    }

    /// « Lire les valeurs » (`move_value_get_values`) : chaque réglage
    /// suivi reprend la valeur de la cible.
    pub(super) fn value_get_all(&mut self, w: &mut dyn World, i: usize) {
        let Some((_, t)) = self.button_target(w, i) else { return };
        let Some(mv) = self.mv(i) else { return };
        let list = mv.settings.clone().unwrap_or_default();
        let (ft, format) = (mv.format_type, mv.format.clone());
        if list.is_empty() {
            return;
        }
        let is_move_source = t.id == SOURCE_ID;
        let mut s = self.list[i].settings.clone();
        let ss = &t.settings;
        for e in &list {
            if is_move_source && let Some(v) = move_source_value(ss, &e.name) {
                match v {
                    Number::Double(v) => s.set_double(&e.name, v),
                    Number::Int(v) => s.set_int(&e.name, v),
                }
                continue;
            }
            match e.value_type {
                VALUE_INT | VALUE_COLOR | VALUE_COLOR_ALPHA => s.set_int(&e.name, ss.get_int(&e.name)),
                VALUE_FLOAT => s.set_double(&e.name, ss.get_double(&e.name)),
                VALUE_TEXT => s.set_double(&e.name, parse_text(ft, &format, ss.get_string(&e.name))),
                _ => {}
            }
        }
        // Réglages réécrits sans `update`, le tableau suit.
        self.write_settings(w, i, &s);
        let mut eff = self.eff(i);
        let Some(mv) = self.mv(i) else { return };
        let list = mv.settings.get_or_insert_with(Vec::new);
        if is_move_source {
            load_move_source_properties(list, &eff, ss);
        }
        if let Some(p) = &t.props {
            load_properties(p, list, &mut eff, ss);
        }
    }

    /// Réglage choisi dans la liste : sa valeur actuelle est reprise
    /// (`move_value_setting_changed`, `refresh`).
    pub(super) fn value_setting_refresh(&mut self, w: &mut dyn World, i: usize) {
        let Some((_, t)) = self.button_target(w, i) else { return };
        let eff = self.eff(i);
        let (name, mvt) = (eff.get_string("setting_name").to_owned(), eff.get_int("move_value_type"));
        let mut s = self.list[i].settings.clone();
        let one = |s: &mut Data, single: &str, min: &str, max: &str, v: Number| {
            let keys: &[&str] = match mvt {
                TYPE_SINGLE => &[single],
                TYPE_RANDOM => &[min, max],
                _ => &[],
            };
            for k in keys {
                match v {
                    Number::Int(x) => s.set_int(k, x),
                    Number::Double(x) => s.set_double(k, x),
                }
            }
        };
        let fl =
            |s: &mut Data, v: f64| one(s, "setting_float", "setting_float_min", "setting_float_max", Number::Double(v));
        let it = |s: &mut Data, v: i64| one(s, "setting_int", "setting_int_min", "setting_int_max", Number::Int(v));
        match name.as_str() {
            VOLUME => fl(&mut s, f64::from(t.volume) * 100.0),
            BALANCE => fl(&mut s, f64::from(t.balance) * 100.0),
            _ => match t.props.as_ref().and_then(|p| p.get(&name)).map(Property::property_type) {
                None if t.id == SOURCE_ID => match move_source_value(&t.settings, &name) {
                    Some(Number::Double(v)) => fl(&mut s, v),
                    Some(Number::Int(v)) => it(&mut s, v),
                    None => {}
                },
                Some(PropertyType::Int) => it(&mut s, t.settings.get_int(&name)),
                Some(PropertyType::Float) => fl(&mut s, t.settings.get_double(&name)),
                Some(PropertyType::Color) => one(
                    &mut s,
                    "setting_color",
                    "setting_color_min",
                    "setting_color_max",
                    Number::Int(t.settings.get_int(&name)),
                ),
                Some(PropertyType::ColorAlpha) => one(
                    &mut s,
                    "setting_color_alpha",
                    "setting_color_alpha_min",
                    "setting_color_alpha_max",
                    Number::Int(t.settings.get_int(&name)),
                ),
                Some(PropertyType::Text) => fl(&mut s, obs_util::cfmt::strtod(t.settings.get_string(&name))),
                _ => {}
            },
        }
        if s != self.list[i].settings {
            self.list[i].settings = s.clone();
            self.update(w, i);
            let (p, u) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
            w.set_filter_settings(&p, &u, &s);
        }
    }
}

// ------------------------------------------------------- propriétés

/// Ce que les propriétés de « Move Value » lisent de la collection.
#[derive(Clone, Debug, Default)]
pub struct ValueCtx {
    /// Filtres de la source du filtre (`obs_source_enum_filters`).
    pub filters: Vec<String>,
    /// Cible d'après les réglages : le filtre nommé, sinon la source du
    /// filtre (`None` : le filtre se vise lui-même).
    pub target: Option<ValueTarget>,
}

fn set_vis(props: &mut Properties, name: &str, v: bool) {
    if let Some(p) = props.get_mut(name) {
        p.set_visible(v);
    }
}

fn float_limits(props: &mut Properties, name: &str, lim: (f64, f64, f64), suffix: Option<&str>) {
    if let Some(p) = props.get_mut(name) {
        p.float_set_limits(lim.0, lim.1, lim.2);
        p.float_set_suffix(suffix);
    }
}

fn int_limits(props: &mut Properties, name: &str, lim: (i32, i32, i32), suffix: Option<&str>) {
    if let Some(p) = props.get_mut(name) {
        p.int_set_limits(lim.0, lim.1, lim.2);
        p.int_set_suffix(suffix);
    }
}

/// `copy_properties` : les propriétés numériques et de couleur de la
/// cible, recopiées dans le groupe « Réglages » ; leurs noms vont dans la
/// liste des réglages.
fn copy_properties<C: PropertyContainer>(
    from: &Properties,
    to: &mut C,
    data_from: &Data,
    data_to: &mut Data,
    list: &mut Vec<(Option<String>, String)>,
    parent_desc: Option<&str>,
) {
    for p in from.iter() {
        let name = p.name();
        let desc = p.description();
        if !p.visible() {
            continue;
        }
        let list_desc = match desc {
            Some(d) if !d.is_empty() => Some(d),
            _ => parent_desc.filter(|d| !d.is_empty()).or(desc),
        };
        let entry = (list_desc.map(str::to_owned), name.to_owned());
        match p.kind() {
            PropertyKind::Group(g) => {
                let mut group = Properties::new();
                copy_properties(&g.content, &mut group, data_from, data_to, list, list_desc);
                if !group.is_empty() {
                    to.add_group(name, desc.unwrap_or_default(), g.group_type, group);
                }
            }
            PropertyKind::Int(d) => {
                list.push(entry);
                to.add(Property::new(name, desc, PropertyKind::Int(d.clone())));
                if data_from.has_default_value(name) {
                    data_to.set_default_int(name, data_from.get_default_int(name));
                }
            }
            PropertyKind::Float(d) => {
                list.push(entry);
                to.add(Property::new(name, desc, PropertyKind::Float(d.clone())));
                if data_from.has_default_value(name) {
                    data_to.set_default_double(name, data_from.get_default_double(name));
                }
            }
            PropertyKind::Color | PropertyKind::ColorAlpha => {
                list.push(entry);
                to.add(Property::new(name, desc, p.kind().clone()));
                if data_from.has_default_value(name) {
                    data_to.set_default_int(name, data_from.get_default_int(name));
                }
            }
            PropertyKind::Text(t) if t.text_type != TextType::Info => {
                list.push((desc.map(str::to_owned), name.to_owned()))
            }
            _ => {}
        }
    }
}

/// `move_value_filter_changed` : listes et groupe « Réglages » refaits
/// d'après la cible.
fn filter_changed(props: &mut Properties, s: &mut Data, ctx: &ValueCtx) -> bool {
    let mut entries: Vec<(Option<String>, String)> = vec![(Some("Aucun".to_owned()), String::new())];
    if let Some(mut g) = props.group_mut("settings") {
        let names: Vec<String> =
            g.content().iter().map(|p| p.name().to_owned()).filter(|n| n != "values_get").collect();
        for n in names {
            g.content().remove(&n);
        }
    }
    if let Some(t) = &ctx.target {
        if t.audio_input {
            entries.push((Some("Volume de la source".to_owned()), VOLUME.to_owned()));
            entries.push((Some("Balance de la source".to_owned()), BALANCE.to_owned()));
        }
        if let Some(mut g) = props.group_mut("settings") {
            if t.id == SOURCE_ID {
                for (name, obj, _, float, label) in MOVE_SOURCE_VALUES {
                    entries.push((Some(label.to_owned()), name.to_owned()));
                    match (obj, float) {
                        (None, _) => g.add_float_slider(name, label, -360.0, 360.0, 0.1),
                        (Some("scale"), _) => g.add_float(name, label, -10_000.0, 10_000.0, 0.001),
                        (_, true) => g.add_float(name, label, -10_000.0, 10_000.0, 0.1),
                        (_, false) => g.add_int(name, label, 0, 10_000, 1),
                    };
                }
            }
            if let Some(sp) = &t.props {
                copy_properties(sp, &mut g, &t.settings, s, &mut entries, None);
            }
        }
    }
    if let Some(p) = props.get_mut("setting_name") {
        p.list_clear();
        for (n, v) in &entries {
            p.list_add(n.as_deref(), obs_properties::ListValue::String(Some(v.as_str().into())));
        }
    }
    true
}

/// `move_value_format_type_changed`
fn format_type_changed(props: &mut Properties, s: &Data) -> bool {
    set_vis(props, "setting_format", false);
    set_vis(props, "setting_decimals", false);
    if s.get_int("value_type") == VALUE_TEXT && s.get_int("move_value_type") != TYPE_TYPING {
        let k = if s.get_int("setting_format_type") == FORMAT_DECIMALS { "setting_decimals" } else { "setting_format" };
        set_vis(props, k, true);
    }
    true
}

/// `move_value_setting_changed` (sans la reprise de la valeur, faite par
/// le filtre quand le réglage choisi change).
fn setting_changed(props: &mut Properties, s: &mut Data, ctx: &ValueCtx) -> bool {
    let Some(t) = &ctx.target else { return false };
    const ALL: [&str; 14] = [
        "setting_int",
        "setting_int_min",
        "setting_int_max",
        "setting_float",
        "setting_float_min",
        "setting_float_max",
        "setting_format_type",
        "setting_color",
        "setting_color_min",
        "setting_color_max",
        "setting_color_alpha",
        "setting_color_alpha_min",
        "setting_color_alpha_max",
        "setting_text",
    ];
    for k in ALL {
        set_vis(props, k, false);
    }
    let mvt = s.get_int("move_value_type");
    let name = s.get_string("setting_name").to_owned();
    // Nombre réel ou entier, selon le type de mouvement : (unique,
    // ajout, aléatoire) avec leurs suffixes.
    type F = (f64, f64, f64);
    let floats = |props: &mut Properties,
                  single: (F, Option<&str>),
                  add: (F, Option<&str>),
                  random: (F, Option<&str>)| {
        match mvt {
            TYPE_SINGLE => {
                set_vis(props, "setting_float", true);
                float_limits(props, "setting_float", single.0, single.1);
            }
            TYPE_ADD => {
                set_vis(props, "setting_float", true);
                float_limits(props, "setting_float", add.0, add.1);
            }
            TYPE_RANDOM => {
                for k in ["setting_float_min", "setting_float_max"] {
                    set_vis(props, k, true);
                    float_limits(props, k, random.0, random.1);
                }
            }
            _ => {}
        }
    };
    type I = (i32, i32, i32);
    let ints = |props: &mut Properties,
                single: (I, Option<&str>),
                add: (I, Option<&str>),
                random: (I, Option<&str>)| {
        match mvt {
            TYPE_SINGLE => {
                set_vis(props, "setting_int", true);
                int_limits(props, "setting_int", single.0, single.1);
            }
            TYPE_ADD => {
                set_vis(props, "setting_int", true);
                int_limits(props, "setting_int", add.0, add.1);
            }
            TYPE_RANDOM => {
                for k in ["setting_int_min", "setting_int_max"] {
                    set_vis(props, k, true);
                    int_limits(props, k, random.0, random.1);
                }
            }
            _ => {}
        }
    };
    if name == VOLUME || name == BALANCE {
        let pc = Some("%");
        floats(props, ((0.0, 100.0, 1.0), pc), ((-100.0, 100.0, 1.0), pc), ((0.0, 100.0, 1.0), pc));
        s.set_int("value_type", VALUE_FLOAT);
        return true;
    }
    let sp = t.props.as_ref().and_then(|p| p.get(&name)).cloned();
    match sp.as_ref().map(|p| p.kind()) {
        None => {
            if t.id == SOURCE_ID
                && let Some((_, obj, _, float, _)) = MOVE_SOURCE_VALUES.iter().find(|v| v.0 == name)
            {
                let px = Some(" px");
                let none = Some("");
                if !*float {
                    ints(props, ((0, 100_000, 1), px), ((-1000, 1000, 1), px), ((0, 100_000, 1), px));
                    s.set_int("value_type", VALUE_INT);
                } else {
                    let big = |step: f64| (-100_000.0, 100_000.0, step);
                    let add = ((-1000.0, 1000.0, 0.1), none);
                    match obj {
                        Some("pos" | "bounds") => floats(props, (big(0.1), px), add, (big(0.1), px)),
                        Some(_) => floats(props, (big(0.001), none), add, (big(0.001), none)),
                        None => floats(props, ((-360.0, 360.0, 0.1), none), add, ((-360.0, 360.0, 0.1), none)),
                    }
                    s.set_int("value_type", VALUE_FLOAT);
                }
            }
        }
        Some(PropertyKind::Int(d)) => {
            let suffix = d.suffix.as_deref();
            let own = ((d.min, d.max, d.step), suffix);
            ints(props, own, ((-1000, 1000, d.step), suffix), own);
            s.set_int("value_type", VALUE_INT);
        }
        Some(PropertyKind::Float(d)) => {
            let suffix = d.suffix.as_deref();
            let own = ((d.min, d.max, d.step), suffix);
            floats(props, own, ((-1000.0, 1000.0, d.step), suffix), own);
            s.set_int("value_type", VALUE_FLOAT);
        }
        Some(k @ (PropertyKind::Color | PropertyKind::ColorAlpha)) => {
            let alpha = matches!(k, PropertyKind::ColorAlpha);
            let base = if alpha { "setting_color_alpha" } else { "setting_color" };
            match mvt {
                TYPE_SINGLE | TYPE_ADD => set_vis(props, base, true),
                TYPE_RANDOM => {
                    set_vis(props, &format!("{base}_min"), true);
                    set_vis(props, &format!("{base}_max"), true);
                }
                _ => {}
            }
            s.set_int("value_type", if alpha { VALUE_COLOR_ALPHA } else { VALUE_COLOR });
        }
        Some(PropertyKind::Text(_)) => {
            let any = (-f64::MAX, f64::MAX, 1.0);
            match mvt {
                TYPE_SINGLE | TYPE_ADD | TYPE_RANDOM => {
                    set_vis(props, "setting_format_type", true);
                    floats(props, (any, None), (any, None), (any, None));
                }
                TYPE_TYPING => set_vis(props, "setting_text", true),
                _ => {}
            }
            s.set_int("value_type", VALUE_TEXT);
        }
        Some(_) => s.set_int("value_type", VALUE_UNKNOWN),
    }
    format_type_changed(props, s);
    true
}

/// `move_value_type_changed`
fn type_changed(props: &mut Properties, s: &mut Data, ctx: &ValueCtx) -> bool {
    let mvt = s.get_int("move_value_type");
    let mut refresh = false;
    for (k, v) in [("setting_value", mvt != TYPE_SETTINGS), ("settings", mvt == TYPE_SETTINGS)] {
        if let Some(p) = props.get_mut(k)
            && p.visible() != v
        {
            p.set_visible(v);
            refresh = true;
        }
    }
    setting_changed(props, s, ctx) || refresh
}

/// `move_value_decimals_changed`
fn decimals_changed(props: &mut Properties, s: &Data) -> bool {
    let step = 10f64.powf(-(s.get_int("setting_decimals") as i32 as f64));
    for k in ["setting_float", "setting_float_min", "setting_float_max"] {
        if let Some(p) = props.get_mut(k) {
            p.float_set_limits(-f64::MAX, f64::MAX, step);
        }
    }
    true
}

/// `move_value_properties`. `moves` : filtres de Move de la source.
pub fn value_properties(moves: &[String], ctx: Option<Arc<ValueCtx>>) -> Properties {
    let ctx = ctx.unwrap_or_default();
    let mut ppts = Properties::new();
    if let Some(p) = ppts.add_list("filter", "Filtre", ComboType::List, ComboFormat::String) {
        p.list_add_string("Aucun", "");
        for n in &ctx.filters {
            p.list_add_string(n, n);
        }
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| filter_changed(props, s, &c));
    }
    if let Some(p) = ppts.add_list("move_value_type", "Type de mouvement", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Un réglage", TYPE_SINGLE),
            ("Plusieurs réglages", TYPE_SETTINGS),
            ("Aléatoire", TYPE_RANDOM),
            ("Ajouter", TYPE_ADD),
            ("Saisie", TYPE_TYPING),
        ] {
            p.list_add_int(n, v);
        }
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| type_changed(props, s, &c));
    }
    let mut g = Properties::new();
    if let Some(p) = g.add_list("setting_name", "Réglage", ComboType::List, ComboFormat::String) {
        p.list_add_string("Aucun", "");
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| setting_changed(props, s, &c));
    }
    if let Some(p) = g.add_list("setting_format_type", "Type de format", ComboType::List, ComboFormat::Int) {
        p.list_add_int("Nombre de décimales", FORMAT_DECIMALS);
        p.list_add_int("Format de nombre (printf)", FORMAT_FLOAT);
        p.list_add_int("Format d'heure (strftime)", FORMAT_TIME);
        p.set_visible(false);
        p.set_modified_callback(|props, _, s| format_type_changed(props, s));
    }
    if let Some(p) = g.add_text("setting_format", "Format", TextType::Default) {
        p.set_visible(false);
    }
    if let Some(p) = g.add_int("setting_decimals", "Décimales", -10, 10, 1) {
        p.set_visible(false);
        p.set_modified_callback(|props, _, s| decimals_changed(props, s));
    }
    for (k, label) in
        [("setting_int", "Valeur"), ("setting_int_min", "Valeur minimale"), ("setting_int_max", "Valeur maximale")]
    {
        if let Some(p) = g.add_int(k, label, 0, 0, 0) {
            p.set_visible(false);
        }
    }
    for (k, label) in [
        ("setting_float", "Valeur"),
        ("setting_float_min", "Valeur minimale"),
        ("setting_float_max", "Valeur maximale"),
    ] {
        if let Some(p) = g.add_float(k, label, 0.0, 0.0, 0.0) {
            p.set_visible(false);
        }
    }
    for (k, label) in [
        ("setting_color", "Valeur"),
        ("setting_color_min", "Valeur minimale"),
        ("setting_color_max", "Valeur maximale"),
    ] {
        if let Some(p) = g.add_color(k, label) {
            p.set_visible(false);
        }
    }
    for (k, label) in [
        ("setting_color_alpha", "Valeur"),
        ("setting_color_alpha_min", "Valeur minimale"),
        ("setting_color_alpha_max", "Valeur maximale"),
    ] {
        if let Some(p) = g.add_color_alpha(k, label) {
            p.set_visible(false);
        }
    }
    if let Some(p) = g.add_text("setting_text", "Texte", TextType::Multiline) {
        p.set_visible(false);
    }
    g.add_button("value_get", "Lire la valeur", |_, _| true);
    ppts.add_group("setting_value", "Réglage", GroupType::Normal, g);
    let mut g = Properties::new();
    g.add_button("values_get", "Lire les valeurs", |_, _| true);
    ppts.add_group("settings", "Réglages", GroupType::Normal, g);
    filter_properties(&mut ppts, moves);
    ppts
}

#[cfg(test)]
mod tests;
