//! Paramètres passés aux signaux et aux procédures (`callback/calldata.c`).
//!
//! En C, `calldata_t` est une pile d'octets sans type : un paramètre est un
//! nom et un bloc d'octets, et `calldata_get_int` réussit dès que la taille
//! vaut 8 octets — y compris sur un `float` ou un pointeur, dont il renvoie
//! les bits bruts. Ici chaque valeur garde son type : lire un entier là où
//! un flottant a été écrit donne `None`. Pour des écritures et lectures du
//! même type, le comportement est celui du C (vérifié par les tests de
//! parité de `obs-bench`) : un nom vide est ignoré, réécrire un paramètre
//! le remplace à sa place, l'ordre d'insertion est conservé.

use compact_str::CompactString;
use smallvec::SmallVec;
use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// Objet partagé passé par un paramètre `ptr` (une source, une sortie…).
pub type Object = Arc<dyn Any + Send + Sync>;

#[derive(Clone)]
pub enum CallValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    /// `calldata_set_ptr` ; `None` pour un pointeur nul.
    Ptr(Option<Object>),
    /// `calldata_set_string` ; `None` pour une chaîne nulle.
    String(Option<CompactString>),
}

impl fmt::Debug for CallValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallValue::Int(v) => write!(f, "Int({v})"),
            CallValue::Float(v) => write!(f, "Float({v})"),
            CallValue::Bool(v) => write!(f, "Bool({v})"),
            CallValue::Ptr(None) => f.write_str("Ptr(null)"),
            CallValue::Ptr(Some(p)) => write!(f, "Ptr({:p})", Arc::as_ptr(p)),
            CallValue::String(s) => write!(f, "String({s:?})"),
        }
    }
}

impl PartialEq for CallValue {
    /// Les pointeurs sont comparés par adresse, comme en C.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (CallValue::Int(a), CallValue::Int(b)) => a == b,
            (CallValue::Float(a), CallValue::Float(b)) => a.to_bits() == b.to_bits(),
            (CallValue::Bool(a), CallValue::Bool(b)) => a == b,
            (CallValue::Ptr(a), CallValue::Ptr(b)) => match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            },
            (CallValue::String(a), CallValue::String(b)) => a == b,
            _ => false,
        }
    }
}

/// Nombre de paramètres gardés en ligne, sans allocation : les signaux de
/// libobs en ont rarement plus (le C utilise une pile fixe de 128 octets).
const INLINE: usize = 4;

/// Liste ordonnée de paramètres nommés.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calldata {
    params: SmallVec<[(CompactString, CallValue); INLINE]>,
}

impl Calldata {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(n: usize) -> Self {
        Self { params: SmallVec::with_capacity(n) }
    }

    /// `calldata_clear` : vide la liste en gardant la mémoire.
    pub fn clear(&mut self) {
        self.params.clear();
    }

    pub fn len(&self) -> usize {
        self.params.len()
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &CallValue)> {
        self.params.iter().map(|(n, v)| (n.as_str(), v))
    }

    pub fn get(&self, name: &str) -> Option<&CallValue> {
        self.params.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// `calldata_set_data` : remplace la valeur existante à sa place ou
    /// ajoute le paramètre à la fin. Un nom vide est ignoré.
    pub fn set(&mut self, name: &str, value: CallValue) {
        if name.is_empty() {
            return;
        }
        match self.params.iter_mut().find(|(n, _)| n == name) {
            Some((_, v)) => *v = value,
            None => self.params.push((CompactString::from(name), value)),
        }
    }

    pub fn set_int(&mut self, name: &str, v: i64) {
        self.set(name, CallValue::Int(v));
    }

    pub fn set_float(&mut self, name: &str, v: f64) {
        self.set(name, CallValue::Float(v));
    }

    pub fn set_bool(&mut self, name: &str, v: bool) {
        self.set(name, CallValue::Bool(v));
    }

    pub fn set_ptr(&mut self, name: &str, v: Option<Object>) {
        self.set(name, CallValue::Ptr(v));
    }

    pub fn set_string(&mut self, name: &str, v: Option<&str>) {
        self.set(name, CallValue::String(v.map(CompactString::from)));
    }

    /// `calldata_get_int` : `None` si absent ou d'un autre type.
    pub fn get_int(&self, name: &str) -> Option<i64> {
        match self.get(name) {
            Some(CallValue::Int(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn get_float(&self, name: &str) -> Option<f64> {
        match self.get(name) {
            Some(CallValue::Float(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        match self.get(name) {
            Some(CallValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    /// `calldata_get_ptr` : `Some(None)` pour un pointeur nul écrit.
    pub fn get_ptr(&self, name: &str) -> Option<Option<&Object>> {
        match self.get(name) {
            Some(CallValue::Ptr(v)) => Some(v.as_ref()),
            _ => None,
        }
    }

    /// Pointeur converti vers son type réel.
    pub fn get_object<T: Any + Send + Sync>(&self, name: &str) -> Option<Arc<T>> {
        self.get_ptr(name).flatten().and_then(|p| p.clone().downcast::<T>().ok())
    }

    /// `calldata_get_string` : `Some(None)` pour une chaîne nulle écrite.
    pub fn get_string(&self, name: &str) -> Option<Option<&str>> {
        match self.get(name) {
            Some(CallValue::String(v)) => Some(v.as_deref()),
            _ => None,
        }
    }

    /// `calldata_int` : 0 si absent.
    pub fn int(&self, name: &str) -> i64 {
        self.get_int(name).unwrap_or(0)
    }

    pub fn float(&self, name: &str) -> f64 {
        self.get_float(name).unwrap_or(0.0)
    }

    pub fn bool(&self, name: &str) -> bool {
        self.get_bool(name).unwrap_or(false)
    }

    /// `calldata_string` : `None` si absent ou nul.
    pub fn string(&self, name: &str) -> Option<&str> {
        self.get_string(name).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecriture_lecture() {
        let mut cd = Calldata::new();
        cd.set_int("a", 5);
        cd.set_float("b", 1.5);
        cd.set_string("c", Some("texte"));
        cd.set_string("d", None);
        cd.set_bool("e", true);
        cd.set_int("", 9);
        assert_eq!(cd.len(), 5);
        assert_eq!(cd.get_int("a"), Some(5));
        assert_eq!(cd.get_int("b"), None);
        assert_eq!(cd.float("b"), 1.5);
        assert_eq!(cd.string("c"), Some("texte"));
        assert_eq!(cd.get_string("d"), Some(None));
        assert_eq!(cd.get_string("x"), None);
        assert!(cd.bool("e"));

        cd.set_string("c", Some("une chaîne bien plus longue que vingt-quatre octets"));
        cd.set_int("a", -1);
        let names: Vec<&str> = cd.iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["a", "b", "c", "d", "e"]);
        assert_eq!(cd.int("a"), -1);

        let obj: Object = Arc::new(42u32);
        cd.set_ptr("src", Some(obj.clone()));
        assert_eq!(cd.get_object::<u32>("src").as_deref(), Some(&42));
        assert!(cd.get_object::<i32>("src").is_none());
        cd.clear();
        assert!(cd.is_empty());
    }
}
