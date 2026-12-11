//! Langue de l'interface.
//!
//! Les textes sont écrits en français dans le code. Dans une autre langue,
//! egui (copie de `rust/vendor/egui`) demande ici la traduction de chaque
//! texte juste avant de le dessiner. Les traductions viennent des fichiers
//! de langue d'OBS et de `data/langues/en.tsv` pour les textes propres à ce
//! logiciel, rangées par `outils/langues.py` ; un texte sans traduction dans
//! une langue s'affiche en anglais.
//!
//! Les noms de l'utilisateur (scènes, sources) et les messages du chat sont
//! dessinés sans traduction ([`egui::translate::untranslated`]).

use eframe::egui;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::RwLock;

static DATA: &[u8] = include_bytes!("../data/langues/textes.bin");

#[derive(Deserialize)]
struct Doc {
    /// Étiquette et nom de chaque langue.
    noms: BTreeMap<String, String>,
    /// Textes français, marques en `{}`.
    cles: Vec<String>,
    /// Traduction de chaque clé, marques en `{0}`, `{1}`…
    langues: HashMap<String, Vec<Option<String>>>,
}

fn doc() -> Option<Doc> {
    let mut s = String::new();
    flate2::read::ZlibDecoder::new(DATA).read_to_string(&mut s).ok()?;
    serde_json::from_str(&s).ok()
}

/// Un texte à marques : ce qui est écrit entre les marques, et la
/// traduction.
struct Template {
    parts: Vec<String>,
    to: String,
    /// Lettres écrites, pour départager.
    letters: usize,
}

impl Template {
    fn new(key: &str, to: &str) -> Self {
        let parts: Vec<String> = key.split("{}").map(str::to_owned).collect();
        let letters = parts.iter().map(|p| p.chars().filter(|c| c.is_alphabetic()).count()).sum();
        Self { parts, to: to.to_owned(), letters }
    }

    /// Ce que valent les marques dans `s`, s'il correspond.
    fn captures<'a>(&self, s: &'a str) -> Option<Vec<&'a str>> {
        let (first, rest) = self.parts.split_first()?;
        let (last, middle) = rest.split_last()?;
        let mut s = s.strip_prefix(first.as_str())?.strip_suffix(last.as_str())?;
        let mut out = Vec::new();
        for m in middle {
            let i = if m.is_empty() { 0 } else { s.find(m.as_str())? };
            out.push(&s[..i]);
            s = &s[i + m.len()..];
        }
        out.push(s);
        // Peu de lettres pour reconnaître le texte (« {} sur {} ») : les
        // marques doivent être des nombres, sinon on toucherait un nom.
        let number = |c: &&str| c.chars().any(|c| c.is_ascii_digit()) && c.chars().count() <= 12;
        (self.letters >= 6 || out.iter().all(number)).then_some(out)
    }
}

#[derive(Default)]
struct Table {
    exact: HashMap<String, String>,
    /// Les textes à marques, par premier caractère (`\0` : une marque).
    templates: HashMap<char, Vec<Template>>,
}

fn private(c: char) -> bool {
    // Icônes des polices (zone privée d'Unicode).
    ('\u{e000}'..='\u{f8ff}').contains(&c)
}

/// Espaces insécables et apostrophes ramenés aux simples.
fn normal(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{a0}' | '\u{202f}' => ' ',
            '’' => '\'',
            c => c,
        })
        .collect()
}

impl Table {
    fn new(doc: &Doc, tag: &str) -> Self {
        let mut t = Table::default();
        let empty = Vec::new();
        let list = doc.langues.get(tag).unwrap_or(&empty);
        let english = doc.langues.get("en-US").unwrap_or(&empty);
        for (i, key) in doc.cles.iter().enumerate() {
            let get = |l: &Vec<Option<String>>| l.get(i).cloned().flatten();
            let Some(to) = get(list).or_else(|| get(english)) else { continue };
            if key.contains("{}") {
                let x = Template::new(key, &to);
                let c = x.parts[0].chars().next().unwrap_or('\0');
                t.templates.entry(c).or_default().push(x);
            } else {
                t.exact.insert(key.clone(), to);
            }
        }
        for l in t.templates.values_mut() {
            l.sort_by_key(|x| std::cmp::Reverse(x.letters));
        }
        t
    }

    /// La traduction d'un texte déjà ramené aux espaces simples.
    fn find(&self, s: &str) -> Option<String> {
        if let Some(t) = self.exact.get(s) {
            return Some(t.clone());
        }
        let first = s.chars().next()?;
        for c in [first, '\0'] {
            for x in self.templates.get(&c).into_iter().flatten() {
                let Some(caps) = x.captures(s) else { continue };
                let mut out = x.to.clone();
                for (i, v) in caps.iter().enumerate() {
                    let v = self.exact.get(*v).map_or(*v, String::as_str);
                    out = out.replace(&format!("{{{i}}}"), v);
                }
                return Some(out);
            }
        }
        None
    }

    fn translate(&self, text: &str) -> Option<String> {
        // Icônes et espaces autour du texte.
        let edge = |c: char| private(c) || c.is_whitespace();
        let core = text.trim_matches(edge);
        if !core.chars().any(char::is_alphabetic) {
            return None;
        }
        let start = core.as_ptr() as usize - text.as_ptr() as usize;
        let (before, after) = (&text[..start], &text[start + core.len()..]);
        let s = normal(core);
        let found = self.find(&s).or_else(|| {
            // « Texte : », ou plusieurs morceaux à la suite.
            if let Some(base) = s.strip_suffix(':') {
                return Some(format!("{}:", self.find(base.trim_end())?));
            }
            for sep in ["\n", " · "] {
                if s.contains(sep) {
                    let list: Vec<Option<String>> = s.split(sep).map(|p| self.translate(p)).collect();
                    if list.iter().any(Option::is_some) {
                        let parts: Vec<String> =
                            s.split(sep).zip(list).map(|(p, t)| t.unwrap_or_else(|| p.to_owned())).collect();
                        return Some(parts.join(sep));
                    }
                }
            }
            None
        })?;
        Some(format!("{before}{found}{after}"))
    }
}

/// Virgules des nombres en points (« 0,8 ms ») ; `None` s'il n'y en a pas.
fn points(text: &str) -> Option<String> {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut found = false;
    let digit = |i: Option<usize>| i.and_then(|i| c.get(i)).is_some_and(char::is_ascii_digit);
    for (i, x) in c.iter().enumerate() {
        if *x == ',' && digit(i.checked_sub(1)) && digit(Some(i + 1)) {
            found = true;
            out.push('.');
        } else {
            out.push(*x);
        }
    }
    found.then_some(out)
}

/// Table de la langue choisie et traductions déjà faites.
struct Active {
    table: Table,
    /// La langue écrit les nombres avec un point.
    point: bool,
    cache: std::sync::Mutex<HashMap<String, Option<String>>>,
}

static ACTIVE: RwLock<Option<Active>> = RwLock::new(None);

fn hook(text: &str) -> Option<String> {
    let active = ACTIVE.read().ok()?;
    let a = active.as_ref()?;
    let mut cache = a.cache.lock().ok()?;
    if let Some(t) = cache.get(text) {
        return t.clone();
    }
    if cache.len() > 4096 {
        // Les textes qui changent sans cesse (compteurs) ne s'accumulent pas.
        cache.clear();
    }
    let t = a.table.translate(text);
    let t = match a.point.then(|| points(t.as_deref().unwrap_or(text))).flatten() {
        Some(p) => Some(p),
        None => t,
    };
    cache.insert(text.to_owned(), t.clone());
    t
}

static TAG: RwLock<String> = RwLock::new(String::new());

/// Langue de l'interface (`obs_get_locale`), `fr-FR` par défaut.
pub fn tag() -> String {
    TAG.read().ok().filter(|t| !t.is_empty()).map_or_else(|| "fr-FR".to_owned(), |t| t.clone())
}

/// Affiche l'interface dans cette langue (`fr-FR`, `en-US`…).
pub fn set(tag: &str) {
    if let Ok(mut t) = TAG.write() {
        tag.clone_into(&mut t);
    }
    let table = (tag != "fr-FR").then(doc).flatten().map(|d| Table::new(&d, tag));
    let on = table.is_some();
    if let Ok(mut a) = ACTIVE.write() {
        let base = tag.split('-').next().unwrap_or_default();
        let point = ["en", "zh", "ja", "ko", "th", "he", "ar", "hi", "bn", "ms", "fil"].contains(&base);
        *a = table.map(|table| Active { table, point, cache: Default::default() });
    }
    egui::translate::set_translator(on.then_some(hook as egui::translate::Translator));
}

/// Un texte hors d'egui (titre d'une fenêtre, boîte de Windows).
pub fn tr(text: &str) -> String {
    egui::translate::translate(text).unwrap_or_else(|| text.to_owned())
}

/// Langues proposées (étiquette, nom), celles d'OBS.
pub fn names() -> Vec<(String, String)> {
    doc().map(|d| d.noms.into_iter().collect()).unwrap_or_default()
}

/// Langue choisie dans user.ini, sinon celle de Windows, sinon l'anglais.
pub fn chosen(user: &obs_config::Config) -> String {
    crate::settings_general::current_locale(user, &names(), &obs_platform::system::preferred_ui_languages(), None)
}

/// Au lancement, avant la première fenêtre.
pub fn startup() {
    let user = crate::model::config_dir()
        .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
        .unwrap_or_default();
    set(&chosen(&user));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(tag: &str) -> Table {
        Table::new(&doc().expect("textes.bin"), tag)
    }

    #[test]
    fn anglais() {
        let t = table("en-US");
        let tr = |s: &str| t.translate(s).unwrap_or_else(|| format!("(pas traduit) {s}"));
        assert_eq!(tr("Aucune chaîne suivie"), "No channel followed");
        assert_eq!(tr("Mixeur audio"), "Audio Mixer");
        // Icône devant, espaces gardés.
        assert_eq!(tr("\u{e13c}  Ajouter une commande"), "\u{e13c}  Add a command");
        // Marques, et valeurs traduites elles aussi.
        assert_eq!(tr("Supprimer « Webcam »"), "Delete “Webcam”");
        assert_eq!(tr("2 chaînes"), "2 channels");
        assert_eq!(tr("12 sur 40 événements"), "12 of 40 events");
        assert_eq!(tr("7 sur 9 en ligne"), "7 of 9 online");
        assert_eq!(points("lu en 0,8 ms, puis 3,25").as_deref(), Some("lu en 0.8 ms, puis 3.25"));
        assert_eq!(points("A, B"), None);
        assert_eq!(tr("246 Mo"), "246 MB");
        // Espace insécable et deux-points.
        assert_eq!(tr("Collection illisible\u{a0}: x"), "Unreadable collection: x");
        // Un nom n'est pas pris pour un texte à marques.
        assert_eq!(t.translate("Léa sur scène"), None);
        assert_eq!(t.translate("Ma scène de jeu"), None);
        assert_eq!(t.translate("12:30"), None);
    }

    /// Une langue d'OBS : ses textes, l'anglais pour les nôtres.
    #[test]
    fn autres_langues() {
        let t = table("de-DE");
        assert_eq!(t.translate("Paramètres").as_deref(), Some("Einstellungen"));
        // Texte propre à ce logiciel, dont OBS a l'anglais.
        assert_eq!(table("ja-JP").translate("Mixeur audio").as_deref(), Some("音声ミキサー"));
        assert_eq!(t.translate("Bot de chat").as_deref(), Some("Chat bot"));
        let d = doc().unwrap();
        assert!(d.noms.len() > 50 && d.noms.contains_key("fr-FR"));
        for (tag, l) in &d.langues {
            assert_eq!(l.len(), d.cles.len(), "{tag}");
        }
    }

    /// Toutes les marques d'une traduction existent en français.
    #[test]
    fn marques() {
        let d = doc().unwrap();
        for (tag, l) in &d.langues {
            for (k, v) in d.cles.iter().zip(l) {
                let n = k.matches("{}").count();
                for i in n..9 {
                    assert!(!v.as_deref().unwrap_or("").contains(&format!("{{{i}}}")), "{tag} : {k}");
                }
            }
        }
    }
}
