//! Thèmes d'OBS (`OBSApp_Themes.cpp`) : thèmes de base (`.obt`) et styles
//! (`.ovt`) livrés avec OBS, plus ceux du dossier `obs-studio/themes` de
//! l'utilisateur. On lit leurs méta-données et leurs variables
//! (`@OBSThemeVars`) ; les couleurs des variables donnent la palette de
//! l'interface. Les règles QSS des fichiers, propres à Qt, ne s'appliquent
//! pas à egui.

use eframe::egui::Color32;
use std::collections::HashMap;
use std::path::Path;

/// `DEFAULT_THEME` d'OBS.
pub const DEFAULT_THEME: &str = "com.obsproject.Yami.Original";

/// Thème du programme tant que la personne n'en a pas choisi un autre.
pub const OWN_DEFAULT: &str = "obs-rs.Nuit";
/// Préfixe des thèmes propres au programme : OBS ne les a pas, ils sont
/// rangés à part (`ObsRsTheme`) pour qu'OBS garde le sien.
pub const OWN_PREFIX: &str = "obs-rs.";

/// Couleurs d'accent proposées : identifiant, nom, puis `--primary`,
/// `--primary_light`, `--primary_lighter`, `--primary_darker`, `--blue6`.
pub const ACCENTS: &[(&str, &str, [u32; 5])] = &[
    ("bleu", "Bleu", [0x1f6bff, 0x4d8dff, 0x9cc0ff, 0x123f96, 0x0d2b66]),
    ("turquoise", "Turquoise", [0x08877b, 0x17cdb9, 0x84efe2, 0x07544d, 0x063b36]),
    ("violet", "Violet", [0x7a35f5, 0x9d6bff, 0xcdb5ff, 0x43208f, 0x2d1561]),
    ("rose", "Rose", [0xc81e6e, 0xff4d9d, 0xffa8cf, 0x7a1043, 0x520a2d]),
    ("rouge", "Rouge", [0xc9253b, 0xff5468, 0xffa9b4, 0x7d1523, 0x540e18]),
    ("orange", "Orange", [0xc4500c, 0xff8534, 0xffc193, 0x7a3208, 0x522105]),
    ("or", "Or", [0x8f6a00, 0xffc83a, 0xffe29a, 0x5a4300, 0x3d2d00]),
    ("vert", "Vert", [0x14823a, 0x2fd06a, 0x8becae, 0x0c5126, 0x08381a]),
];

/// Couleurs d'un accent, pour un thème sombre ou clair (où le texte posé
/// dessus est noir : le fond est éclairci, le trait assombri).
pub fn accent_colors(id: &str, dark: bool) -> Option<[Color32; 5]> {
    let (_, _, v) = ACCENTS.iter().find(|(i, _, _)| *i == id)?;
    let c = v.map(|v| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
    if dark {
        return Some(c);
    }
    let mix = crate::theme::mix;
    Some([
        mix(c[1], Color32::WHITE, 0.45),
        c[0],
        c[3],
        mix(c[1], Color32::WHITE, 0.65),
        mix(c[1], Color32::WHITE, 0.82),
    ])
}

/// Thèmes livrés avec OBS (`frontend/data/themes`).
const BUILTIN: &[(&str, &str)] = &[
    ("Yami.obt", include_str!("../../../../frontend/data/themes/Yami.obt")),
    ("Yami_Acri.ovt", include_str!("../../../../frontend/data/themes/Yami_Acri.ovt")),
    ("Yami_Classic.ovt", include_str!("../../../../frontend/data/themes/Yami_Classic.ovt")),
    ("Yami_Default.ovt", include_str!("../../../../frontend/data/themes/Yami_Default.ovt")),
    ("Yami_Grey.ovt", include_str!("../../../../frontend/data/themes/Yami_Grey.ovt")),
    ("Yami_Light.ovt", include_str!("../../../../frontend/data/themes/Yami_Light.ovt")),
    ("Yami_Rachni.ovt", include_str!("../../../../frontend/data/themes/Yami_Rachni.ovt")),
    ("System.obt", include_str!("../../../../frontend/data/themes/System.obt")),
    ("Nuit.ovt", include_str!("../data/themes/Nuit.ovt")),
    ("Ardoise.ovt", include_str!("../data/themes/Ardoise.ovt")),
    ("Noir.ovt", include_str!("../data/themes/Noir.ovt")),
    ("Braise.ovt", include_str!("../data/themes/Braise.ovt")),
    ("Clair.ovt", include_str!("../data/themes/Clair.ovt")),
];

/// Ancienne clé `[General] CurrentTheme3` vers l'identifiant d'aujourd'hui
/// (`themeMigrations`).
pub const MIGRATIONS: &[(&str, &str)] = &[
    ("Yami", "com.obsproject.Yami.Original"),
    ("Grey", "com.obsproject.Yami.Grey"),
    ("Rachni", "com.obsproject.Yami.Rachni"),
    ("Light", "com.obsproject.Yami.Light"),
    ("Dark", "com.obsproject.Yami.Classic"),
    ("Acri", "com.obsproject.Yami.Acri"),
    ("System", "com.obsproject.System"),
];

/// Valeur d'une variable de thème (`OBSThemeVariable`).
#[derive(Clone, Debug, PartialEq)]
enum Var {
    Color(Color32),
    /// Taille en pixels (`4px`).
    Size(f32),
    Alias(String),
    /// `calc()`, `max()`, `min()` : seules les variables citées comptent ici.
    Math(Vec<String>),
    Other,
}

/// Un thème trouvé (`OBSTheme`).
#[derive(Clone, Debug)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub extends: String,
    /// Thème de base dont c'est un style (vide pour un thème de base).
    pub parent: String,
    pub dark: bool,
    pub base: bool,
    pub visible: bool,
    pub high_contrast: bool,
    /// Thèmes à charger avant celui-ci, du plus lointain au plus proche.
    pub dependencies: Vec<String>,
    text: String,
}

/// Retire les commentaires `/* */` (le lexeur d'OBS les saute).
fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Contenu du premier bloc `@nom { … }`.
fn block<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = s[from..].find('@') {
        let at = from + i + 1;
        let rest = s[at..].trim_start();
        if let Some(after) = rest.strip_prefix(name)
            && !after.starts_with(|c: char| c.is_alphanumeric() || c == '_')
        {
            let after = after.trim_start();
            let body = after.strip_prefix('{')?;
            let end = body.find('}')?;
            return Some(&body[..end]);
        }
        from = at;
    }
    None
}

/// Chaîne entre apostrophes ou guillemets (`cf_literal_to_str`).
fn literal(v: &str) -> Option<&str> {
    let v = v.trim();
    let q = v.chars().next()?;
    if (q == '\'' || q == '"') && v.len() >= 2 && v.ends_with(q) { Some(&v[1..v.len() - 1]) } else { None }
}

/// `ParseThemeMeta` : `None` si le thème est invalide.
fn parse_meta(filename: &str, text: &str) -> Option<Theme> {
    let clean = strip_comments(text);
    let mut t = Theme {
        id: String::new(),
        name: String::new(),
        extends: String::new(),
        parent: String::new(),
        dark: false,
        base: filename.ends_with(".obt"),
        visible: !filename.contains("System"),
        high_contrast: filename.ends_with(".oha"),
        dependencies: Vec::new(),
        text: text.to_owned(),
    };
    for entry in block(&clean, "OBSThemeMeta")?.split(';') {
        let Some((k, v)) = entry.split_once(':') else { continue };
        let Some(v) = literal(v) else { continue };
        match k.trim() {
            "dark" => t.dark = v == "true",
            "extends" => t.extends = v.to_owned(),
            "id" => t.id = v.to_owned(),
            "name" => t.name = v.to_owned(),
            _ => {}
        }
    }
    if t.id.is_empty() || t.name.is_empty() || (!t.base && t.extends.is_empty()) {
        return None;
    }
    Some(t)
}

/// Entier en tête de chaîne (`strtol`), en base `radix`.
fn strtol(s: &str, radix: u32) -> i64 {
    let s = s.trim_start();
    let digits: String = s.chars().take_while(|c| c.is_digit(radix)).collect();
    i64::from_str_radix(&digits, radix).unwrap_or(0).min(i32::MAX as i64)
}

fn rgb(c: i64) -> Color32 {
    let c = c as u32;
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Noms des variables citées par `var(--x)` dans une valeur.
fn var_names(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = v;
    while let Some(i) = rest.find("var(") {
        rest = &rest[i + 4..];
        let end = rest.find(')').unwrap_or(rest.len());
        out.push(rest[..end].trim().trim_start_matches("--").to_owned());
        rest = &rest[end..];
    }
    out
}

/// `ParseThemeVariables` : variables du bloc `@OBSThemeVars`, dans l'ordre.
fn parse_vars(text: &str) -> Vec<(String, Var)> {
    let clean = strip_comments(text);
    let Some(body) = block(&clean, "OBSThemeVars") else { return Vec::new() };
    let mut out = Vec::new();
    for entry in body.split(';') {
        let Some((k, v)) = entry.split_once(':') else { continue };
        let Some(key) = k.trim().strip_prefix("--") else { continue };
        // Les valeurs propres à un système : `os_win_` sous Windows.
        let name = match key.strip_prefix("os_win_") {
            Some(n) if !n.is_empty() => n,
            _ => key,
        };
        if key.starts_with("obs") || name.starts_with("os_") {
            continue;
        }
        let v = v.split('!').next().unwrap_or("").trim();
        let var = if let Some(hex) = v.strip_prefix('#') {
            Var::Color(rgb(strtol(hex, 16)))
        } else if let Some(args) = v.strip_prefix("rgb").map(str::trim_start).and_then(|a| a.strip_prefix('(')) {
            let mut p = args.split(',');
            let mut next = || strtol(p.next().unwrap_or(""), 10);
            let (r, g, b) = (next(), next(), next());
            Var::Color(rgb((r << 16) | (g << 8) | b))
        } else if v.starts_with("var") {
            match var_names(v).into_iter().next() {
                Some(n) => Var::Alias(n),
                None => continue,
            }
        } else if v.starts_with("calc") || v.starts_with("max") || v.starts_with("min") {
            Var::Math(var_names(v))
        } else if let Some(px) = v.strip_suffix("px")
            && let Ok(n) = px.trim().parse::<f32>()
        {
            Var::Size(n)
        } else {
            Var::Other
        };
        out.push((name.to_owned(), var));
    }
    out
}

/// `FindThemes` : thèmes d'OBS puis ceux de l'utilisateur (un identifiant
/// déjà vu est ignoré), puis l'arbre des dépendances ; un thème au parent
/// introuvable est écarté.
pub fn find(user_dir: Option<&Path>) -> Vec<Theme> {
    let mut themes: Vec<Theme> = Vec::new();
    let mut add = |t: Option<Theme>| {
        if let Some(t) = t
            && !themes.iter().any(|x| x.id == t.id)
        {
            themes.push(t);
        }
    };
    for (name, text) in BUILTIN {
        add(parse_meta(name, text));
    }
    if let Some(dir) = user_dir
        && let Ok(rd) = std::fs::read_dir(dir)
    {
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        files.sort();
        for p in files {
            let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
            if !(name.ends_with(".obt") || name.ends_with(".ovt") || name.ends_with(".oha")) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&p) {
                add(parse_meta(&name, &text));
            }
        }
    }
    let snapshot = themes.clone();
    let get = |id: &str| snapshot.iter().find(|t| t.id == id);
    let mut invalid = Vec::new();
    for t in &mut themes {
        let mut parent_id = t.extends.clone();
        while !parent_id.is_empty() {
            let Some(parent) = get(&parent_id) else {
                invalid.push(t.id.clone());
                break;
            };
            if (t.base && !parent.base) || parent.id == t.id || t.dependencies.contains(&parent.id) {
                invalid.push(t.id.clone());
                break;
            }
            if !t.base && parent.base && t.parent.is_empty() {
                t.parent = parent.id.clone();
            }
            t.dependencies.insert(0, parent.id.clone());
            parent_id = parent.extends.clone();
            if parent_id.is_empty() && !parent.base {
                invalid.push(t.id.clone());
                break;
            }
        }
    }
    themes.retain(|t| !invalid.contains(&t.id));
    themes
}

/// Thème appliqué : la palette et ce qu'il prend des réglages d'apparence.
#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub colors: Vec<Color32>,
    pub dark: bool,
    pub uses_font_scale: bool,
    pub uses_density: bool,
    /// `--border_radius` (4 px dans Yami, 2 dans Classic).
    pub radius: f32,
}

/// `ResolveVariable` : suit les alias jusqu'à une valeur.
fn resolve_var<'a>(vars: &'a HashMap<String, Var>, name: &str) -> Option<&'a Var> {
    let mut key = name;
    for _ in 0..64 {
        match vars.get(key)? {
            Var::Alias(n) => key = n,
            v => return Some(v),
        }
    }
    None
}

fn resolve(vars: &HashMap<String, Var>, name: &str) -> Option<Color32> {
    match resolve_var(vars, name)? {
        Var::Color(c) => Some(*c),
        _ => None,
    }
}

/// `SetTheme` : variables des dépendances puis du thème (les dernières
/// l'emportent), puis la palette de l'interface.
pub fn apply(themes: &[Theme], id: &str) -> Option<Applied> {
    let theme = themes.iter().find(|t| t.id == id)?;
    let mut vars: HashMap<String, Var> = HashMap::new();
    for dep in theme.dependencies.iter().chain(std::iter::once(&theme.id)) {
        let t = themes.iter().find(|t| &t.id == dep)?;
        for (k, v) in parse_vars(&t.text) {
            vars.insert(k, v);
        }
    }
    let mut uses_font_scale = false;
    let mut uses_density = false;
    for v in vars.values() {
        let names: &[String] = match v {
            Var::Alias(n) => std::slice::from_ref(n),
            Var::Math(list) => list,
            _ => continue,
        };
        uses_font_scale |= names.iter().any(|n| n == "obsFontScale");
        uses_density |= names.iter().any(|n| n == "obsPadding");
    }
    let colors = crate::theme::VARS
        .iter()
        .zip(crate::theme::YAMI)
        .map(|(var, yami)| {
            // Le texte courant (white2) devient `--text_light` dans un thème
            // clair, sinon il resterait blanc sur fond clair.
            let var = if *var == "white2" && !theme.dark { "text_light" } else { var };
            resolve(&vars, var).unwrap_or(*yami)
        })
        .collect();
    let radius = match resolve_var(&vars, "border_radius") {
        Some(Var::Size(n)) => n.clamp(0.0, 32.0),
        _ => 4.0,
    };
    Some(Applied { colors, dark: theme.dark, uses_font_scale, uses_density, radius })
}

/// `getPaddingForDensityId`.
pub fn padding_for_density(id: i64) -> f64 {
    match id {
        -2 => 0.25,
        -3 => 2.0,
        -5 => 6.0,
        _ => 4.0,
    }
}

/// Thème enregistré (`[Appearance] Theme`, sinon l'ancienne clé migrée),
/// ou celui par défaut s'il est introuvable.
pub fn saved_id(themes: &[Theme], u: &obs_config::Config) -> String {
    let mut id = u.get_string("Appearance", "Theme").unwrap_or_default().to_owned();
    if !u.has_user_value("Appearance", "Theme")
        && let Some(old) = u.get_string("General", "CurrentTheme3")
        && let Some((_, new)) = MIGRATIONS.iter().find(|(o, _)| *o == old)
    {
        id = (*new).to_owned();
    }
    if id.is_empty() || !themes.iter().any(|t| t.id == id) { DEFAULT_THEME.to_owned() } else { id }
}

/// Thème du programme : le sien (`ObsRsTheme`) s'il existe encore, sinon
/// celui par défaut.
pub fn own_id(themes: &[Theme], u: &obs_config::Config) -> String {
    match u.get_string("Appearance", "ObsRsTheme") {
        Some(id) if themes.iter().any(|t| t.id == id) => id.to_owned(),
        Some(_) => saved_id(themes, u),
        None => OWN_DEFAULT.to_owned(),
    }
}

/// Réglages de `[Appearance]` dans `user.ini`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub theme: String,
    /// Couleur d'accent (`ObsRsAccent`), vide : celle du thème.
    pub accent: String,
    /// `FontScale` (10 par défaut).
    pub font_scale: i64,
    /// `Density` : identifiant du bouton d'OBS (-2 à -5 ; 1 par défaut,
    /// qui vaut « Normale »).
    pub density: i64,
}

impl Default for Appearance {
    fn default() -> Self {
        Self { theme: OWN_DEFAULT.to_owned(), accent: String::new(), font_scale: 10, density: 1 }
    }
}

impl Appearance {
    pub fn load(themes: &[Theme], u: &obs_config::Config) -> Self {
        let int = |k: &str, d: i64| if u.has_user_value("Appearance", k) { u.get_int("Appearance", k) } else { d };
        Self {
            theme: own_id(themes, u),
            accent: u.get_string("Appearance", "ObsRsAccent").unwrap_or_default().to_owned(),
            font_scale: int("FontScale", 10),
            density: int("Density", 1),
        }
    }

    /// Lit `user.ini` (absent : les valeurs par défaut).
    pub fn read(themes: &[Theme], user_ini: &Path) -> Self {
        match obs_config::Config::open(user_ini, obs_config::OpenType::Existing) {
            Ok(u) => Self::load(themes, &u),
            Err(_) => Self::default(),
        }
    }
}

/// Pose une couleur d'accent sur une palette.
pub fn set_accent(colors: &mut [Color32], c: [Color32; 5]) {
    for (name, v) in ["primary", "primary_light", "primary_lighter", "primary_darker", "blue6"].iter().zip(c) {
        if let Some(i) = crate::theme::VARS.iter().position(|x| x == name) {
            colors[i] = v;
        }
    }
}

/// `SetTheme` : palette du thème, puis taille de police et densité si le
/// thème s'en sert. `None` si le thème est introuvable (rien ne change).
pub fn activate(ctx: &eframe::egui::Context, themes: &[Theme], a: &Appearance) -> Option<Applied> {
    let mut applied = apply(themes, &a.theme)?;
    if let Some(c) = accent_colors(&a.accent, applied.dark) {
        set_accent(&mut applied.colors, c);
    }
    crate::theme::apply_palette(&applied.colors, applied.dark, applied.radius);
    let font = if applied.uses_font_scale { a.font_scale } else { 10 };
    let pad = if applied.uses_density { padding_for_density(a.density) } else { 4.0 };
    crate::theme::set_appearance(ctx, font, pad);
    Some(applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_d_obs_et_palettes() {
        let themes = find(None);
        let ids: Vec<&str> = themes.iter().map(|t| t.id.as_str()).collect();
        for id in [
            "com.obsproject.Yami",
            "com.obsproject.Yami.Original",
            "com.obsproject.Yami.Acri",
            "com.obsproject.Yami.Classic",
            "com.obsproject.Yami.Grey",
            "com.obsproject.Yami.Light",
            "com.obsproject.Yami.Rachni",
            "com.obsproject.System",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
        let original = themes.iter().find(|t| t.id == DEFAULT_THEME).unwrap();
        assert_eq!(original.parent, "com.obsproject.Yami");
        assert_eq!(original.name, "Default");
        assert!(!themes.iter().find(|t| t.id == "com.obsproject.System").unwrap().visible);
        // Default = les couleurs de départ (Yami), au bit près.
        let a = apply(&themes, DEFAULT_THEME).unwrap();
        assert_eq!(a.colors, crate::theme::YAMI);
        assert!(a.dark && a.uses_font_scale && a.uses_density);
        assert_eq!(a.radius, 4.0);
        assert_eq!(apply(&themes, "com.obsproject.Yami.Classic").unwrap().radius, 2.0);
        // Grey change les gris : fond de fenêtre grey7 = rgb(33,33,33).
        let g = apply(&themes, "com.obsproject.Yami.Grey").unwrap();
        let bg = crate::theme::VARS.iter().position(|v| *v == "bg_window").unwrap();
        assert_eq!(g.colors[bg], Color32::from_rgb(33, 33, 33));
        // Light : thème clair, texte black1.
        let l = apply(&themes, "com.obsproject.Yami.Light").unwrap();
        let text = crate::theme::VARS.iter().position(|v| *v == "text").unwrap();
        assert!(!l.dark);
        assert_eq!(l.colors[text], Color32::from_rgb(0x0a, 0x0a, 0x0a));
        // Rachni : boutons `--primary_light` = rgb(0,188,212).
        let r = apply(&themes, "com.obsproject.Yami.Rachni").unwrap();
        let button = crate::theme::VARS.iter().position(|v| *v == "button_bg").unwrap();
        assert_eq!(r.colors[button], Color32::from_rgb(0, 188, 212));
    }

    #[test]
    fn theme_utilisateur_et_migration() {
        let dir = std::env::temp_dir().join(format!("obs-rs-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Mien.ovt"),
            "@OBSThemeMeta { name: 'Mien'; id: 'perso.mien'; extends: 'com.obsproject.Yami'; dark: 'true'; }\n\
             @OBSThemeVars { --primary: #00FF00; /* note */ --os_win_bg_base: rgb(1, 2, 3); }",
        )
        .unwrap();
        // Sans parent connu : écarté.
        std::fs::write(dir.join("Orphelin.ovt"), "@OBSThemeMeta { name: 'O'; id: 'perso.o'; extends: 'rien'; }")
            .unwrap();
        let themes = find(Some(&dir));
        assert!(!themes.iter().any(|t| t.id == "perso.o"));
        let a = apply(&themes, "perso.mien").unwrap();
        let at = |v: &str| a.colors[crate::theme::VARS.iter().position(|x| *x == v).unwrap()];
        assert_eq!(at("primary"), Color32::from_rgb(0, 255, 0));
        assert_eq!(at("bg_base"), Color32::from_rgb(1, 2, 3));
        std::fs::remove_dir_all(&dir).ok();

        let ini = dir.with_extension("ini");
        std::fs::write(&ini, "[General]\nCurrentTheme3=Dark\n").unwrap();
        let u = obs_config::Config::open(&ini, obs_config::OpenType::Existing).unwrap();
        assert_eq!(saved_id(&themes, &u), "com.obsproject.Yami.Classic");
        std::fs::write(&ini, "[Appearance]\nTheme=inconnu\n").unwrap();
        let u = obs_config::Config::open(&ini, obs_config::OpenType::Existing).unwrap();
        assert_eq!(saved_id(&themes, &u), DEFAULT_THEME);
        std::fs::remove_file(&ini).ok();
    }
}
