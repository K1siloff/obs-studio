//! Port de `libobs/obs-data.c`.
//!
//! Un [`Data`] associe des noms à des [`Item`]. Chaque item a un type et
//! jusqu'à trois valeurs : utilisateur, par défaut et autoselect. La lecture
//! (`get_*`) renvoie la première présente dans cet ordre ; la sauvegarde JSON
//! n'écrit que les valeurs utilisateur (sauf `*_with_defaults`).
//!
//! Différences voulues avec le C :
//! - pas de compteur de références partagé : un `Data` est une valeur
//!   (copie profonde avec `clone`) et on modifie un objet imbriqué avec
//!   [`Data::get_obj_mut`] ;
//! - l'ordre des clés est l'ordre d'insertion (le C déplace parfois une clé en
//!   fin de liste quand son bloc mémoire est réalloué ; l'ordre JSON n'a pas
//!   de sens, mais une relecture puis une écriture donnent le même fichier).

mod json;

pub use json::JsonError;
pub use obs_util::math::{FramesPerSecond, Quat, Vec2, Vec3, Vec4};

use indexmap::IndexMap;
use std::path::Path;

/// `enum obs_data_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataType {
    Null,
    String,
    Number,
    Boolean,
    Object,
    Array,
}

/// `enum obs_data_number_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NumberType {
    Invalid,
    Int,
    Double,
}

/// Nombre entier ou réel (`struct obs_data_number`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    Int(i64),
    Double(f64),
}

impl Number {
    pub fn as_int(self) -> i64 {
        match self {
            Number::Int(i) => i,
            Number::Double(d) => d as i64,
        }
    }

    pub fn as_double(self) -> f64 {
        match self {
            Number::Int(i) => i as f64,
            Number::Double(d) => d,
        }
    }

    pub fn number_type(self) -> NumberType {
        match self {
            Number::Int(_) => NumberType::Int,
            Number::Double(_) => NumberType::Double,
        }
    }
}

/// Une valeur stockée dans un emplacement d'item. `Object(None)` est le
/// `null` du JSON. Les objets sont boxés pour garder `Value` petit (32 octets).
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    String(String),
    Number(Number),
    Bool(bool),
    Object(Option<Box<Data>>),
    Array(Option<DataArray>),
}

impl Value {
    pub fn data_type(&self) -> DataType {
        match self {
            Value::String(_) => DataType::String,
            Value::Number(_) => DataType::Number,
            Value::Bool(_) => DataType::Boolean,
            Value::Object(_) => DataType::Object,
            Value::Array(_) => DataType::Array,
        }
    }
}

/// Emplacement d'une valeur dans un item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    User,
    Default,
    Autoselect,
}

/// Emplacement lu par un getter : `Effective` est la première valeur présente
/// parmi utilisateur, défaut, autoselect (`get_item_data` en C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Effective,
    Default,
    Autoselect,
}

/// Valeurs par défaut et autoselect, rangées à part : la plupart des items
/// n'ont qu'une valeur utilisateur.
#[derive(Clone, Debug, Default, PartialEq)]
struct Fallback {
    default: Option<Value>,
    autoselect: Option<Value>,
}

/// `struct obs_data_item`
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    ty: DataType,
    user: Option<Value>,
    fallback: Option<Box<Fallback>>,
}

impl Item {
    fn new(slot: Slot, value: Value) -> Self {
        let mut item = Item { ty: value.data_type(), user: None, fallback: None };
        *item.slot_mut(slot) = Some(value);
        item
    }

    fn slot_mut(&mut self, slot: Slot) -> &mut Option<Value> {
        match slot {
            Slot::User => &mut self.user,
            Slot::Default => &mut self.fallback.get_or_insert_with(Box::default).default,
            Slot::Autoselect => &mut self.fallback.get_or_insert_with(Box::default).autoselect,
        }
    }

    fn default_ref(&self) -> Option<&Value> {
        self.fallback.as_ref().and_then(|f| f.default.as_ref())
    }

    fn autoselect_ref(&self) -> Option<&Value> {
        self.fallback.as_ref().and_then(|f| f.autoselect.as_ref())
    }

    /// Type de l'item (celui de la dernière valeur utilisateur ou autoselect posée).
    pub fn data_type(&self) -> DataType {
        self.ty
    }

    pub fn value(&self, slot: Slot) -> Option<&Value> {
        match slot {
            Slot::User => self.user.as_ref(),
            Slot::Default => self.default_ref(),
            Slot::Autoselect => self.autoselect_ref(),
        }
    }

    /// Première valeur présente : utilisateur, puis défaut, puis autoselect.
    pub fn effective(&self) -> Option<&Value> {
        self.user.as_ref().or_else(|| self.default_ref()).or_else(|| self.autoselect_ref())
    }

    fn effective_mut(&mut self) -> Option<&mut Value> {
        if self.user.is_some() {
            return self.user.as_mut();
        }
        let f = self.fallback.as_mut()?;
        if f.default.is_some() { f.default.as_mut() } else { f.autoselect.as_mut() }
    }

    fn read(&self, read: Read) -> Option<&Value> {
        match read {
            Read::Effective => self.effective(),
            Read::Default => self.default_ref(),
            Read::Autoselect => self.autoselect_ref(),
        }
    }

    pub fn has_user_value(&self) -> bool {
        self.user.is_some()
    }

    pub fn has_default_value(&self) -> bool {
        self.default_ref().is_some()
    }

    pub fn has_autoselect_value(&self) -> bool {
        self.autoselect_ref().is_some()
    }

    /// `obs_data_item_numtype`
    pub fn number_type(&self) -> NumberType {
        match (self.ty, self.effective()) {
            (DataType::Number, Some(Value::Number(n))) => n.number_type(),
            _ => NumberType::Invalid,
        }
    }

    fn get_string(&self, read: Read) -> &str {
        match (self.ty, self.read(read)) {
            (DataType::String, Some(Value::String(s))) => s,
            _ => "",
        }
    }

    fn get_number(&self, read: Read) -> Option<Number> {
        match (self.ty, self.read(read)) {
            (DataType::Number, Some(Value::Number(n))) => Some(*n),
            _ => None,
        }
    }

    fn get_bool(&self, read: Read) -> bool {
        matches!((self.ty, self.read(read)), (DataType::Boolean, Some(Value::Bool(true))))
    }

    fn get_obj(&self, read: Read) -> Option<&Data> {
        match (self.ty, self.read(read)) {
            (DataType::Object, Some(Value::Object(Some(d)))) => Some(&**d),
            _ => None,
        }
    }

    fn get_array(&self, read: Read) -> Option<&DataArray> {
        match (self.ty, self.read(read)) {
            (DataType::Array, Some(Value::Array(Some(a)))) => Some(a),
            _ => None,
        }
    }
}

type Hasher = foldhash::fast::RandomState;

/// `obs_data_t` : réglages ordonnés par ordre d'insertion.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    items: IndexMap<String, Item, Hasher>,
}

/// `obs_data_array_t` : liste d'objets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DataArray {
    objects: Vec<Data>,
}

macro_rules! typed_access {
    ($set:ident, $set_def:ident, $set_auto:ident,
     $get:ident, $get_def:ident, $get_auto:ident,
     $ty:ty, $ret:ty, $to_value:expr, $read:expr) => {
        pub fn $set(&mut self, name: &str, value: $ty) {
            self.set_value(Slot::User, name, $to_value(value));
        }
        pub fn $set_def(&mut self, name: &str, value: $ty) {
            self.set_value(Slot::Default, name, $to_value(value));
        }
        pub fn $set_auto(&mut self, name: &str, value: $ty) {
            self.set_value(Slot::Autoselect, name, $to_value(value));
        }
        pub fn $get(&self, name: &str) -> $ret {
            $read(self.items.get(name), Read::Effective)
        }
        pub fn $get_def(&self, name: &str) -> $ret {
            $read(self.items.get(name), Read::Default)
        }
        pub fn $get_auto(&self, name: &str) -> $ret {
            $read(self.items.get(name), Read::Autoselect)
        }
    };
}

fn read_string(item: Option<&Item>, r: Read) -> &str {
    item.map_or("", |i| i.get_string(r))
}
fn read_int(item: Option<&Item>, r: Read) -> i64 {
    item.and_then(|i| i.get_number(r)).map_or(0, Number::as_int)
}
fn read_double(item: Option<&Item>, r: Read) -> f64 {
    item.and_then(|i| i.get_number(r)).map_or(0.0, Number::as_double)
}
fn read_bool(item: Option<&Item>, r: Read) -> bool {
    item.is_some_and(|i| i.get_bool(r))
}
fn read_obj(item: Option<&Item>, r: Read) -> Option<&Data> {
    item.and_then(|i| i.get_obj(r))
}
fn read_array(item: Option<&Item>, r: Read) -> Option<&DataArray> {
    item.and_then(|i| i.get_array(r))
}

/// Valeur d'un objet `frames_per_second` : une option nommée ou une fraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FpsValue {
    Option(String),
    Fps(FramesPerSecond),
}

impl Data {
    pub fn new() -> Self {
        Self::default()
    }

    /// Objet vide prévu pour `n` clés.
    pub fn with_capacity(n: usize) -> Self {
        Self { items: IndexMap::with_capacity_and_hasher(n, Hasher::default()) }
    }

    /// `obs_data_create_from_json` : refuse les clés en double, ignore les
    /// éléments de tableau qui ne sont pas des objets.
    pub fn from_json(text: &str) -> Result<Self, JsonError> {
        json::parse(text)
    }

    /// `obs_data_create_from_json_file`
    pub fn from_json_file(path: impl AsRef<Path>) -> Result<Self, JsonError> {
        let text = obs_util::fs::read_utf8(path)?;
        Self::from_json(&text)
    }

    /// `obs_data_create_from_json_file_safe` : si le fichier est illisible
    /// et qu'une sauvegarde existe, la sauvegarde remplace le fichier abîmé.
    pub fn from_json_file_safe(path: impl AsRef<Path>, backup_ext: Option<&str>) -> Result<Self, JsonError> {
        let path = path.as_ref();
        match Self::from_json_file(path) {
            Ok(data) => Ok(data),
            Err(err) => {
                let Some(ext) = backup_ext.filter(|e| !e.is_empty()) else { return Err(err) };
                let backup = obs_util::fs::with_extra_ext(path, ext);
                if !backup.exists() {
                    return Err(err);
                }
                log::warn!("obs-data : {} illisible ({err}), reprise de la sauvegarde", path.display());
                std::fs::rename(&backup, path)?;
                Self::from_json_file(path)
            }
        }
    }

    /// JSON compact des valeurs utilisateur (`obs_data_get_json`).
    pub fn to_json(&self) -> String {
        json::write(self, false, false)
    }

    /// JSON indenté de 4 espaces (`obs_data_get_json_pretty`).
    pub fn to_json_pretty(&self) -> String {
        json::write(self, true, false)
    }

    pub fn to_json_with_defaults(&self) -> String {
        json::write(self, false, true)
    }

    pub fn to_json_pretty_with_defaults(&self) -> String {
        json::write(self, true, true)
    }

    /// `obs_data_save_json`
    pub fn save_json(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        obs_util::fs::write_utf8(path, &self.to_json(), false)
    }

    /// `obs_data_save_json_safe`
    pub fn save_json_safe(
        &self,
        path: impl AsRef<Path>,
        temp_ext: &str,
        backup_ext: Option<&str>,
    ) -> std::io::Result<()> {
        obs_util::fs::write_utf8_safe(path, &self.to_json(), false, temp_ext, backup_ext)
    }

    /// `obs_data_save_json_pretty_safe` (format des collections de scènes).
    pub fn save_json_pretty_safe(
        &self,
        path: impl AsRef<Path>,
        temp_ext: &str,
        backup_ext: Option<&str>,
    ) -> std::io::Result<()> {
        obs_util::fs::write_utf8_safe(path, &self.to_json_pretty(), false, temp_ext, backup_ext)
    }

    // ----------------------------------------------------------------- items

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.items.contains_key(name)
    }

    /// `obs_data_item_byname`
    pub fn item(&self, name: &str) -> Option<&Item> {
        self.items.get(name)
    }

    /// Parcours dans l'ordre (`obs_data_first` / `obs_data_item_next`).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Item)> {
        self.items.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Pose une valeur dans un emplacement. Une valeur par défaut d'un autre
    /// type que l'item existant est ignorée, comme en C ; une valeur
    /// utilisateur ou autoselect change le type de l'item.
    pub fn set_value(&mut self, slot: Slot, name: &str, value: Value) {
        match self.items.get_mut(name) {
            None => {
                self.items.insert(name.to_owned(), Item::new(slot, value));
            }
            Some(item) => {
                if slot == Slot::Default && item.ty != value.data_type() {
                    return;
                }
                item.ty = value.data_type();
                *item.slot_mut(slot) = Some(value);
            }
        }
    }

    /// `obs_data_erase`
    pub fn erase(&mut self, name: &str) {
        self.items.shift_remove(name);
    }

    /// `obs_data_clear` : retire toutes les valeurs utilisateur.
    pub fn clear(&mut self) {
        for item in self.items.values_mut() {
            item.user = None;
        }
    }

    pub fn has_user_value(&self, name: &str) -> bool {
        self.items.get(name).is_some_and(Item::has_user_value)
    }

    pub fn has_default_value(&self, name: &str) -> bool {
        self.items.get(name).is_some_and(Item::has_default_value)
    }

    pub fn has_autoselect_value(&self, name: &str) -> bool {
        self.items.get(name).is_some_and(Item::has_autoselect_value)
    }

    pub fn unset_user_value(&mut self, name: &str) {
        if let Some(i) = self.items.get_mut(name) {
            i.user = None;
        }
    }

    pub fn unset_default_value(&mut self, name: &str) {
        if let Some(f) = self.items.get_mut(name).and_then(|i| i.fallback.as_mut()) {
            f.default = None;
        }
    }

    pub fn unset_autoselect_value(&mut self, name: &str) {
        if let Some(f) = self.items.get_mut(name).and_then(|i| i.fallback.as_mut()) {
            f.autoselect = None;
        }
    }

    // -------------------------------------------------------- valeurs typées

    typed_access!(
        set_string,
        set_default_string,
        set_autoselect_string,
        get_string,
        get_default_string,
        get_autoselect_string,
        &str,
        &str,
        |v: &str| Value::String(v.to_owned()),
        read_string
    );
    typed_access!(
        set_int,
        set_default_int,
        set_autoselect_int,
        get_int,
        get_default_int,
        get_autoselect_int,
        i64,
        i64,
        |v| Value::Number(Number::Int(v)),
        read_int
    );
    typed_access!(
        set_double,
        set_default_double,
        set_autoselect_double,
        get_double,
        get_default_double,
        get_autoselect_double,
        f64,
        f64,
        |v| Value::Number(Number::Double(v)),
        read_double
    );
    typed_access!(
        set_bool,
        set_default_bool,
        set_autoselect_bool,
        get_bool,
        get_default_bool,
        get_autoselect_bool,
        bool,
        bool,
        Value::Bool,
        read_bool
    );
    typed_access!(
        set_obj,
        set_default_obj,
        set_autoselect_obj,
        get_obj,
        get_default_obj,
        get_autoselect_obj,
        Data,
        Option<&Data>,
        |v| Value::Object(Some(Box::new(v))),
        read_obj
    );
    typed_access!(
        set_array,
        set_default_array,
        set_autoselect_array,
        get_array,
        get_default_array,
        get_autoselect_array,
        DataArray,
        Option<&DataArray>,
        |v| Value::Array(Some(v)),
        read_array
    );

    /// Pose un objet `null` (`obs_data_set_obj(data, name, NULL)`).
    pub fn set_null(&mut self, name: &str) {
        self.set_value(Slot::User, name, Value::Object(None));
    }

    /// Objet imbriqué modifiable (valeur effective). Remplace le partage par
    /// référence du C.
    pub fn get_obj_mut(&mut self, name: &str) -> Option<&mut Data> {
        let item = self.items.get_mut(name)?;
        if item.ty != DataType::Object {
            return None;
        }
        match item.effective_mut() {
            Some(Value::Object(Some(d))) => Some(&mut **d),
            _ => None,
        }
    }

    pub fn get_array_mut(&mut self, name: &str) -> Option<&mut DataArray> {
        let item = self.items.get_mut(name)?;
        if item.ty != DataType::Array {
            return None;
        }
        match item.effective_mut() {
            Some(Value::Array(Some(a))) => Some(a),
            _ => None,
        }
    }

    /// `obs_data_item_numtype` par nom.
    pub fn number_type(&self, name: &str) -> NumberType {
        self.items.get(name).map_or(NumberType::Invalid, Item::number_type)
    }

    // ------------------------------------------------- copie et défauts

    /// `obs_data_apply` : copie (en profondeur) les valeurs utilisateur de
    /// `other` dans `self`. Un objet ou un tableau copié remplace l'existant.
    pub fn apply(&mut self, other: &Data) {
        for (name, item) in &other.items {
            match &item.user {
                Some(Value::Object(Some(obj))) => {
                    let mut copy = Data::with_capacity(obj.len());
                    copy.apply(obj);
                    self.set_obj(name, copy);
                }
                Some(Value::Array(Some(array))) => {
                    let copy = array
                        .iter()
                        .map(|obj| {
                            let mut c = Data::with_capacity(obj.len());
                            c.apply(obj);
                            c
                        })
                        .collect();
                    self.set_array(name, copy);
                }
                Some(Value::Object(None) | Value::Array(None)) | None => {}
                Some(v) => self.set_value(Slot::User, name, v.clone()),
            }
        }
    }

    /// `obs_data_get_defaults` : un nouvel objet dont les valeurs utilisateur
    /// sont les valeurs par défaut de `self` (récursivement).
    pub fn get_defaults(&self) -> Data {
        let mut defaults = Data::new();
        for (name, item) in &self.items {
            match item.ty {
                DataType::Null => {}
                DataType::String => defaults.set_string(name, item.get_string(Read::Default)),
                DataType::Number => match item.number_type() {
                    NumberType::Double => defaults.set_double(name, read_double(Some(item), Read::Default)),
                    NumberType::Int => defaults.set_int(name, read_int(Some(item), Read::Default)),
                    NumberType::Invalid => {}
                },
                DataType::Boolean => defaults.set_bool(name, item.get_bool(Read::Default)),
                DataType::Object => {
                    let defs = item.get_obj(Read::Default).map(Data::get_defaults).unwrap_or_default();
                    defaults.set_obj(name, defs);
                }
                DataType::Array => {
                    let defs = item
                        .get_array(Read::Default)
                        .map(|a| a.iter().map(Data::get_defaults).collect())
                        .unwrap_or_default();
                    defaults.set_array(name, defs);
                }
            }
        }
        defaults
    }

    // --------------------------------------------------- vecteurs et fps

    fn vec_obj(fields: &[(&str, f32)]) -> Data {
        let mut obj = Data::new();
        for (k, v) in fields {
            obj.set_double(k, f64::from(*v));
        }
        obj
    }

    pub fn set_vec2(&mut self, name: &str, v: Vec2) {
        self.set_obj(name, Self::vec_obj(&[("x", v.x), ("y", v.y)]));
    }
    pub fn set_default_vec2(&mut self, name: &str, v: Vec2) {
        self.set_default_obj(name, Self::vec_obj(&[("x", v.x), ("y", v.y)]));
    }
    pub fn set_vec3(&mut self, name: &str, v: Vec3) {
        self.set_obj(name, Self::vec_obj(&[("x", v.x), ("y", v.y), ("z", v.z)]));
    }
    pub fn set_vec4(&mut self, name: &str, v: Vec4) {
        self.set_obj(name, Self::vec_obj(&[("x", v.x), ("y", v.y), ("z", v.z), ("w", v.w)]));
    }
    pub fn set_quat(&mut self, name: &str, v: Quat) {
        self.set_obj(name, Self::vec_obj(&[("x", v.x), ("y", v.y), ("z", v.z), ("w", v.w)]));
    }

    /// `obs_data_get_vec2` : `None` si l'objet est absent (le C laisse alors
    /// la variable de sortie intacte).
    pub fn get_vec2(&self, name: &str) -> Option<Vec2> {
        let o = self.get_obj(name)?;
        Some(Vec2::new(o.get_double("x") as f32, o.get_double("y") as f32))
    }
    pub fn get_vec3(&self, name: &str) -> Option<Vec3> {
        let o = self.get_obj(name)?;
        Some(Vec3::new(o.get_double("x") as f32, o.get_double("y") as f32, o.get_double("z") as f32))
    }
    pub fn get_vec4(&self, name: &str) -> Option<Vec4> {
        let o = self.get_obj(name)?;
        Some(Vec4::new(
            o.get_double("x") as f32,
            o.get_double("y") as f32,
            o.get_double("z") as f32,
            o.get_double("w") as f32,
        ))
    }
    pub fn get_quat(&self, name: &str) -> Option<Quat> {
        let o = self.get_obj(name)?;
        Some(Quat {
            x: o.get_double("x") as f32,
            y: o.get_double("y") as f32,
            z: o.get_double("z") as f32,
            w: o.get_double("w") as f32,
        })
    }

    fn fps_obj(value: &FpsValue) -> Data {
        let mut obj = Data::new();
        match value {
            FpsValue::Option(opt) => obj.set_string("option", opt),
            FpsValue::Fps(fps) => {
                obj.set_double("numerator", f64::from(fps.numerator));
                obj.set_double("denominator", f64::from(fps.denominator));
            }
        }
        obj
    }

    /// `obs_data_set_frames_per_second`
    pub fn set_frames_per_second(&mut self, name: &str, value: &FpsValue) {
        self.set_obj(name, Self::fps_obj(value));
    }
    pub fn set_default_frames_per_second(&mut self, name: &str, value: &FpsValue) {
        self.set_default_obj(name, Self::fps_obj(value));
    }

    /// `obs_data_get_frames_per_second` : l'option a priorité ; sinon la
    /// fraction doit être complète et non nulle.
    pub fn get_frames_per_second(&self, name: &str) -> Option<FpsValue> {
        let obj = self.get_obj(name)?;
        if let Some(opt) = obj.item("option") {
            return Some(FpsValue::Option(opt.get_string(Read::Effective).to_owned()));
        }
        let num = obj.item("numerator")?;
        let den = obj.item("denominator")?;
        let clamp = |i: &Item| read_int(Some(i), Read::Effective).clamp(0, i64::from(u32::MAX)) as u32;
        let fps = FramesPerSecond::new(clamp(num), clamp(den));
        fps.is_valid().then_some(FpsValue::Fps(fps))
    }
}

impl DataArray {
    pub fn new() -> Self {
        Self::default()
    }

    /// `obs_data_array_count`
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// `obs_data_array_item`
    pub fn get(&self, idx: usize) -> Option<&Data> {
        self.objects.get(idx)
    }

    pub fn get_mut(&mut self, idx: usize) -> Option<&mut Data> {
        self.objects.get_mut(idx)
    }

    /// `obs_data_array_push_back` : renvoie l'index de l'objet ajouté.
    pub fn push(&mut self, obj: Data) -> usize {
        self.objects.push(obj);
        self.objects.len() - 1
    }

    /// `obs_data_array_insert`
    pub fn insert(&mut self, idx: usize, obj: Data) {
        self.objects.insert(idx, obj);
    }

    /// `obs_data_array_erase`
    /// Garde les objets pour lesquels `keep` est vrai, dans l'ordre.
    pub fn retain(&mut self, keep: impl FnMut(&Data) -> bool) {
        self.objects.retain(keep);
    }

    pub fn remove(&mut self, idx: usize) -> Data {
        self.objects.remove(idx)
    }

    /// `obs_data_array_push_back_array`
    pub fn extend_from(&mut self, other: &DataArray) {
        self.objects.extend(other.objects.iter().cloned());
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Data> {
        self.objects.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Data> {
        self.objects.iter_mut()
    }
}

impl FromIterator<Data> for DataArray {
    fn from_iter<T: IntoIterator<Item = Data>>(iter: T) -> Self {
        Self { objects: iter.into_iter().collect() }
    }
}

impl<'a> IntoIterator for &'a DataArray {
    type Item = &'a Data;
    type IntoIter = std::slice::Iter<'a, Data>;
    fn into_iter(self) -> Self::IntoIter {
        self.objects.iter()
    }
}

impl IntoIterator for DataArray {
    type Item = Data;
    type IntoIter = std::vec::IntoIter<Data>;
    fn into_iter(self) -> Self::IntoIter {
        self.objects.into_iter()
    }
}

#[cfg(test)]
mod tests;
