//! Port de `libobs/util/config-file.c` : les fichiers `.ini` d'OBS
//! (`global.ini`, `user.ini`, `basic.ini` des profils…).
//!
//! Le format reprend exactement celui d'OBS :
//! - `[section]`, puis des lignes `nom=valeur` ; rien n'est retiré autour du
//!   `=` (`a = b` donne le nom `"a "` et la valeur `" b"`) ;
//! - `#` en début de ligne est un commentaire ; une section vide arrête la lecture ;
//! - dans les valeurs, `\\`, `\n` et `\r` sont échappés ;
//! - poser une valeur par défaut la recopie aussi comme valeur utilisateur si
//!   aucune n'existe, donc elle est écrite dans le fichier ;
//! - sous Windows, le fichier est enregistré avec un BOM UTF-8.
//!
//! Différence voulue : une section ou une clé en double est fusionnée (la
//! dernière valeur gagne) au lieu d'être gardée en double à l'enregistrement.

use indexmap::IndexMap;
use obs_util::cfmt;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

type Hasher = foldhash::fast::RandomState;
type Section = IndexMap<String, String, Hasher>;
type Sections = IndexMap<String, Section, Hasher>;

/// `enum config_open_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenType {
    /// Échoue si le fichier n'existe pas.
    Existing,
    /// Crée un fichier vide s'il n'existe pas.
    Always,
}

#[derive(Debug)]
pub enum ConfigError {
    FileNotFound(PathBuf),
    NoFile,
    Io(io::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::FileNotFound(p) => write!(f, "fichier introuvable : {}", p.display()),
            ConfigError::NoFile => f.write_str("configuration sans fichier associé"),
            ConfigError::Io(e) => write!(f, "erreur d'entrée-sortie : {e}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<io::Error> for ConfigError {
    fn from(e: io::Error) -> Self {
        ConfigError::Io(e)
    }
}

/// `config_t`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    file: Option<PathBuf>,
    sections: Sections,
    defaults: Sections,
}

impl Config {
    /// `config_create` : crée (ou vide) le fichier et renvoie une configuration vide.
    pub fn create(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        std::fs::File::create(path)?;
        Ok(Self { file: Some(path.to_owned()), ..Self::default() })
    }

    /// `config_open`
    pub fn open(path: impl AsRef<Path>, open_type: OpenType) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let mut config = Self { file: Some(path.to_owned()), ..Self::default() };
        parse_file(&mut config.sections, path, open_type == OpenType::Always)?;
        Ok(config)
    }

    /// `config_open_string` : configuration en mémoire, sans fichier.
    pub fn parse(text: &str) -> Self {
        let mut config = Self::default();
        parse_text(&mut config.sections, text);
        config
    }

    /// `config_open_defaults` : charge les valeurs par défaut depuis un fichier.
    pub fn open_defaults(&mut self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        parse_file(&mut self.defaults, path.as_ref(), false)
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Texte du fichier tel que `config_save` l'écrit (sans le BOM).
    pub fn to_ini_string(&self) -> String {
        let mut out = String::new();
        for (idx, (name, items)) in self.sections.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            out.push('[');
            out.push_str(name);
            out.push_str("]\n");
            for (key, value) in items {
                out.push_str(key);
                out.push('=');
                escape_into(&mut out, value);
                out.push('\n');
            }
        }
        out
    }

    /// `config_save`
    pub fn save(&self) -> Result<(), ConfigError> {
        let file = self.file.as_ref().ok_or(ConfigError::NoFile)?;
        obs_util::fs::write_utf8(file, &self.to_ini_string(), cfg!(windows))?;
        Ok(())
    }

    /// `config_save_safe` : écrit `fichier.temp_ext`, puis remplace le fichier
    /// en gardant l'ancien dans `fichier.backup_ext`.
    pub fn save_safe(&self, temp_ext: &str, backup_ext: Option<&str>) -> Result<(), ConfigError> {
        let file = self.file.as_ref().ok_or(ConfigError::NoFile)?;
        obs_util::fs::write_utf8_safe(file, &self.to_ini_string(), cfg!(windows), temp_ext, backup_ext)?;
        Ok(())
    }

    /// `config_num_sections`
    pub fn num_sections(&self) -> usize {
        self.sections.len()
    }

    /// `config_get_section`
    pub fn section_name(&self, idx: usize) -> Option<&str> {
        self.sections.get_index(idx).map(|(k, _)| k.as_str())
    }

    pub fn section_names(&self) -> impl Iterator<Item = &str> {
        self.sections.keys().map(String::as_str)
    }

    /// Valeurs utilisateur d'une section, dans l'ordre du fichier.
    pub fn section_items(&self, section: &str) -> impl Iterator<Item = (&str, &str)> {
        self.sections.get(section).into_iter().flatten().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    // ---------------------------------------------------------------- écriture

    fn set_item(sections: &mut Sections, section: &str, name: &str, value: String) {
        sections.entry(section.to_owned()).or_default().insert(name.to_owned(), value);
    }

    fn set_item_default(&mut self, section: &str, name: &str, value: String) {
        if !self.has_user_value(section, name) {
            Self::set_item(&mut self.sections, section, name, value.clone());
        }
        Self::set_item(&mut self.defaults, section, name, value);
    }

    pub fn set_string(&mut self, section: &str, name: &str, value: &str) {
        Self::set_item(&mut self.sections, section, name, value.to_owned());
    }
    pub fn set_int(&mut self, section: &str, name: &str, value: i64) {
        Self::set_item(&mut self.sections, section, name, value.to_string());
    }
    pub fn set_uint(&mut self, section: &str, name: &str, value: u64) {
        Self::set_item(&mut self.sections, section, name, value.to_string());
    }
    pub fn set_bool(&mut self, section: &str, name: &str, value: bool) {
        Self::set_item(&mut self.sections, section, name, value.to_string());
    }
    /// Format `%.17g` + `.0` (`os_dtostr`).
    pub fn set_double(&mut self, section: &str, name: &str, value: f64) {
        Self::set_item(&mut self.sections, section, name, cfmt::dtostr(value));
    }

    pub fn set_default_string(&mut self, section: &str, name: &str, value: &str) {
        self.set_item_default(section, name, value.to_owned());
    }
    pub fn set_default_int(&mut self, section: &str, name: &str, value: i64) {
        self.set_item_default(section, name, value.to_string());
    }
    pub fn set_default_uint(&mut self, section: &str, name: &str, value: u64) {
        self.set_item_default(section, name, value.to_string());
    }
    pub fn set_default_bool(&mut self, section: &str, name: &str, value: bool) {
        self.set_item_default(section, name, value.to_string());
    }
    /// Format `%g` (6 chiffres significatifs), comme `config_set_default_double`.
    pub fn set_default_double(&mut self, section: &str, name: &str, value: f64) {
        self.set_item_default(section, name, cfmt::format_g(value, 6));
    }

    /// `config_remove_value` : retire la valeur utilisateur.
    pub fn remove_value(&mut self, section: &str, name: &str) -> bool {
        self.sections.get_mut(section).is_some_and(|s| s.shift_remove(name).is_some())
    }

    // ---------------------------------------------------------------- lecture

    fn find<'a>(sections: &'a Sections, section: &str, name: &str) -> Option<&'a str> {
        sections.get(section)?.get(name).map(String::as_str)
    }

    /// `config_get_string` : valeur utilisateur, sinon valeur par défaut.
    pub fn get_string(&self, section: &str, name: &str) -> Option<&str> {
        Self::find(&self.sections, section, name).or_else(|| Self::find(&self.defaults, section, name))
    }
    pub fn get_int(&self, section: &str, name: &str) -> i64 {
        self.get_string(section, name).map_or(0, str_to_int64)
    }
    pub fn get_uint(&self, section: &str, name: &str) -> u64 {
        self.get_string(section, name).map_or(0, str_to_uint64)
    }
    pub fn get_bool(&self, section: &str, name: &str) -> bool {
        self.get_string(section, name).is_some_and(str_to_bool)
    }
    pub fn get_double(&self, section: &str, name: &str) -> f64 {
        self.get_string(section, name).map_or(0.0, cfmt::strtod)
    }

    pub fn get_default_string(&self, section: &str, name: &str) -> Option<&str> {
        Self::find(&self.defaults, section, name)
    }
    pub fn get_default_int(&self, section: &str, name: &str) -> i64 {
        self.get_default_string(section, name).map_or(0, str_to_int64)
    }
    pub fn get_default_uint(&self, section: &str, name: &str) -> u64 {
        self.get_default_string(section, name).map_or(0, str_to_uint64)
    }
    pub fn get_default_bool(&self, section: &str, name: &str) -> bool {
        self.get_default_string(section, name).is_some_and(str_to_bool)
    }
    pub fn get_default_double(&self, section: &str, name: &str) -> f64 {
        self.get_default_string(section, name).map_or(0.0, cfmt::strtod)
    }

    pub fn has_user_value(&self, section: &str, name: &str) -> bool {
        Self::find(&self.sections, section, name).is_some()
    }
    pub fn has_default_value(&self, section: &str, name: &str) -> bool {
        Self::find(&self.defaults, section, name).is_some()
    }
}

fn str_to_int64(s: &str) -> i64 {
    match s.strip_prefix("0x") {
        Some(hex) => cfmt::strtoll(hex, 16),
        None => cfmt::strtoll(s, 10),
    }
}

fn str_to_uint64(s: &str) -> u64 {
    match s.strip_prefix("0x") {
        Some(hex) => cfmt::strtoull(hex, 16),
        None => cfmt::strtoull(s, 10),
    }
}

fn str_to_bool(s: &str) -> bool {
    s.eq_ignore_ascii_case("true") || str_to_uint64(s) != 0
}

// ------------------------------------------------------------------- analyse

fn parse_file(sections: &mut Sections, path: &Path, always_open: bool) -> Result<(), ConfigError> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if always_open {
                std::fs::File::create(path)?;
                return Ok(());
            }
            return Err(ConfigError::FileNotFound(path.to_owned()));
        }
        Err(e) => return Err(e.into()),
    };
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    parse_text(sections, &String::from_utf8_lossy(bytes));
    Ok(())
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn is_nl(b: u8) -> bool {
    b == b'\r' || b == b'\n'
}

/// Consomme un saut de ligne (`\r\n` et `\n\r` comptent pour un seul).
fn eat_newline(b: &[u8], pos: usize) -> usize {
    if pos + 1 < b.len() && is_nl(b[pos + 1]) && b[pos] != b[pos + 1] { pos + 2 } else { pos + 1 }
}

/// `config_parse_string` : lit jusqu'à `end` (consommé) ou jusqu'à la fin de
/// ligne. Renvoie la fin du texte lu, la nouvelle position et la réussite
/// (vraie aussi en fin de fichier quand `end` est donné, comme en C).
fn scan(b: &[u8], mut pos: usize, end: Option<u8>) -> (usize, usize, bool) {
    loop {
        if pos >= b.len() {
            return (pos, pos, end.is_some());
        }
        let c = b[pos];
        if end == Some(c) {
            return (pos, pos + 1, true);
        }
        if is_nl(c) {
            return (pos, eat_newline(b, pos), end.is_none());
        }
        pos += 1;
    }
}

fn parse_text(sections: &mut Sections, text: &str) {
    let b = text.as_bytes();
    let mut pos = 0;
    loop {
        while pos < b.len() && is_ws(b[pos]) {
            pos += 1;
        }
        if pos >= b.len() {
            return;
        }
        if b[pos] != b'[' {
            while pos < b.len() && !is_nl(b[pos]) {
                pos += 1;
            }
            continue;
        }
        let start = pos + 1;
        let (stop, next, _) = scan(b, start, Some(b']'));
        pos = next;
        if stop == start {
            return;
        }
        let name = text[start..stop].to_owned();
        let items = parse_section(b, text, &mut pos);
        sections.insert(name, items);
    }
}

fn parse_section(b: &[u8], text: &str, pos: &mut usize) -> Section {
    let mut items = Section::default();
    loop {
        while *pos < b.len() && is_ws(b[*pos]) {
            *pos += 1;
        }
        if *pos >= b.len() {
            return items;
        }
        match b[*pos] {
            b'#' => {
                while *pos < b.len() && !is_nl(b[*pos]) {
                    *pos += 1;
                }
                continue;
            }
            b'[' => return items,
            _ => {}
        }

        let name_start = *pos;
        let (name_end, next, ok) = scan(b, name_start + 1, Some(b'='));
        *pos = next;
        if !ok {
            continue;
        }
        let (value_end, next, _) = scan(b, *pos, None);
        let value = unescape(&text[*pos..value_end]);
        *pos = next;
        items.insert(text[name_start..name_end].to_owned(), value);
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek() {
                Some('\\') => {
                    chars.next();
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                    continue;
                }
                Some('n') => {
                    chars.next();
                    out.push('\n');
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

fn escape_into(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests;
