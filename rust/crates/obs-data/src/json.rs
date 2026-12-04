//! Lecture et écriture JSON de [`Data`], avec le comportement de jansson tel
//! qu'OBS l'utilise (`JSON_REJECT_DUPLICATES` à la lecture ;
//! `JSON_PRESERVE_ORDER` et `JSON_COMPACT` ou `JSON_INDENT(4)` à l'écriture).

use crate::{Data, DataArray, DataType, Item, Number, NumberType, Read, Slot, Value};
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use std::fmt;

/// Erreur de lecture d'un document JSON.
#[derive(Debug)]
pub enum JsonError {
    Io(std::io::Error),
    Parse(String),
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JsonError::Io(e) => write!(f, "lecture impossible : {e}"),
            JsonError::Parse(e) => write!(f, "JSON invalide : {e}"),
        }
    }
}

impl std::error::Error for JsonError {}

impl From<std::io::Error> for JsonError {
    fn from(e: std::io::Error) -> Self {
        JsonError::Io(e)
    }
}

// ---------------------------------------------------------------- lecture

pub(crate) fn parse(text: &str) -> Result<Data, JsonError> {
    let mut de = serde_json::Deserializer::from_str(text);
    let data = de.deserialize_any(RootVisitor).map_err(|e| JsonError::Parse(e.to_string()))?;
    de.end().map_err(|e| JsonError::Parse(e.to_string()))?;
    Ok(data)
}

enum JsonVal {
    Obj(Data),
    Arr(DataArray),
    Str(String),
    Int(i64),
    Real(f64),
    Bool(bool),
    Null,
}

struct ValSeed;

impl<'de> DeserializeSeed<'de> for ValSeed {
    type Value = JsonVal;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<JsonVal, D::Error> {
        d.deserialize_any(ValVisitor)
    }
}

struct ValVisitor;

impl<'de> Visitor<'de> for ValVisitor {
    type Value = JsonVal;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("une valeur JSON")
    }
    fn visit_bool<E>(self, v: bool) -> Result<JsonVal, E> {
        Ok(JsonVal::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<JsonVal, E> {
        Ok(JsonVal::Int(v))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<JsonVal, E> {
        // jansson refuse les entiers qui ne tiennent pas dans un long long.
        i64::try_from(v).map(JsonVal::Int).map_err(|_| E::custom(format!("entier trop grand : {v}")))
    }
    fn visit_f64<E>(self, v: f64) -> Result<JsonVal, E> {
        Ok(JsonVal::Real(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<JsonVal, E> {
        Ok(JsonVal::Str(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<JsonVal, E> {
        Ok(JsonVal::Str(v))
    }
    fn visit_unit<E>(self) -> Result<JsonVal, E> {
        Ok(JsonVal::Null)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<JsonVal, A::Error> {
        read_object(map).map(JsonVal::Obj)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsonVal, A::Error> {
        let mut array = DataArray::new();
        while let Some(v) = seq.next_element_seed(ValSeed)? {
            // Seuls les objets sont gardés dans un tableau obs_data.
            if let JsonVal::Obj(obj) = v {
                array.push(obj);
            }
        }
        Ok(JsonVal::Arr(array))
    }
}

fn read_object<'de, A: MapAccess<'de>>(mut map: A) -> Result<Data, A::Error> {
    let mut data = Data::new();
    while let Some(key) = map.next_key::<String>()? {
        if data.contains(&key) {
            return Err(de::Error::custom(format!("clé en double : {key}")));
        }
        let value = match map.next_value_seed(ValSeed)? {
            JsonVal::Obj(o) => Value::Object(Some(Box::new(o))),
            JsonVal::Arr(a) => Value::Array(Some(a)),
            JsonVal::Str(s) => Value::String(s),
            JsonVal::Int(i) => Value::Number(Number::Int(i)),
            JsonVal::Real(r) => Value::Number(Number::Double(r)),
            JsonVal::Bool(b) => Value::Bool(b),
            JsonVal::Null => Value::Object(None),
        };
        data.items.insert(key, Item::new(Slot::User, value));
    }
    Ok(data)
}

struct RootVisitor;

impl<'de> Visitor<'de> for RootVisitor {
    type Value = Data;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("un objet JSON")
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Data, A::Error> {
        read_object(map)
    }
    /// jansson accepte un tableau à la racine ; OBS n'en tire alors aucune clé.
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Data, A::Error> {
        while seq.next_element::<de::IgnoredAny>()?.is_some() {}
        Ok(Data::new())
    }
}

// --------------------------------------------------------------- écriture

pub(crate) fn write(data: &Data, pretty: bool, with_defaults: bool) -> String {
    let mut w = Writer { out: String::with_capacity(1024), pretty, with_defaults };
    w.object(Some(data), 0);
    w.out
}

struct Writer {
    out: String,
    pretty: bool,
    with_defaults: bool,
}

impl Writer {
    fn indent(&mut self, depth: usize) {
        if self.pretty {
            self.out.push('\n');
            for _ in 0..depth * 4 {
                self.out.push(' ');
            }
        }
    }

    fn object(&mut self, data: Option<&Data>, depth: usize) {
        let Some(data) = data else {
            self.out.push_str("null");
            return;
        };

        self.out.push('{');
        let mut first = true;
        for (name, item) in &data.items {
            if !self.with_defaults && !item.has_user_value() {
                continue;
            }
            // jansson n'encode ni NaN ni l'infini : la clé disparaît.
            let real = if item.ty == DataType::Number && item.number_type() != NumberType::Int {
                match obs_util::cfmt::json_real(crate::read_double(Some(item), Read::Effective)) {
                    Some(s) => Some(s),
                    None => continue,
                }
            } else {
                None
            };

            if !first {
                self.out.push(',');
            }
            first = false;
            self.indent(depth + 1);
            self.string(name);
            self.out.push_str(if self.pretty { ": " } else { ":" });

            match item.ty {
                DataType::Null => self.out.push_str("null"),
                DataType::String => self.string(item.get_string(Read::Effective)),
                DataType::Number => match real {
                    Some(s) => self.out.push_str(&s),
                    None => self.out.push_str(&crate::read_int(Some(item), Read::Effective).to_string()),
                },
                DataType::Boolean => self.out.push_str(if item.get_bool(Read::Effective) { "true" } else { "false" }),
                DataType::Object => self.object(item.get_obj(Read::Effective), depth + 1),
                DataType::Array => self.array(item.get_array(Read::Effective), depth + 1),
            }
        }
        if !first {
            self.indent(depth);
        }
        self.out.push('}');
    }

    fn array(&mut self, array: Option<&DataArray>, depth: usize) {
        self.out.push('[');
        let objects = array.map_or(&[][..], |a| &a.objects[..]);
        for (i, obj) in objects.iter().enumerate() {
            if i > 0 {
                self.out.push(',');
            }
            self.indent(depth + 1);
            self.object(Some(obj), depth + 1);
        }
        if !objects.is_empty() {
            self.indent(depth);
        }
        self.out.push(']');
    }

    /// Échappement de jansson : `"` `\` et les caractères de contrôle ;
    /// l'UTF-8 reste tel quel.
    fn string(&mut self, s: &str) {
        self.out.push('"');
        let mut start = 0;
        for (i, b) in s.bytes().enumerate() {
            let esc: &str = match b {
                b'"' => "\\\"",
                b'\\' => "\\\\",
                b'\x08' => "\\b",
                b'\x0c' => "\\f",
                b'\n' => "\\n",
                b'\r' => "\\r",
                b'\t' => "\\t",
                0..=0x1f => "",
                _ => continue,
            };
            self.out.push_str(&s[start..i]);
            if esc.is_empty() {
                self.out.push_str(&format!("\\u{b:04X}"));
            } else {
                self.out.push_str(esc);
            }
            start = i + 1;
        }
        self.out.push_str(&s[start..]);
        self.out.push('"');
    }
}
