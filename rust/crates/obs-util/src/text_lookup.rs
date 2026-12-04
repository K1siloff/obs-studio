//! Fichiers de traduction des modules (`util/text-lookup.c`).
//!
//! Le format est celui des `locale/*.ini` d'OBS : `Clé="Valeur"` par ligne,
//! `#` pour un commentaire. L'analyse reproduit le C octet par octet,
//! bizarreries comprises :
//! - `\r` compte comme une espace ;
//! - une espace avant la valeur devient la valeur (`Clé = "x"` donne « » ) ;
//! - les échappements sont remplacés l'un après l'autre (`\n`, `\t`, `\r`,
//!   `\"`), sans traitement de `\\` ;
//! - une clé répétée remplace la précédente ;
//! - le texte après un octet nul est ignoré.
//!
//! Un écart voulu : une valeur réduite à un `"` en toute fin de fichier fait
//! déborder la longueur calculée par le C (écriture hors de la mémoire
//! allouée) ; ici elle donne une valeur vide.

use foldhash::fast::FixedState;
use hashbrown::HashTable;
use std::hash::BuildHasher;
use std::path::Path;

/// Une table de traductions (`lookup_t`).
///
/// Clés et valeurs sont rangées bout à bout dans un seul tampon ; la table
/// ne garde que leurs positions (une allocation par fichier, pas deux par
/// entrée).
#[derive(Clone, Default)]
pub struct TextLookup {
    buf: String,
    table: HashTable<Entry>,
    hasher: FixedState,
}

#[derive(Clone, Copy)]
struct Entry {
    hash: u64,
    key: (u32, u32),
    value: (u32, u32),
}

impl Entry {
    fn key<'a>(&self, buf: &'a str) -> &'a str {
        &buf[self.key.0 as usize..(self.key.0 + self.key.1) as usize]
    }
    fn value<'a>(&self, buf: &'a str) -> &'a str {
        &buf[self.value.0 as usize..(self.value.0 + self.value.1) as usize]
    }
}

fn span(start: usize, end: usize) -> (u32, u32) {
    (start as u32, (end - start) as u32)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Alpha,
    Digit,
    Whitespace,
    Other,
}

fn kind(ch: u8) -> Kind {
    match ch {
        b' ' | b'\r' | b'\t' | b'\n' => Kind::Whitespace,
        b'0'..=b'9' => Kind::Digit,
        b'a'..=b'z' | b'A'..=b'Z' => Kind::Alpha,
        _ => Kind::Other,
    }
}

/// Un morceau du texte (`struct strref`) : `len` suit l'arithmétique non
/// signée du C, `wrapped` signale qu'elle a débordé.
#[derive(Clone, Copy, Default)]
struct Span {
    start: usize,
    len: usize,
    set: bool,
    wrapped: bool,
}

struct Lexer<'a> {
    text: &'a [u8],
    offset: usize,
}

impl Lexer<'_> {
    fn at(&self, i: usize) -> u8 {
        self.text.get(i).copied().unwrap_or(0)
    }

    /// `lexer_getbasetoken(…, PARSE_WHITESPACE)`
    fn base_token(&mut self) -> Option<(usize, usize, Kind)> {
        let mut off = self.offset;
        let mut start = None;
        let mut ty: Option<Kind> = None;
        while self.at(off) != 0 {
            let ch = self.at(off);
            off += 1;
            let new = kind(ch);
            match ty {
                None => {
                    start = Some(off - 1);
                    ty = Some(new);
                    if new != Kind::Digit && new != Kind::Alpha {
                        let next = self.at(off);
                        if matches!((ch, next), (b'\r', b'\n') | (b'\n', b'\r')) {
                            off += 1;
                        }
                        break;
                    }
                }
                Some(t) if t != new => {
                    off -= 1;
                    break;
                }
                _ => {}
            }
        }
        self.offset = off;
        let start = start?;
        (off > start).then(|| (start, off - start, ty.unwrap_or(Kind::Other)))
    }

    /// `lookup_getstringtoken` : la suite d'une chaîne entre guillemets.
    fn string_token(&mut self, token: &mut Span) {
        let mut temp = self.offset;
        let mut was_backslash = false;
        while self.at(temp) != 0 && self.at(temp) != b'\n' {
            if !was_backslash {
                if self.at(temp) == b'\\' {
                    was_backslash = true;
                } else if self.at(temp) == b'"' {
                    temp += 1;
                    break;
                }
            } else {
                was_backslash = false;
            }
            temp += 1;
        }
        token.len += temp - self.offset;
        if self.at(token.start) == b'"' {
            token.start += 1;
            token.len -= 1;
            if self.at(temp - 1) == b'"' {
                match token.len.checked_sub(1) {
                    Some(l) => token.len = l,
                    None => {
                        token.len = 0;
                        token.wrapped = true;
                    }
                }
            }
        }
        self.offset = temp;
    }

    /// `lookup_gettoken`
    fn token(&mut self) -> Option<Span> {
        let mut s = Span::default();
        while let Some((start, len, ty)) = self.base_token() {
            let ch = self.at(start);
            if !s.set {
                if ch == b'#' {
                    while self.at(self.offset) != b'\n' && self.at(self.offset) != 0 {
                        self.offset += 1;
                    }
                } else if ty == Kind::Whitespace {
                    s = Span { start, len, set: true, wrapped: false };
                    break;
                } else {
                    s = Span { start, len, set: true, wrapped: false };
                    if ch == b'"' {
                        self.string_token(&mut s);
                        break;
                    } else if ch == b'=' {
                        break;
                    }
                }
            } else {
                if ty == Kind::Whitespace || ch == b'=' {
                    self.offset -= len;
                    break;
                }
                if ch == b'#' {
                    self.offset -= 1;
                    break;
                }
                s.len += len;
            }
        }
        (s.len != 0 || s.wrapped).then_some(s)
    }

    /// `lookup_goto_nextline`
    fn goto_next_line(&mut self) -> bool {
        loop {
            match self.token() {
                None => return false,
                Some(t) if self.at(t.start) == b'\n' => return true,
                Some(_) => {}
            }
        }
    }

    fn bytes(&self, s: Span) -> &[u8] {
        let end = (s.start + s.len).min(self.text.len());
        &self.text[s.start.min(end)..end]
    }
}

/// `convert_string` : échappements remplacés un par un, dans cet ordre.
fn convert_into(buf: &mut String, value: &[u8]) {
    let text = String::from_utf8_lossy(value);
    if !value.contains(&b'\\') {
        buf.push_str(&text);
        return;
    }
    let s = text.replace("\\n", "\n").replace("\\t", "\t").replace("\\r", "\r").replace("\\\"", "\"");
    buf.push_str(&s);
}

/// Analyse un fichier déjà lu. Renvoie `true` si le C aurait débordé.
fn add_data(t: &mut TextLookup, text: &[u8]) -> bool {
    let mut lex = Lexer { text, offset: 0 };
    let mut overflow = false;
    'outer: while let Some(name) = lex.token() {
        if lex.at(name.start) == b'\n' {
            continue;
        }
        let mut got_eq = false;
        let value = loop {
            let Some(value) = lex.token() else { break 'outer };
            if lex.at(value.start) == b'\n' {
                continue 'outer;
            } else if !got_eq && lex.at(value.start) == b'=' {
                got_eq = true;
                continue;
            }
            break value;
        };
        overflow |= name.wrapped || value.wrapped;
        t.insert(lex.bytes(name), lex.bytes(value));
        if !lex.goto_next_line() {
            break;
        }
    }
    overflow
}

/// Prépare le contenu d'un fichier comme `text_lookup_add` : BOM retiré,
/// coupé au premier octet nul, `\r` remplacé par une espace. `None` pour un
/// fichier vide.
fn prepare(bytes: &[u8]) -> Option<Vec<u8>> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if bytes.is_empty() {
        return None;
    }
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Some(bytes[..end].iter().map(|&b| if b == b'\r' { b' ' } else { b }).collect())
}

impl TextLookup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ajoute une entrée ; une clé déjà présente prend la nouvelle valeur.
    fn insert(&mut self, key: &[u8], value: &[u8]) {
        let start = self.buf.len();
        self.buf.push_str(&String::from_utf8_lossy(key));
        let key_end = self.buf.len();
        convert_into(&mut self.buf, value);
        let value = span(key_end, self.buf.len());
        let buf = &self.buf;
        let k = &buf[start..key_end];
        let hash = self.hasher.hash_one(k);
        match self.table.find_mut(hash, |e| e.key(buf) == k) {
            Some(e) => {
                // La clé existe : seule la valeur compte, la copie de la clé
                // reste inutilisée dans le tampon.
                e.value = value;
            }
            None => {
                let entry = Entry { hash, key: span(start, key_end), value };
                self.table.insert_unique(hash, entry, |e| e.hash);
            }
        }
    }

    /// `text_lookup_create` : `None` si le fichier est absent ou vide.
    pub fn from_file(path: impl AsRef<Path>) -> Option<Self> {
        let mut t = Self::new();
        t.add_file(path).then_some(t)
    }

    /// `text_lookup_add` : ajoute (et remplace) les entrées d'un fichier.
    pub fn add_file(&mut self, path: impl AsRef<Path>) -> bool {
        match std::fs::read(path) {
            Ok(bytes) => self.add_bytes(&bytes),
            Err(_) => false,
        }
    }

    /// Comme [`TextLookup::add_file`], sur le contenu d'un fichier.
    pub fn add_bytes(&mut self, bytes: &[u8]) -> bool {
        match prepare(bytes) {
            Some(text) => {
                self.buf.reserve(text.len());
                add_data(self, &text);
                true
            }
            None => false,
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut t = Self::new();
        t.add_bytes(bytes).then_some(t)
    }

    /// `text_lookup_getstr`
    pub fn get(&self, key: &str) -> Option<&str> {
        let hash = self.hasher.hash_one(key);
        self.table.find(hash, |e| e.key(&self.buf) == key).map(|e| e.value(&self.buf))
    }

    pub fn len(&self) -> usize {
        self.table.len()
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.table.iter().map(|e| (e.key(&self.buf), e.value(&self.buf)))
    }
}

impl PartialEq for TextLookup {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}

impl Eq for TextLookup {}

impl std::fmt::Debug for TextLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

/// Le contenu ferait écrire le C hors de sa mémoire (valeur `"` seule en
/// fin de fichier). Sert aux tests de parité, qui ne peuvent pas le donner
/// au C.
#[doc(hidden)]
pub fn crashes_libobs(bytes: &[u8]) -> bool {
    prepare(bytes).is_some_and(|text| add_data(&mut TextLookup::new(), &text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> TextLookup {
        TextLookup::from_bytes(s.as_bytes()).unwrap()
    }

    #[test]
    fn format_des_locales() {
        let t = parse(
            "\u{feff}# commentaire\nName=\"Valeur\"\nAutre=\"Ligne\\nsuivante \\\"cité\\\"\"\r\nNu=sans guillemets\n",
        );
        assert_eq!(t.get("Name"), Some("Valeur"));
        assert_eq!(t.get("Autre"), Some("Ligne\nsuivante \"cité\""));
        assert_eq!(t.get("Nu"), Some("sans"));
        assert_eq!(t.len(), 3);
    }

    #[test]
    fn bizarreries_du_c() {
        // L'espace après la clé devient la valeur.
        assert_eq!(parse("Cle = \"x\"\n").get("Cle"), Some(" "));
        // Une clé répétée remplace la précédente.
        assert_eq!(parse("A=\"1\"\nA=\"2\"\n").get("A"), Some("2"));
        // Rien après un octet nul.
        assert_eq!(TextLookup::from_bytes(b"A=\"1\"\0B=\"2\"").unwrap().len(), 1);
        assert!(TextLookup::from_bytes(b"").is_none());
        assert!(TextLookup::from_bytes(b"\xEF\xBB\xBF").is_none());
        // Valeur « " » seule en fin de fichier : débordement du C.
        assert!(crashes_libobs(b"A=\""));
        assert_eq!(parse("A=\"").get("A"), Some(""));
        assert!(!crashes_libobs(b"A=\"\n"));
    }
}
