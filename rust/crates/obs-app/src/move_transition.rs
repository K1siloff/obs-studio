//! Transition « Move » d'Exeldro (obs-move-transition 3.2.2,
//! `move-transition.c`) : les éléments des deux scènes sont appariés (même
//! source, même nom, clone, partie du nom, même type et mêmes réglages,
//! scènes imbriquées), puis chacun glisse de sa place dans A à sa place
//! dans B (position, échelle, rotation, rognage, cadre), avec accélération
//! et courbe ; les autres entrent ou sortent par un bord, le centre ou un
//! zoom. Chaque élément peut passer par une autre transition de la
//! collection, et le filtre « Move transition override » change ces
//! réglages pour une source.
//!
//! Ce fichier tient l'appariement (`move_start_init`) et la géométrie de
//! chaque élément (`render2_item`) ; le dessin est dans `video_move.rs`.

use crate::model::Loaded;
use obs_data::{Data, DataType, Vec2};
use obs_properties::{ComboFormat, ComboType, GroupType, Properties, PropertyContainer, TextType};
use obs_scene::{Affine2, Alignment, BlendMethod, BlendType, BoundsType, Canvas, Crop, ScaleFilter, SceneItem, Source};
use std::sync::{Mutex, OnceLock};

pub const ID: &str = "move_transition";
pub const NAME: &str = "Move";
pub const OVERRIDE_FILTER_ID: &str = "move_transition_override_filter";
pub const OVERRIDE_FILTER_NAME: &str = "Move transition override";

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/move-transition.913/\">Move Transition</a> (3.2.2) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

const NO_OVERRIDE: i64 = -1;
const ZOOM_NO: i64 = 0;
const ZOOM_YES: i64 = 1;

pub const EASE_NONE: i64 = 0;
pub const EASE_IN: i64 = 1;
pub const EASE_OUT: i64 = 2;
pub const EASE_IN_OUT: i64 = 3;

pub const EASING_QUADRATIC: i64 = 1;
pub const EASING_CUBIC: i64 = 2;
pub const EASING_QUARTIC: i64 = 3;
pub const EASING_QUINTIC: i64 = 4;
pub const EASING_SINE: i64 = 5;
pub const EASING_CIRCULAR: i64 = 6;
pub const EASING_EXPONENTIAL: i64 = 7;
pub const EASING_ELASTIC: i64 = 8;
pub const EASING_BOUNCE: i64 = 9;
pub const EASING_BACK: i64 = 10;

pub const POS_NONE: i64 = 0;
pub const POS_CENTER: i64 = 1 << 0;
pub const POS_EDGE: i64 = 1 << 1;
pub const POS_LEFT: i64 = 1 << 2;
pub const POS_RIGHT: i64 = 1 << 3;
pub const POS_TOP: i64 = 1 << 4;
pub const POS_BOTTOM: i64 = 1 << 5;
pub const POS_SWIPE: i64 = 1 << 6;

/// `enum obs_transition_scale_type`
pub const SCALE_MAX_ONLY: i64 = 0;
pub const SCALE_ASPECT: i64 = 1;
pub const SCALE_STRETCH: i64 = 2;

const LEFT: u32 = Alignment::LEFT.0;
const RIGHT: u32 = Alignment::RIGHT.0;
const TOP: u32 = Alignment::TOP.0;
const BOTTOM: u32 = Alignment::BOTTOM.0;

/// Fonctions d'accélération (`easing.c`, Auerhaus Development), en
/// `float` comme le plugin, en `double` là où le C passe par `sin`,
/// `cos`, `sqrt` et `pow`.
pub mod ease {
    use std::f64::consts::{FRAC_PI_2, PI};

    pub fn quadratic_in(p: f32) -> f32 {
        p * p
    }
    pub fn quadratic_out(p: f32) -> f32 {
        -(p * (p - 2.0))
    }
    pub fn quadratic_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 { 2.0 * p * p } else { (-2.0 * p * p) + (4.0 * p) - 1.0 }
    }
    pub fn cubic_in(p: f32) -> f32 {
        p * p * p
    }
    pub fn cubic_out(p: f32) -> f32 {
        let f = p - 1.0;
        f * f * f + 1.0
    }
    pub fn cubic_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 {
            4.0 * p * p * p
        } else {
            let f = (2.0 * p) - 2.0;
            0.5 * f * f * f + 1.0
        }
    }
    pub fn quartic_in(p: f32) -> f32 {
        p * p * p * p
    }
    pub fn quartic_out(p: f32) -> f32 {
        let f = p - 1.0;
        f * f * f * (1.0 - p) + 1.0
    }
    pub fn quartic_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 {
            8.0 * p * p * p * p
        } else {
            let f = p - 1.0;
            -8.0 * f * f * f * f + 1.0
        }
    }
    pub fn quintic_in(p: f32) -> f32 {
        p * p * p * p * p
    }
    pub fn quintic_out(p: f32) -> f32 {
        let f = p - 1.0;
        f * f * f * f * f + 1.0
    }
    pub fn quintic_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 {
            16.0 * p * p * p * p * p
        } else {
            let f = (2.0 * p) - 2.0;
            0.5 * f * f * f * f * f + 1.0
        }
    }
    pub fn sine_in(p: f32) -> f32 {
        ((p - 1.0) as f64 * FRAC_PI_2).sin() as f32 + 1.0
    }
    pub fn sine_out(p: f32) -> f32 {
        (p as f64 * FRAC_PI_2).sin() as f32
    }
    pub fn sine_in_out(p: f32) -> f32 {
        (0.5 * (1.0 - (p as f64 * PI).cos())) as f32
    }
    pub fn circular_in(p: f32) -> f32 {
        (1.0 - ((1.0 - (p * p)) as f64).sqrt()) as f32
    }
    pub fn circular_out(p: f32) -> f32 {
        (((2.0 - p) * p) as f64).sqrt() as f32
    }
    pub fn circular_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 {
            (0.5 * (1.0 - ((1.0 - 4.0 * (p * p)) as f64).sqrt())) as f32
        } else {
            (0.5 * ((-((2.0 * p) - 3.0) * ((2.0 * p) - 1.0)) as f64).sqrt() + 0.5) as f32
        }
    }
    pub fn exponential_in(p: f32) -> f32 {
        if p == 0.0 { p } else { 2f64.powf((10.0 * (p - 1.0)) as f64) as f32 }
    }
    pub fn exponential_out(p: f32) -> f32 {
        if p == 1.0 { p } else { (1.0 - 2f64.powf((-10.0 * p) as f64)) as f32 }
    }
    pub fn exponential_in_out(p: f32) -> f32 {
        if p == 0.0 || p == 1.0 {
            return p;
        }
        if (p as f64) < 0.5 {
            (0.5 * 2f64.powf(((20.0 * p) - 10.0) as f64)) as f32
        } else {
            (-0.5 * 2f64.powf(((-20.0 * p) + 10.0) as f64) + 1.0) as f32
        }
    }
    pub fn elastic_in(p: f32) -> f32 {
        ((13.0 * FRAC_PI_2 * p as f64).sin() * 2f64.powf((10.0 * (p - 1.0)) as f64)) as f32
    }
    pub fn elastic_out(p: f32) -> f32 {
        ((-13.0 * FRAC_PI_2 * (p + 1.0) as f64).sin() * 2f64.powf((-10.0 * p) as f64) + 1.0) as f32
    }
    pub fn elastic_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 {
            (0.5 * (13.0 * FRAC_PI_2 * (2.0 * p) as f64).sin() * 2f64.powf((10.0 * ((2.0 * p) - 1.0)) as f64)) as f32
        } else {
            (0.5 * ((-13.0 * FRAC_PI_2 * ((2.0 * p - 1.0) + 1.0) as f64).sin()
                * 2f64.powf((-10.0 * (2.0 * p - 1.0)) as f64)
                + 2.0)) as f32
        }
    }
    pub fn back_in(p: f32) -> f32 {
        ((p * p * p) as f64 - p as f64 * (p as f64 * PI).sin()) as f32
    }
    pub fn back_out(p: f32) -> f32 {
        let f = 1.0 - p;
        (1.0 - ((f * f * f) as f64 - f as f64 * (f as f64 * PI).sin())) as f32
    }
    pub fn back_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 {
            let f = 2.0 * p;
            (0.5 * ((f * f * f) as f64 - f as f64 * (f as f64 * PI).sin())) as f32
        } else {
            let f = 1.0 - (2.0 * p - 1.0);
            (0.5 * (1.0 - ((f * f * f) as f64 - f as f64 * (f as f64 * PI).sin())) + 0.5) as f32
        }
    }
    pub fn bounce_in(p: f32) -> f32 {
        1.0 - bounce_out(1.0 - p)
    }
    pub fn bounce_out(p: f32) -> f32 {
        let q = p as f64;
        if q < 4.0 / 11.0 {
            (121.0 * p * p) / 16.0
        } else if q < 8.0 / 11.0 {
            (363.0 / 40.0 * p * p) - (99.0 / 10.0 * p) + 17.0 / 5.0
        } else if q < 9.0 / 10.0 {
            (4356.0 / 361.0 * p * p) - (35442.0 / 1805.0 * p) + 16061.0 / 1805.0
        } else {
            (54.0 / 5.0 * p * p) - (513.0 / 25.0 * p) + 268.0 / 25.0
        }
    }
    pub fn bounce_in_out(p: f32) -> f32 {
        if (p as f64) < 0.5 { 0.5 * bounce_in(p * 2.0) } else { 0.5 * bounce_out(p * 2.0 - 1.0) + 0.5 }
    }
}

/// `get_eased`
pub fn get_eased(f: f32, easing: i64, function: i64) -> f32 {
    use ease::*;
    let pick = |fns: [fn(f32) -> f32; 10]| match function {
        1..=10 => fns[(function - 1) as usize](f),
        _ => f,
    };
    match easing {
        EASE_IN => pick([
            quadratic_in,
            cubic_in,
            quartic_in,
            quintic_in,
            sine_in,
            circular_in,
            exponential_in,
            elastic_in,
            bounce_in,
            back_in,
        ]),
        EASE_OUT => pick([
            quadratic_out,
            cubic_out,
            quartic_out,
            quintic_out,
            sine_out,
            circular_out,
            exponential_out,
            elastic_out,
            bounce_out,
            back_out,
        ]),
        EASE_IN_OUT => pick([
            quadratic_in_out,
            cubic_in_out,
            quartic_in_out,
            quintic_in_out,
            sine_in_out,
            circular_in_out,
            exponential_in_out,
            elastic_in_out,
            bounce_in_out,
            back_in_out,
        ]),
        _ => f,
    }
}

// ------------------------------------------------------------ réglages

/// `move_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_int("easing_match", EASE_IN_OUT);
    s.set_default_int("easing_in", EASE_IN_OUT);
    s.set_default_int("easing_out", EASE_IN_OUT);
    s.set_default_int("easing_function_match", EASING_CUBIC);
    s.set_default_int("easing_function_in", EASING_CUBIC);
    s.set_default_int("easing_function_out", EASING_CUBIC);
    s.set_default_int("position_in", POS_EDGE | POS_LEFT);
    s.set_default_double("zoom_in", 0.0);
    s.set_default_int("position_out", POS_EDGE | POS_RIGHT);
    s.set_default_double("zoom_out", 0.0);
    s.set_default_double("curve_match", 0.0);
    s.set_default_double("curve_in", 0.0);
    s.set_default_double("curve_out", 0.0);
    s.set_default_int("switch_percentage", 50);
    s.set_default_bool("nested_scenes", true);
}

/// Réglages lus par `move_update`.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub easing_move: i64,
    pub easing_in: i64,
    pub easing_out: i64,
    pub easing_function_move: i64,
    pub easing_function_in: i64,
    pub easing_function_out: i64,
    pub position_in: i64,
    pub position_out: i64,
    pub zoom_in: f32,
    pub zoom_out: f32,
    pub curve_move: f32,
    pub curve_in: f32,
    pub curve_out: f32,
    pub transition_in: String,
    pub transition_out: String,
    pub transition_move: String,
    pub part_match: bool,
    pub number_match: bool,
    pub last_word_match: bool,
    pub transition_move_scale: i64,
    pub switch_percentage: u32,
    pub nested_scenes: bool,
}

impl Settings {
    /// `move_update` (valeurs par défaut comprises). Un ancien `zoom_in`
    /// booléen devient 0 % (oui) ou 100 % (non) ; le plugin teste le type
    /// de `zoom_in` aussi pour `zoom_out`, dont l'ancien booléen se lit
    /// donc 0.
    pub fn read(settings: &Data) -> Self {
        let mut s = settings.clone();
        defaults(&mut s);
        let is_bool = |s: &Data, k: &str| s.item(k).is_some_and(|i| i.data_type() == DataType::Boolean);
        let zoom_in = if is_bool(&s, "zoom_in") {
            if s.get_bool("zoom_in") { 0.0 } else { 100.0 }
        } else {
            s.get_double("zoom_in")
        };
        let zoom_out = if is_bool(&s, "zoom_out") { 0.0 } else { s.get_double("zoom_out") };
        Self {
            easing_move: s.get_int("easing_match"),
            easing_in: s.get_int("easing_in"),
            easing_out: s.get_int("easing_out"),
            easing_function_move: s.get_int("easing_function_match"),
            easing_function_in: s.get_int("easing_function_in"),
            easing_function_out: s.get_int("easing_function_out"),
            position_in: s.get_int("position_in"),
            position_out: s.get_int("position_out"),
            zoom_in: zoom_in as f32 / 100.0,
            zoom_out: zoom_out as f32 / 100.0,
            curve_move: s.get_double("curve_match") as f32,
            curve_in: s.get_double("curve_in") as f32,
            curve_out: s.get_double("curve_out") as f32,
            transition_in: s.get_string("transition_in").to_owned(),
            transition_out: s.get_string("transition_out").to_owned(),
            transition_move: s.get_string("transition_match").to_owned(),
            part_match: s.get_bool("name_part_match"),
            number_match: s.get_bool("name_number_match"),
            last_word_match: s.get_bool("name_last_word_match"),
            transition_move_scale: s.get_int("transition_scale_match"),
            switch_percentage: s.get_int("switch_percentage") as u32,
            nested_scenes: s.get_bool("nested_scenes"),
        }
    }
}

/// Transitions de la collection (`obs_frontend_get_transitions`), lues
/// au chargement pour les listes des propriétés.
fn transition_names() -> &'static Mutex<Vec<String>> {
    static N: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    N.get_or_init(|| Mutex::new(vec!["Coupure".into(), "Fondu".into()]))
}

/// Collection (re)chargée : noms relus.
pub fn sync_transitions(l: &Loaded) {
    *transition_names().lock().unwrap_or_else(|e| e.into_inner()) = crate::scene_transition::names(l);
}

fn add_positions(p: &mut obs_properties::Property) {
    for (name, v) in [
        ("Aucune", POS_NONE),
        ("Centre", POS_CENTER),
        ("Loin du centre", POS_EDGE),
        ("En haut à gauche", POS_EDGE | POS_TOP | POS_LEFT),
        ("En haut au centre", POS_EDGE | POS_TOP),
        ("En haut à droite", POS_EDGE | POS_TOP | POS_RIGHT),
        ("Au centre à droite", POS_EDGE | POS_RIGHT),
        ("En bas à droite", POS_EDGE | POS_BOTTOM | POS_RIGHT),
        ("En bas au centre", POS_EDGE | POS_BOTTOM),
        ("En bas à gauche", POS_EDGE | POS_BOTTOM | POS_LEFT),
        ("Au centre à gauche", POS_EDGE | POS_LEFT),
        ("Gauche", POS_SWIPE | POS_LEFT),
        ("Haut", POS_SWIPE | POS_TOP),
        ("Droite", POS_SWIPE | POS_RIGHT),
        ("Bas", POS_SWIPE | POS_BOTTOM),
    ] {
        p.list_add_int(name, v);
    }
}

fn add_easings(p: &mut obs_properties::Property) {
    for (name, v) in [
        ("Sans accélération", EASE_NONE),
        ("Accélérer", EASE_IN),
        ("Ralentir", EASE_OUT),
        ("Accélérer puis ralentir", EASE_IN_OUT),
    ] {
        p.list_add_int(name, v);
    }
}

fn add_easing_functions(p: &mut obs_properties::Property) {
    for (name, v) in [
        ("Quadratique", EASING_QUADRATIC),
        ("Cubique", EASING_CUBIC),
        ("Quartique", EASING_QUARTIC),
        ("Quintique", EASING_QUINTIC),
        ("Sinusoïdale", EASING_SINE),
        ("Circulaire", EASING_CIRCULAR),
        ("Exponentielle", EASING_EXPONENTIAL),
        ("Élastique", EASING_ELASTIC),
        ("Rebond", EASING_BOUNCE),
        ("Recul", EASING_BACK),
    ] {
        p.list_add_int(name, v);
    }
}

fn add_transitions(p: &mut obs_properties::Property) {
    p.list_add_string("Aucune", "None");
    for n in transition_names().lock().unwrap_or_else(|e| e.into_inner()).iter() {
        p.list_add_string(n, n);
    }
}

fn add_scales(p: &mut obs_properties::Property) {
    p.list_add_int(
        "Maximum seulement : garder les proportions, sans dépasser la taille de chaque source",
        SCALE_MAX_ONLY,
    );
    p.list_add_int("Proportions : toujours redimensionner, en gardant les proportions", SCALE_ASPECT);
    p.list_add_int("Étirer : redimensionner et étirer à la taille de la transition", SCALE_STRETCH);
}

/// `move_properties`
pub fn properties() -> Properties {
    let mut ppts = Properties::new();
    let mut g = Properties::new();
    g.add_bool("name_part_match", "contient le nom de l'autre source");
    g.add_bool("name_number_match", "sans les chiffres de la fin, est le nom de l'autre source");
    g.add_bool("name_last_word_match", "sans le dernier mot, est le nom de l'autre source");
    ppts.add_group("match", "Apparier si le nom de la source", GroupType::Normal, g);

    let mut g = Properties::new();
    g.add_bool("nested_scenes", "Apparier les scènes imbriquées");
    g.add_bool("cache_transitions", "Garder les transitions en cache");
    if let Some(p) = g.add_int_slider("switch_percentage", "Point de bascule", 0, 100, 1) {
        p.int_set_suffix(Some("%"));
    }
    ppts.add_group("move_all", "Général", GroupType::Normal, g);

    let mut g = Properties::new();
    if let Some(p) = g.add_list("easing_match", "Accélération", ComboType::List, ComboFormat::Int) {
        add_easings(p);
    }
    if let Some(p) = g.add_list("easing_function_match", "Fonction d'accélération", ComboType::List, ComboFormat::Int)
    {
        add_easing_functions(p);
    }
    if let Some(p) = g.add_list("transition_match", "Transition", ComboType::List, ComboFormat::String) {
        add_transitions(p);
    }
    if let Some(p) =
        g.add_list("transition_scale_match", "Mise à l'échelle de la transition", ComboType::List, ComboFormat::Int)
    {
        add_scales(p);
    }
    g.add_float_slider("curve_match", "Courbe", -2.0, 2.0, 0.01);
    ppts.add_group("move_match", "Éléments appariés", GroupType::Normal, g);

    for (key, label, dir) in
        [("move_in", "Éléments qui apparaissent", "in"), ("move_out", "Éléments qui disparaissent", "out")]
    {
        let mut g = Properties::new();
        if let Some(p) = g.add_list(&format!("easing_{dir}"), "Accélération", ComboType::List, ComboFormat::Int) {
            add_easings(p);
        }
        if let Some(p) =
            g.add_list(&format!("easing_function_{dir}"), "Fonction d'accélération", ComboType::List, ComboFormat::Int)
        {
            add_easing_functions(p);
        }
        if let Some(p) = g.add_float_slider(&format!("zoom_{dir}"), "Zoom", 0.0, 200.0, 1.0) {
            p.float_set_suffix(Some("%"));
        }
        if let Some(p) = g.add_list(&format!("position_{dir}"), "Position", ComboType::List, ComboFormat::Int) {
            add_positions(p);
        }
        if let Some(p) = g.add_list(&format!("transition_{dir}"), "Transition", ComboType::List, ComboFormat::String) {
            add_transitions(p);
        }
        g.add_float_slider(&format!("curve_{dir}"), "Courbe", -2.0, 2.0, 0.01);
        ppts.add_group(key, label, GroupType::Normal, g);
    }
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// `move_override_filter_defaults`
pub fn override_defaults(s: &mut Data) {
    for k in [
        "start_delay_match_to",
        "start_delay_match_from",
        "start_delay_in",
        "start_delay_out",
        "end_delay_match_to",
        "end_delay_match_from",
        "end_delay_in",
        "end_delay_out",
        "easing_match",
        "easing_in",
        "easing_out",
        "easing_function_match",
        "easing_function_in",
        "easing_function_out",
        "position_in",
        "zoom_in",
        "position_out",
        "zoom_out",
        "transition_scale_match",
    ] {
        s.set_default_int(k, NO_OVERRIDE);
    }
}

/// `move_override_filter_properties` : `parent` est la source du filtre,
/// `items` les noms des sources de ses éléments si c'est une scène,
/// `sources` les noms de toutes les sources et scènes.
/// `moves` : filtres de Move de la scène du filtre puis de la source
/// visée (`prop_list_add_move_source_filter`).
pub fn override_properties(items: Option<&[String]>, sources: &[String], moves: &[String]) -> Properties {
    let mut ppts = Properties::new();
    if let Some(items) = items
        && let Some(p) = ppts.add_list("source", "Source", ComboType::List, ComboFormat::String)
    {
        p.list_add_string("", "");
        for n in items {
            p.list_add_string(n, n);
        }
    }
    let no = "Ne pas remplacer";
    let delay = |g: &mut Properties, k: &str, label: &str| {
        if let Some(p) = g.add_int_slider(k, label, -1, 100, 1) {
            p.int_set_suffix(Some("%"));
        }
    };
    let mut g = Properties::new();
    if let Some(p) = g.add_list("match_source", "Apparier avec la source", ComboType::Editable, ComboFormat::String) {
        p.list_add_string("", "");
        for n in sources {
            p.list_add_string(n, n);
        }
    }
    delay(&mut g, "start_delay_match_to", "Délai de départ (vers)");
    delay(&mut g, "end_delay_match_to", "Délai de fin (vers)");
    delay(&mut g, "start_delay_match_from", "Délai de départ (depuis)");
    delay(&mut g, "end_delay_match_from", "Délai de fin (depuis)");
    if let Some(p) = g.add_list("easing_match", "Accélération", ComboType::List, ComboFormat::Int) {
        p.list_add_int(no, NO_OVERRIDE);
        add_easings(p);
    }
    if let Some(p) = g.add_list("easing_function_match", "Fonction d'accélération", ComboType::List, ComboFormat::Int)
    {
        p.list_add_int(no, NO_OVERRIDE);
        add_easing_functions(p);
    }
    if let Some(p) = g.add_list("transition_match", "Transition", ComboType::List, ComboFormat::String) {
        p.list_add_string(no, "");
        add_transitions(p);
    }
    if let Some(p) =
        g.add_list("transition_scale_match", "Mise à l'échelle de la transition", ComboType::List, ComboFormat::Int)
    {
        p.list_add_int(no, NO_OVERRIDE);
        add_scales(p);
    }
    let mut c = Properties::new();
    c.add_float_slider("curve_match", "Courbe", -2.0, 2.0, 0.01);
    g.add_group("curve_override_match", "Remplacer la courbe", GroupType::Checkable, c);
    let start_move = |g: &mut Properties, k: &str, label: &str| {
        if let Some(p) = g.add_list(k, label, ComboType::Editable, ComboFormat::String) {
            p.list_add_string("", "");
            for n in moves {
                p.list_add_string(n, n);
            }
        }
    };
    start_move(&mut g, "start_move_match_from", "Lancer le mouvement (depuis)");
    start_move(&mut g, "start_move_match_to", "Lancer le mouvement (vers)");
    ppts.add_group("move_match", "Éléments appariés", GroupType::Normal, g);
    for (key, label, dir) in
        [("move_in", "Éléments qui apparaissent", "in"), ("move_out", "Éléments qui disparaissent", "out")]
    {
        let mut g = Properties::new();
        delay(&mut g, &format!("start_delay_{dir}"), "Délai de départ");
        delay(&mut g, &format!("end_delay_{dir}"), "Délai de fin");
        if let Some(p) = g.add_list(&format!("easing_{dir}"), "Accélération", ComboType::List, ComboFormat::Int) {
            p.list_add_int(no, NO_OVERRIDE);
            add_easings(p);
        }
        if let Some(p) =
            g.add_list(&format!("easing_function_{dir}"), "Fonction d'accélération", ComboType::List, ComboFormat::Int)
        {
            p.list_add_int(no, NO_OVERRIDE);
            add_easing_functions(p);
        }
        if let Some(p) = g.add_list(&format!("zoom_{dir}"), "Zoom", ComboType::List, ComboFormat::Int) {
            p.list_add_int(no, NO_OVERRIDE);
            p.list_add_int("Non", ZOOM_NO);
            p.list_add_int("Oui", ZOOM_YES);
        }
        if let Some(p) = g.add_list(&format!("position_{dir}"), "Position", ComboType::List, ComboFormat::Int) {
            p.list_add_int(no, NO_OVERRIDE);
            add_positions(p);
        }
        if let Some(p) = g.add_list(&format!("transition_{dir}"), "Transition", ComboType::List, ComboFormat::String) {
            p.list_add_string(no, "");
            add_transitions(p);
        }
        let mut c = Properties::new();
        c.add_float_slider(&format!("curve_{dir}"), "Courbe", -2.0, 2.0, 0.01);
        g.add_group(&format!("curve_override_{dir}"), "Remplacer la courbe", GroupType::Checkable, c);
        start_move(&mut g, &format!("start_move_match_{dir}"), "Lancer le mouvement");
        ppts.add_group(key, label, GroupType::Normal, g);
    }
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// Filtres de Move que le départ de la transition déclenche
/// (`move_start_init`) : « Move sortant » sur la scène A, « Move entrant »
/// sur B, puis pour chaque élément « Move apparié », « entrant » ou
/// « sortant » sur sa source, et les filtres nommés par les surcharges.
pub fn filter_events(plan: &Plan, a: Option<&View>, b: Option<&View>) -> Vec<crate::move_filter::Event> {
    use crate::move_filter::Event;
    let mut out = Vec::new();
    if let Some(a) = a {
        out.push(Event::MoveOut(a.source.uuid.clone()));
    }
    if let Some(b) = b {
        out.push(Event::MoveIn(b.source.uuid.clone()));
    }
    for item in &plan.items {
        let (sa, sb) = (item.a.as_ref().map(|i| &i.source.uuid), item.b.as_ref().map(|i| &i.source.uuid));
        if item.matched() {
            for u in [sa, sb.filter(|b| Some(*b) != sa)].into_iter().flatten() {
                out.push(Event::MoveMatch(u.clone()));
            }
        } else if let Some(u) = sb {
            out.push(Event::MoveIn(u.clone()));
        } else if let Some(u) = sa {
            out.push(Event::MoveOut(u.clone()));
        }
        for (scene, source, name) in &item.start_moves {
            out.push(Event::Start { scene: scene.clone(), source: source.clone(), name: name.clone() });
        }
    }
    out
}

// ---------------------------------------------------------- appariement

/// Élément d'une des deux scènes, avec sa source.
#[derive(Clone, Debug)]
pub struct It {
    pub item: SceneItem,
    pub source: Source,
    /// Scène qui le contient (ses filtres de surcharge) ; `None` pour la
    /// scène privée d'une source seule.
    pub scene: Option<Source>,
    pub canvas: Canvas,
    /// `obs_sceneitem_get_order_position`
    pub order: usize,
}

impl It {
    fn is_scene(&self) -> bool {
        self.source.id == "scene"
    }
    fn is_group(&self) -> bool {
        self.source.id == "group"
    }
    fn scale(&self) -> Vec2 {
        self.item.canvas_scale(self.canvas)
    }
    fn pos(&self) -> Vec2 {
        self.item.absolute_pos(self.canvas)
    }
    fn bounds(&self) -> Vec2 {
        self.item.absolute_bounds(self.canvas)
    }
    fn align(&self) -> u32 {
        self.item.align.0
    }
    fn bounds_align(&self) -> u32 {
        self.item.bounds_align.0
    }
}

/// Une des deux faces de la transition : une scène (ses éléments, du bas
/// vers le haut) ou une source seule.
#[derive(Clone, Debug)]
pub struct View {
    pub source: Source,
    pub items: Option<Vec<It>>,
    /// Taille de la source (scène privée d'une source seule).
    pub size: (u32, u32),
}

/// Élément de la transition (`struct move_item`).
#[derive(Clone, Debug)]
pub struct MoveItem {
    pub a: Option<It>,
    pub b: Option<It>,
    pub easing: i64,
    pub easing_function: i64,
    pub zoom: f32,
    pub position: i64,
    pub transition_name: Option<String>,
    pub transition_scale: i64,
    pub curve: f32,
    pub move_scene: bool,
    pub start_percentage: i32,
    pub end_percentage: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    /// Rognage du cadre gardé d'une image à l'autre (`bounds_crop_a`,
    /// `bounds_crop_b`).
    pub bounds_crop_a: Crop,
    pub bounds_crop_b: Crop,
    /// Filtres de Move nommés par les filtres de surcharge, à lancer au
    /// départ (`sceneitem_start_move`) : scène de l'élément, sa source,
    /// nom du filtre.
    pub start_moves: Vec<(Option<String>, String, String)>,
}

impl MoveItem {
    fn new() -> Self {
        Self {
            a: None,
            b: None,
            easing: 0,
            easing_function: 0,
            zoom: 0.0,
            position: 0,
            transition_name: None,
            transition_scale: 0,
            curve: 0.0,
            move_scene: false,
            start_percentage: 0,
            end_percentage: 100,
            flip_h: false,
            flip_v: false,
            bounds_crop_a: Crop::default(),
            bounds_crop_b: Crop::default(),
            start_moves: Vec::new(),
        }
    }
    fn matched(&self) -> bool {
        (self.a.is_some() && self.b.is_some()) || self.move_scene
    }
}

/// Éléments de la transition et leurs deux ordres de dessin.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub items: Vec<MoveItem>,
    pub order_a: Vec<usize>,
    pub order_b: Vec<usize>,
}

/// Accès à la collection : sources (copies privées d'abord) et éléments
/// des scènes imbriquées.
pub struct Ctx<'a> {
    pub l: &'a Loaded,
    pub over: Option<&'a std::collections::HashMap<String, Source>>,
}

impl Ctx<'_> {
    pub fn source(&self, uuid: &str) -> Option<&Source> {
        self.over.and_then(|m| m.get(uuid)).or_else(|| self.l.source(uuid))
    }

    /// Éléments d'une scène ou d'un groupe, du bas vers le haut.
    pub fn items_of(&self, scene: &Source) -> Option<Vec<It>> {
        let (s, sc) = self.l.scenes.iter().find(|(s, _)| s.uuid == scene.uuid)?;
        Some(self.items_in(s, sc))
    }

    /// Éléments de `sc` (scène `s`, ou sa copie privée).
    pub fn items_in(&self, s: &Source, sc: &obs_scene::Scene) -> Vec<It> {
        let canvas = sc.canvas(self.l.base);
        sc.items
            .iter()
            .enumerate()
            .filter_map(|(order, item)| {
                let source = self.source(&item.source_uuid)?.clone();
                Some(It { item: item.clone(), source, scene: Some(s.clone()), canvas, order })
            })
            .collect()
    }
}

/// Élément de la scène privée d'une source seule (`obs_scene_add` dans
/// une scène de la taille de la source) : en haut à gauche, échelle 1.
pub fn private_item(source: &Source, size: (u32, u32)) -> It {
    let canvas = Canvas::new(size.0.max(1), size.1.max(1));
    let mut item = SceneItem::from_data(&Data::new(), canvas, obs_scene::item::ItemKind::default());
    item.source_uuid = source.uuid.clone();
    item.name = source.name.clone();
    item.visible = true;
    item.scale_ref = Vec2::new(canvas.width as f32, canvas.height as f32);
    item.scale = Vec2::new(1.0, 1.0);
    item.align = Alignment::TOP_LEFT;
    item.pos = obs_scene::item::pos_from_absolute(Vec2::new(0.0, 0.0), canvas);
    let kind =
        obs_scene::item::ItemKind { is_scene: source.id == "scene", is_group: source.id == "group", in_group: false };
    item.is_scene = kind.is_scene;
    item.is_group = kind.is_group;
    It { item, source: source.clone(), scene: None, canvas, order: 0 }
}

/// Réglages du filtre de surcharge d'un élément
/// (`get_override_filter_settings`) : le premier filtre actif de la scène
/// qui vise la source de l'élément, sinon le premier de la source.
pub fn override_settings(it: &It) -> Option<Data> {
    let is = |f: &&Source| f.enabled && f.id == OVERRIDE_FILTER_ID;
    let with_defaults = |f: &Source| {
        let mut s = f.settings.clone();
        override_defaults(&mut s);
        s
    };
    if let Some(scene) = &it.scene
        && let Some(f) = scene.filters.iter().filter(is).find(|f| {
            let sn = f.settings.get_string("source");
            !sn.is_empty() && sn == it.source.name
        })
    {
        return Some(with_defaults(f));
    }
    it.source.filters.iter().find(is).map(with_defaults)
}

fn clone_target(s: &Source, settings_of: &Source) -> Option<String> {
    match s.id.as_str() {
        "source-clone" => Some(settings_of.settings.get_string("clone").to_owned()),
        "streamfx-source-mirror" => Some(settings_of.settings.get_string("Source.Mirror.Source").to_owned()),
        _ => None,
    }
}

fn is_number_match(c: u8) -> bool {
    c.is_ascii_digit() || matches!(c, b'(' | b')' | b' ' | b'.' | b',')
}

struct Planner<'a> {
    cx: &'a Ctx<'a>,
    st: &'a Settings,
    items: Vec<MoveItem>,
    items_a: Vec<usize>,
    items_b: Vec<usize>,
}

const MATCH_FUNCTIONS: usize = 8;

impl Planner<'_> {
    fn new_item(&mut self) -> usize {
        self.items.push(MoveItem::new());
        self.items.len() - 1
    }

    /// Candidats : les éléments de A pas encore appariés.
    fn candidates(&self) -> Vec<(usize, usize)> {
        self.items_a.iter().enumerate().map(|(pos, &i)| (pos, i)).filter(|&(_, i)| self.items[i].b.is_none()).collect()
    }

    fn match_fn(&mut self, f: usize, it: &It) -> Option<(usize, usize)> {
        match f {
            0 => self.by_override(it),
            1 => self.by_name(it),
            2 => self.clone_match(it),
            3 => self.name_part(it),
            4 => self.by_type_and_settings(it),
            5 => self.scene_same(it),
            6 => self.nested(it),
            _ => self.scene_match(it),
        }
    }

    fn find(&mut self, it: &It) -> Option<(usize, usize)> {
        (0..MATCH_FUNCTIONS).find_map(|f| self.match_fn(f, it))
    }

    /// `match_item_by_override`
    fn by_override(&self, it: &It) -> Option<(usize, usize)> {
        let name_b = &it.source.name;
        let override_b = override_settings(it).map(|s| s.get_string("match_source").to_owned());
        for (pos, i) in self.candidates() {
            let Some(a) = &self.items[i].a else { continue };
            let name_a = &a.source.name;
            if !name_a.is_empty() && override_b.as_deref() == Some(name_a.as_str()) {
                return Some((i, pos));
            }
            if name_b.is_empty() {
                continue;
            }
            if let Some(s) = override_settings(a)
                && s.get_string("match_source") == name_b
            {
                return Some((i, pos));
            }
        }
        None
    }

    /// `match_item_by_name`
    fn by_name(&self, it: &It) -> Option<(usize, usize)> {
        if it.source.name.is_empty() {
            return None;
        }
        self.candidates().into_iter().find_map(|(pos, i)| {
            let a = self.items[i].a.as_ref()?;
            (a.source.uuid == it.source.uuid || a.source.name == it.source.name).then_some((i, pos))
        })
    }

    /// `match_item_by_type_and_settings`
    fn by_type_and_settings(&self, it: &It) -> Option<(usize, usize)> {
        if it.is_scene() || it.is_group() {
            return None;
        }
        let json = it.source.settings.to_json();
        self.candidates().into_iter().find_map(|(pos, i)| {
            let a = self.items[i].a.as_ref()?;
            (a.source.id == it.source.id && a.source.settings.to_json() == json).then_some((i, pos))
        })
    }

    /// `match_item_clone` (le C lit aussi les réglages de A pour un miroir
    /// StreamFX en B).
    fn clone_match(&self, it: &It) -> Option<(usize, usize)> {
        let name_b = &it.source.name;
        if name_b.is_empty() {
            return None;
        }
        self.candidates().into_iter().find_map(|(pos, i)| {
            let a = self.items[i].a.as_ref()?;
            let name_a = &a.source.name;
            if name_a.is_empty() {
                return None;
            }
            let clone_a = clone_target(&a.source, &a.source);
            let clone_b = match it.source.id.as_str() {
                "streamfx-source-mirror" => clone_target(&it.source, &a.source),
                _ => clone_target(&it.source, &it.source),
            };
            let m = matches!((&clone_a, &clone_b), (Some(x), Some(y)) if x == y)
                || clone_a.as_ref() == Some(name_b)
                || clone_b.as_ref() == Some(name_a);
            m.then_some((i, pos))
        })
    }

    /// `match_item_name_part`
    fn name_part(&self, it: &It) -> Option<(usize, usize)> {
        let st = self.st;
        if !st.last_word_match && !st.number_match && !st.part_match {
            return None;
        }
        let name_b = it.source.name.as_bytes();
        if name_b.is_empty() {
            return None;
        }
        for (pos, i) in self.candidates() {
            let Some(a) = &self.items[i].a else { continue };
            let name_a = a.source.name.as_bytes();
            let (mut len_a, mut len_b) = (name_a.len(), name_b.len());
            if len_a == 0 || len_b == 0 {
                continue;
            }
            let found = if len_a > len_b {
                if st.last_word_match
                    && let Some(sp) = name_b.iter().rposition(|&c| c == b' ')
                    && sp > 0
                {
                    len_b = sp;
                }
                while len_b > 0 && st.number_match && is_number_match(name_b[len_b - 1]) {
                    len_b -= 1;
                }
                if len_b > 0 && st.part_match {
                    (0..=len_a - len_b).any(|p| name_a[p..p + len_b] == name_b[..len_b])
                } else {
                    len_b > 0 && name_a[..len_b] == name_b[..len_b]
                }
            } else {
                if st.last_word_match
                    && let Some(sp) = name_a.iter().rposition(|&c| c == b' ')
                    && sp > 0
                {
                    len_a = sp;
                }
                while len_a > 0 && st.number_match && is_number_match(name_a[len_a - 1]) {
                    len_a -= 1;
                }
                if len_a > 0 && st.part_match {
                    (0..=len_b - len_a).any(|p| name_a[..len_a] == name_b[p..p + len_a])
                } else {
                    len_a > 0 && name_a[..len_a] == name_b[..len_a]
                }
            };
            if found {
                return Some((i, pos));
            }
        }
        None
    }

    /// `scene_find_source` : élément de cette source par son nom, sinon un
    /// clone visible de cette source.
    fn scene_find_source(&self, scene: &[It], name: &str) -> Option<It> {
        if let Some(it) = scene.iter().find(|it| it.source.name == name) {
            return Some(it.clone());
        }
        scene
            .iter()
            .filter(|it| it.item.visible)
            .find(|it| clone_target(&it.source, &it.source).as_deref() == Some(name))
            .cloned()
    }

    /// `match_item_nested_all_match` / `match_item_nested_any_match` :
    /// chaque (ou un) élément visible de `scene` a son pendant dans
    /// `other`.
    fn nested_check(&self, scene: &[It], other: &Source, all: bool) -> bool {
        let Some(other_items) = self.cx.items_of(other) else { return !all };
        for it in scene.iter().filter(|it| it.item.visible) {
            let mut found = self.scene_find_source(&other_items, &it.source.name);
            if found.is_none()
                && let Some(n) = clone_target(&it.source, &it.source)
            {
                found = self.scene_find_source(&other_items, &n);
            }
            if all && found.is_none() {
                return false;
            }
            if !all && found.is_some_and(|f| f.item.visible) {
                return true;
            }
        }
        all
    }

    /// `match_item_scene_same`
    fn scene_same(&mut self, it: &It) -> Option<(usize, usize)> {
        if !self.st.nested_scenes || !(it.is_scene() || it.is_group()) {
            return None;
        }
        let scene = self.cx.items_of(&it.source)?;
        for (pos, i) in self.candidates() {
            if self.items[i].move_scene {
                continue;
            }
            let Some(a) = self.items[i].a.clone() else { continue };
            if !(a.is_scene() || a.is_group()) {
                continue;
            }
            let check = self.cx.items_of(&a.source).unwrap_or_default();
            let mut matched = self.nested_check(&scene, &a.source, true);
            if matched {
                matched = self.nested_check(&check, &it.source, true);
            }
            if matched {
                self.items[i].move_scene = true;
                return Some((i, pos));
            }
        }
        None
    }

    /// `match_item_nested_match` : un élément visible de `scene` montre
    /// `check` (même source ou même nom) ; garde le retournement s'il est
    /// lui aussi retourné.
    fn nested_in(&self, scene: &Source, check: &Source, flips: (bool, bool)) -> Option<(bool, bool)> {
        let items = self.cx.items_of(scene)?;
        items.iter().filter(|it| it.item.visible).find_map(|it| {
            let same = it.source.uuid == check.uuid
                || (!check.name.is_empty() && !it.source.name.is_empty() && check.name == it.source.name);
            same.then(|| {
                let s = it.scale();
                (flips.0 && s.x < 0.0, flips.1 && s.y < 0.0)
            })
        })
    }

    /// `match_item_nested`
    fn nested(&mut self, it: &It) -> Option<(usize, usize)> {
        if !self.st.nested_scenes {
            return None;
        }
        for (pos, i) in self.candidates() {
            if self.items[i].move_scene {
                continue;
            }
            let Some(a) = self.items[i].a.clone() else { continue };
            let mut hit = None;
            if it.is_scene() || it.is_group() {
                let s = a.scale();
                hit = self.nested_in(&it.source, &a.source, (s.x < 0.0, s.y < 0.0));
            }
            if hit.is_none() && (a.is_scene() || a.is_group()) {
                let s = it.scale();
                hit = self.nested_in(&a.source, &it.source, (s.x < 0.0, s.y < 0.0));
            }
            if let Some((fh, fv)) = hit {
                let m = &mut self.items[i];
                m.move_scene = true;
                m.flip_h = fh;
                m.flip_v = fv;
                return Some((i, pos));
            }
        }
        None
    }

    /// `match_item_scene_match`
    fn scene_match(&mut self, it: &It) -> Option<(usize, usize)> {
        if !self.st.nested_scenes || !(it.is_scene() || it.is_group()) {
            return None;
        }
        let scene = self.cx.items_of(&it.source)?;
        for (pos, i) in self.candidates() {
            if self.items[i].move_scene {
                continue;
            }
            let Some(a) = self.items[i].a.clone() else { continue };
            if !(a.is_scene() || a.is_group()) {
                continue;
            }
            let check = self.cx.items_of(&a.source).unwrap_or_default();
            let matched = self.nested_check(&scene, &a.source, false) || self.nested_check(&check, &it.source, false);
            if matched {
                self.items[i].move_scene = true;
                return Some((i, pos));
            }
        }
        None
    }

    fn insert_sorted_b(&mut self, idx: usize) {
        let order = self.items[idx].b.as_ref().map_or(0, |b| b.order);
        let mut insert = 0;
        while insert < self.items_b.len() && order > self.items[self.items_b[insert]].b.as_ref().map_or(0, |b| b.order)
        {
            insert += 1;
        }
        self.items_b.insert(insert, idx);
    }
}

/// `move_start_init` : éléments appariés et ordres de dessin, réglages de
/// chaque élément (ceux de la transition, puis ceux des filtres de
/// surcharge). `flips` : retournement de la scène (Move imbriqué).
pub fn plan(cx: &Ctx, st: &Settings, a: Option<&View>, b: Option<&View>, flips: (bool, bool)) -> Plan {
    let mut p = Planner { cx, st, items: Vec::new(), items_a: Vec::new(), items_b: Vec::new() };
    let mut matched_items = 0u32;
    let (mut matched_scene_a, mut matched_scene_b) = (false, false);
    // Élément de la scène privée d'une source seule, que le
    // retournement modifie.
    let mut scene_flip: Option<(usize, bool)> = None;

    let a_uuid = a.map(|v| v.source.uuid.clone());
    let b_uuid = b.map(|v| v.source.uuid.clone());

    match a {
        Some(View { items: Some(items), .. }) => {
            for it in items.iter().filter(|it| it.item.visible) {
                let i = p.new_item();
                p.items_a.push(i);
                p.items[i].move_scene = b_uuid.as_deref() == Some(it.source.uuid.as_str());
                if p.items[i].move_scene {
                    matched_scene_b = true;
                }
                p.items[i].a = Some(it.clone());
            }
        }
        Some(v) => {
            let i = p.new_item();
            p.items_a.push(i);
            p.items[i].a = Some(private_item(&v.source, v.size));
            scene_flip = Some((i, false));
        }
        None => {}
    }

    match b {
        Some(View { items: Some(all), .. }) => {
            let mut items: Vec<It> = all.iter().filter(|it| it.item.visible).cloned().collect();
            for k in (0..items.len()).rev() {
                if a_uuid.as_deref() != Some(items[k].source.uuid.as_str()) {
                    continue;
                }
                let it = items[k].clone();
                let found = p.find(&it).map(|(i, _)| i);
                let i = match found {
                    Some(i) if p.items[i].move_scene => {
                        p.items_a.retain(|&x| x != i);
                        p.new_item()
                    }
                    Some(i) => {
                        matched_items += 1;
                        i
                    }
                    None => p.new_item(),
                };
                p.items[i].move_scene = true;
                matched_scene_a = true;
                items.remove(k);
                p.items[i].b = Some(it);
                p.items_b.insert(0, i);
            }
            if !matched_scene_a {
                for f in 0..MATCH_FUNCTIONS {
                    for k in (0..items.len()).rev() {
                        let it = items[k].clone();
                        if let Some((i, _)) = p.match_fn(f, &it) {
                            matched_items += 1;
                            items.remove(k);
                            p.items[i].b = Some(it);
                        }
                    }
                }
            }
            for it in items.into_iter().rev() {
                let i = p.new_item();
                p.items[i].b = Some(it);
                p.insert_sorted_b(i);
            }
            // Éléments appariés dans l'ordre de B.
            for k in 0..p.items_a.len() {
                let i = p.items_a[k];
                if p.items[i].b.is_some() {
                    p.insert_sorted_b(i);
                }
            }
            // Éléments de B seuls glissés dans l'ordre de A.
            let mut item_pos = 0;
            for k in 0..p.items_b.len() {
                let i = p.items_b[k];
                if p.items[i].b.is_some() && p.items[i].a.is_none() {
                    p.items_a.insert(item_pos, i);
                    item_pos += 1;
                } else if let Some(j) = (item_pos..p.items_a.len()).find(|&j| p.items_a[j] == i) {
                    item_pos = j + 1;
                }
            }
        }
        Some(v) => {
            let it = private_item(&v.source, v.size);
            let i = match p.find(&it) {
                Some((i, _)) => {
                    matched_items += 1;
                    i
                }
                None => {
                    // `item_pos` vaut encore 0 ici.
                    let i = p.new_item();
                    p.items_a.insert(0, i);
                    i
                }
            };
            scene_flip = Some((i, true));
            p.items[i].b = Some(it);
            p.items_b.push(i);
        }
        None => {}
    }

    // Seule une scène appariée.
    if matched_items == 0 && (matched_scene_a || matched_scene_b) {
        let items = &p.items;
        p.items_a
            .retain(|&i| !((matched_scene_a && items[i].a.is_some()) || (matched_scene_b && items[i].b.is_some())));
        if matched_scene_b {
            p.items_b.clear();
        }
    }
    // Éléments de A seuls glissés dans l'ordre de B.
    let mut item_pos = 0;
    for k in 0..p.items_a.len() {
        let i = p.items_a[k];
        if p.items[i].a.is_some() && p.items[i].b.is_none() {
            p.items_b.insert(item_pos, i);
            item_pos += 1;
        } else if let Some(j) = (item_pos..p.items_b.len()).find(|&j| p.items_b[j] == i) {
            item_pos = j + 1;
        }
    }

    if (flips.0 || flips.1)
        && let Some((i, is_b)) = scene_flip
    {
        let m = &mut p.items[i];
        let bt = if is_b { m.a.as_ref() } else { m.b.as_ref() }.map_or(BoundsType::None, |o| o.item.bounds_type);
        let it = if is_b { m.b.as_mut() } else { m.a.as_mut() };
        if let Some(it) = it {
            flip_private(it, bt, flips);
        }
    }

    for k in 0..p.items_a.len() {
        let i = p.items_a[k];
        apply_settings(&mut p.items[i], st);
    }
    Plan { items: p.items, order_a: p.items_a, order_b: p.items_b }
}

/// Retournement de l'élément de la scène privée (`scene_flip_sceneitem`).
fn flip_private(it: &mut It, bt: BoundsType, flips: (bool, bool)) {
    it.item.bounds_type = bt;
    let (sw, sh) = (it.canvas.width as f32, it.canvas.height as f32);
    let c = it.item.crop;
    let crop_cx = (c.left + c.right) as f32;
    let width = if crop_cx > sw { 2.0 } else { sw - crop_cx };
    let crop_cy = (c.top + c.bottom) as f32;
    let height = if crop_cy > sh { 2.0 } else { sh - crop_cy };
    let mut scale = it.scale();
    let mut pos = it.pos();
    if flips.0 {
        if bt == BoundsType::None {
            pos.x += width * scale.x;
        }
        scale.x *= -1.0;
    }
    if flips.1 {
        if bt == BoundsType::None {
            pos.y += height * scale.y;
        }
        scale.y *= -1.0;
    }
    it.item.scale = scale;
    it.item.pos = obs_scene::item::pos_from_absolute(pos, it.canvas);
    it.item.bounds = obs_scene::item::size_from_absolute(Vec2::new(width, height), it.canvas);
}

/// Réglages d'un élément : ceux de la transition selon son rôle, puis
/// ceux des filtres de surcharge de A et de B.
fn apply_settings(item: &mut MoveItem, st: &Settings) {
    if item.matched() {
        item.easing = st.easing_move;
        item.easing_function = st.easing_function_move;
        item.transition_scale = st.transition_move_scale;
        item.curve = st.curve_move;
    } else if item.b.is_some() {
        item.easing = st.easing_in;
        item.easing_function = st.easing_function_in;
        item.position = st.position_in;
        item.zoom = st.zoom_in;
        item.curve = st.curve_in;
    } else if item.a.is_some() {
        item.easing = st.easing_out;
        item.easing_function = st.easing_function_out;
        item.position = st.position_out;
        item.zoom = st.zoom_out;
        item.curve = st.curve_out;
    }
    let sa = item.a.as_ref().and_then(override_settings);
    let sb = item.b.as_ref().and_then(override_settings);
    let start_move = |item: &mut MoveItem, b: bool, name: &str| {
        let it = if b { item.b.as_ref() } else { item.a.as_ref() };
        if let Some(it) = it.filter(|_| !name.is_empty()) {
            let start = (it.scene.as_ref().map(|s| s.uuid.clone()), it.source.uuid.clone(), name.to_owned());
            item.start_moves.push(start);
        }
    };
    let set_name = |item: &mut MoveItem, s: &str| {
        if !s.is_empty() {
            item.transition_name = Some(s.to_owned());
        }
    };
    match (&sa, &sb) {
        (Some(a), Some(b)) => {
            let (va, vb) = (a.get_int("easing_match"), b.get_int("easing_match"));
            if va != NO_OVERRIDE && vb != NO_OVERRIDE {
                item.easing = (va & EASE_IN) | (vb & EASE_OUT);
            } else if va != NO_OVERRIDE {
                item.easing = va;
            } else if vb != NO_OVERRIDE {
                item.easing = vb;
            }
            let (va, vb) = (a.get_int("easing_function_match"), b.get_int("easing_function_match"));
            if va != NO_OVERRIDE {
                item.easing_function = va;
            } else if vb != NO_OVERRIDE {
                item.easing_function = vb;
            }
            let (ca, cb) = (a.get_string("transition_match"), b.get_string("transition_match"));
            if !ca.is_empty() {
                item.transition_name = Some(ca.to_owned());
            } else if !cb.is_empty() {
                item.transition_name = Some(cb.to_owned());
            }
            let (va, vb) = (a.get_int("transition_scale_match"), b.get_int("transition_scale_match"));
            if va != NO_OVERRIDE {
                item.transition_scale = va;
            } else if vb != NO_OVERRIDE {
                item.transition_scale = vb;
            }
            if a.get_bool("curve_override_match") {
                item.curve = a.get_double("curve_match") as f32;
            } else if b.get_bool("curve_override_match") {
                item.curve = b.get_double("curve_match") as f32;
            }
            let (va, vb) = (a.get_int("start_delay_match_from"), b.get_int("start_delay_match_to"));
            if va != NO_OVERRIDE && vb != NO_OVERRIDE {
                item.start_percentage = ((va + vb) as i32) >> 1;
            } else if va != NO_OVERRIDE {
                item.start_percentage = va as i32;
            } else if vb != NO_OVERRIDE {
                item.start_percentage = vb as i32;
            }
            let (va, vb) = (a.get_int("end_delay_match_from"), b.get_int("end_delay_match_to"));
            if va != NO_OVERRIDE && vb != NO_OVERRIDE {
                item.end_percentage = 100 - (((va + vb) as i32) >> 1);
            } else if va != NO_OVERRIDE {
                item.end_percentage = 100 - va as i32;
            } else if vb != NO_OVERRIDE {
                item.end_percentage = 100 - vb as i32;
            }
            start_move(item, false, a.get_string("start_move_match_from"));
            start_move(item, true, b.get_string("start_move_match_to"));
        }
        (Some(s), None) | (None, Some(s)) => {
            // Réglages de A (côté sortie) ou de B (côté entrée).
            let side_a = sa.is_some();
            let dir = if side_a { "out" } else { "in" };
            let matched = item.matched();
            let pick = |m: &str, o: &str| if matched { m.to_owned() } else { o.to_owned() };
            let v = s.get_int(&pick("easing_match", &format!("easing_{dir}")));
            if v != NO_OVERRIDE {
                item.easing = v;
            }
            let v = s.get_int(&pick("easing_function_match", &format!("easing_function_{dir}")));
            if v != NO_OVERRIDE {
                item.easing_function = v;
            }
            match s.get_int(&format!("zoom_{dir}")) {
                ZOOM_NO => item.zoom = 1.0,
                ZOOM_YES => item.zoom = 0.0,
                _ => {}
            }
            let v = s.get_int(&format!("position_{dir}"));
            if v != NO_OVERRIDE {
                item.position = v;
            }
            let v = s.get_int("transition_scale_match");
            if v != NO_OVERRIDE {
                item.transition_scale = v;
            }
            let lone = if side_a { item.a.is_some() && item.b.is_none() } else { item.a.is_none() && item.b.is_some() };
            if !item.move_scene && lone {
                set_name(item, s.get_string(&format!("transition_{dir}")));
            }
            if matched {
                set_name(item, s.get_string("transition_match"));
            }
            if matched && s.get_bool("curve_override_match") {
                item.curve = s.get_double("curve_match") as f32;
            } else if !item.move_scene && lone && s.get_bool(&format!("curve_override_{dir}")) {
                item.curve = s.get_double(&format!("curve_{dir}")) as f32;
            }
            let side = if side_a { "from" } else { "to" };
            let v = s.get_int(&pick(&format!("start_delay_match_{side}"), &format!("start_delay_{dir}")));
            if v != NO_OVERRIDE {
                item.start_percentage = v as i32;
            }
            let v = s.get_int(&pick(&format!("end_delay_match_{side}"), &format!("end_delay_{dir}")));
            if v != NO_OVERRIDE {
                item.end_percentage = 100 - v as i32;
            }
            // Côté entrée sans appariement : le plugin lit le réglage dans
            // ceux de A, absents, et ne lance rien.
            if side_a || matched {
                let name = s.get_string(&pick(&format!("start_move_match_{side}"), &format!("start_move_match_{dir}")));
                start_move(item, !side_a, name);
            }
        }
        (None, None) => {}
    }
    let lone_in = !item.move_scene && item.a.is_none() && item.b.is_some();
    let lone_out = !item.move_scene && item.a.is_some() && item.b.is_none();
    if item.transition_name.is_none() && lone_in && !st.transition_in.is_empty() {
        item.transition_name = Some(st.transition_in.clone());
    }
    if item.transition_name.is_none() && lone_out && !st.transition_out.is_empty() {
        item.transition_name = Some(st.transition_out.clone());
    }
    if item.transition_name.is_none() && item.matched() && !st.transition_move.is_empty() {
        item.transition_name = Some(st.transition_move.clone());
    }
}

// ------------------------------------------------------------ géométrie

/// `add_alignment` du plugin (moitié en flottant).
fn add_alignment(v: &mut Vec2, align: u32, cx: i32, cy: i32) {
    if align & RIGHT != 0 {
        v.x += cx as f32;
    } else if align & LEFT == 0 {
        v.x += cx as f32 / 2.0;
    }
    if align & BOTTOM != 0 {
        v.y += cy as f32;
    } else if align & TOP == 0 {
        v.y += cy as f32 / 2.0;
    }
}

/// `add_move_alignment`
fn add_move_alignment(v: &mut Vec2, align_a: u32, align_b: u32, t: f32, cx: i32, cy: i32) {
    let (cx, cy) = (cx as f32, cy as f32);
    if align_a & RIGHT != 0 {
        v.x += cx * (1.0 - t);
    } else if align_a & LEFT == 0 {
        v.x += cx / 2.0 * (1.0 - t);
    }
    if align_a & BOTTOM != 0 {
        v.y += cy * (1.0 - t);
    } else if align_a & TOP == 0 {
        v.y += cy / 2.0 * (1.0 - t);
    }
    if align_b & RIGHT != 0 {
        v.x += cx * t;
    } else if align_b & LEFT == 0 {
        v.x += cx / 2.0 * t;
    }
    if align_b & BOTTOM != 0 {
        v.y += cy * t;
    } else if align_b & TOP == 0 {
        v.y += cy / 2.0 * t;
    }
}

fn crop_to_bounds(it: &It, bt: BoundsType) -> bool {
    matches!(bt, BoundsType::ScaleOuter | BoundsType::ScaleToHeight | BoundsType::ScaleToWidth)
        && it.item.crop_to_bounds
}

/// `calculate_bounds_data` du plugin.
fn calculate_bounds_data(it: &It, origin: &mut Vec2, scale: &mut Vec2, cx: &mut i32, cy: &mut i32, bounds: Vec2) {
    let mut width = *cx as f32 * scale.x.abs();
    let mut height = *cy as f32 * scale.y.abs();
    let item_aspect = width / height;
    let bounds_aspect = bounds.x / bounds.y;
    let mut bt = it.item.bounds_type;
    if bt == BoundsType::MaxOnly && (width > bounds.x || height > bounds.y) {
        bt = BoundsType::ScaleInner;
    }
    match bt {
        BoundsType::ScaleInner | BoundsType::ScaleOuter => {
            let mut use_width = bounds_aspect < item_aspect;
            if bt == BoundsType::ScaleOuter {
                use_width = !use_width;
            }
            let mul = if use_width { bounds.x / width } else { bounds.y / height };
            *scale = Vec2::new(scale.x * mul, scale.y * mul);
        }
        BoundsType::ScaleToWidth => {
            let mul = bounds.x / width;
            *scale = Vec2::new(scale.x * mul, scale.y * mul);
        }
        BoundsType::ScaleToHeight => {
            let mul = bounds.y / height;
            *scale = Vec2::new(scale.x * mul, scale.y * mul);
        }
        BoundsType::Stretch => {
            scale.x = (bounds.x / *cx as f32).copysign(scale.x);
            scale.y = (bounds.y / *cy as f32).copysign(scale.y);
        }
        _ => {}
    }
    width = *cx as f32 * scale.x;
    height = *cy as f32 * scale.y;
    let width_diff = bounds.x - width;
    let height_diff = bounds.y - height;
    *cx = bounds.x as u32 as i32;
    *cy = bounds.y as u32 as i32;
    add_alignment(origin, it.bounds_align(), -width_diff.round() as i32, -height_diff.round() as i32);
    if crop_to_bounds(it, bt) && (width_diff < -0.1 || height_diff < -0.1) {
        let crop_width = width_diff < -0.1;
        let crop_flipped = if crop_width { width < 0.0 } else { height < 0.0 };
        let crop_diff = if crop_width { width_diff } else { height_diff };
        let mut crop_origin = if crop_width { origin.x } else { origin.y };
        let mask = if crop_width { LEFT | RIGHT } else { TOP | BOTTOM };
        let crop_align = it.bounds_align() & mask;
        if crop_flipped {
            if crop_align == 0 {
                crop_origin *= 2.0;
            } else if crop_align & (TOP | LEFT) != 0 {
                crop_origin -= crop_diff;
            }
        } else {
            crop_origin = 0.0;
        }
        if crop_width {
            origin.x = crop_origin;
        } else {
            origin.y = crop_origin;
        }
    }
    origin.x += if width < 0.0 { width } else { 0.0 };
    origin.y += if height < 0.0 { height } else { 0.0 };
}

/// `calculate_move_bounds_data`
#[allow(clippy::too_many_arguments)]
fn calculate_move_bounds_data(
    a: &It,
    b: &It,
    t: f32,
    origin: &mut Vec2,
    scale: &mut Vec2,
    cx: &mut i32,
    cy: &mut i32,
    bounds: Vec2,
) {
    let (mut oa, mut ob) = (*origin, *origin);
    let (mut sa, mut sb) = (*scale, *scale);
    let (mut cxa, mut cxb, mut cya, mut cyb) = (*cx, *cx, *cy, *cy);
    calculate_bounds_data(a, &mut oa, &mut sa, &mut cxa, &mut cya, bounds);
    calculate_bounds_data(b, &mut ob, &mut sb, &mut cxb, &mut cyb, bounds);
    *origin = Vec2::new(oa.x * (1.0 - t) + ob.x * t, oa.y * (1.0 - t) + ob.y * t);
    *scale = Vec2::new(sa.x * (1.0 - t) + sb.x * t, sa.y * (1.0 - t) + sb.y * t);
    *cx = (cxa as f32 * (1.0 - t) + cxb as f32 * t).round() as i32;
    *cy = (cya as f32 * (1.0 - t) + cyb as f32 * t).round() as i32;
}

/// `item_texture_enabled`
fn item_texture_enabled(it: &It) -> bool {
    let c = it.item.crop;
    (c.left | c.right | c.top | c.bottom) != 0
        || (it.is_scene() && !it.item.is_group)
        || it.item.scale_filter != ScaleFilter::Disable
        || it.item.blend_type != BlendType::Normal
        || it.item.blend_method == BlendMethod::SrgbOff
        || crop_to_bounds(it, it.item.bounds_type)
}

fn pos_add_center(pos: &mut Vec2, alignment: u32, cx: u32, cy: u32) {
    if alignment & LEFT != 0 {
        pos.x -= cx as f32 / 2.0;
    } else if alignment & RIGHT != 0 {
        pos.x += cx as f32 / 2.0;
    }
    if alignment & TOP != 0 {
        pos.y -= cy as f32 / 2.0;
    } else if alignment & BOTTOM != 0 {
        pos.y += cy as f32 / 2.0;
    }
}

fn pos_subtract_center(pos: &mut Vec2, alignment: u32, cx: i32, cy: i32) {
    if alignment & LEFT != 0 {
        pos.x += cx as f32 / 2.0;
    } else if alignment & RIGHT != 0 {
        pos.x -= cx as f32 / 2.0;
    }
    if alignment & TOP != 0 {
        pos.y += cy as f32 / 2.0;
    } else if alignment & BOTTOM != 0 {
        pos.y -= cy as f32 / 2.0;
    }
}

/// `rot_diff`
pub fn rot_diff(a: f32, b: f32) -> f32 {
    let mut d = b - a;
    while d < -180.0 {
        d += 360.0;
    }
    while d > 180.0 {
        d -= 360.0;
    }
    d
}

/// `calc_edge_position`
#[allow(clippy::too_many_arguments)]
fn calc_edge_position(
    pos: &mut Vec2,
    position: i64,
    cw: u32,
    ch: u32,
    alignment: u32,
    cx: i32,
    cy: i32,
    zoom: f32,
    rot: f32,
) {
    let rot = rot_diff(rot, 0.0);
    let (cwf, chf) = (cw as f32, ch as f32);
    let mut adx = 0.0f32;
    let mut ady = 0.0f32;
    if alignment & LEFT != 0 {
        adx = -(cx as f32) / 2.0;
    } else if alignment & RIGHT != 0 {
        adx = cx as f32 / 2.0;
    }
    if alignment & TOP != 0 {
        ady = -(cy as f32) / 2.0;
    } else if alignment & BOTTOM != 0 {
        ady = cy as f32 / 2.0;
    }
    let mut cx_rot = (cx as f32).abs();
    let mut cy_rot = (cy as f32).abs();
    if rot != 0.0 {
        let rad = rot * std::f32::consts::PI / 180.0;
        let (sin_rot, cos_rot) = rad.sin_cos();
        cx_rot = (cx as f32 * cos_rot).abs() + (cy as f32 * sin_rot).abs();
        cy_rot = (cx as f32 * sin_rot).abs() + (cy as f32 * cos_rot).abs();
        let ax = adx * cos_rot + ady * sin_rot;
        let ay = adx * sin_rot + ady * cos_rot;
        adx = ax;
        ady = ay;
    }
    let mut cx2 = cx_rot / 2.0;
    let mut cy2 = cy_rot / 2.0;
    if zoom != 1.0 {
        cx2 *= zoom;
        cy2 *= zoom;
    }
    if position - POS_EDGE == 0 {
        pos.x += adx;
        pos.y += ady;
        let diff_x = pos.x - cwf / 2.0;
        let mut diff_y = pos.y - chf / 2.0;
        let factor_x = diff_x.abs() / (cwf / 2.0);
        let factor_y = diff_y.abs() / (chf / 2.0);
        if diff_x == 0.0 && diff_y == 0.0 {
            diff_y = 1.0;
        }
        if factor_x > factor_y {
            if diff_x < 0.0 {
                let move_x = -(pos.x + cx2);
                let move_y = diff_y * (diff_x + move_x) / diff_x;
                *pos = Vec2::new(-cx2, chf / 2.0 + move_y);
            } else {
                let move_x = (cwf - pos.x) + cx2;
                let move_y = diff_y * (diff_x + move_x) / diff_x;
                *pos = Vec2::new(cwf + cx2, chf / 2.0 + move_y);
            }
        } else if diff_y < 0.0 {
            let move_y = -(pos.y + cy2);
            let move_x = diff_x * (diff_y + move_y) / diff_y;
            *pos = Vec2::new(cwf / 2.0 + move_x, -cy2);
        } else {
            let move_y = (chf - pos.y) + cy2;
            let move_x = diff_x * (diff_y + move_y) / diff_y;
            *pos = Vec2::new(cwf / 2.0 + move_x, chf + cy2);
        }
        pos.x -= adx;
        pos.y -= ady;
        return;
    }
    if zoom != 1.0 {
        adx *= zoom;
        ady *= zoom;
    }
    if position & POS_EDGE != 0 {
        *pos = Vec2::new(0.0, 0.0);
    }
    if position & POS_RIGHT != 0 {
        pos.x = cwf + adx + cx2;
    } else if position & POS_LEFT != 0 {
        pos.x = 0.0 + adx - cx2;
    } else if position & POS_EDGE != 0 {
        pos.x = cwf / 2.0 + adx;
    }
    if position & POS_BOTTOM != 0 {
        pos.y = chf + ady + cy2;
    } else if position & POS_TOP != 0 {
        pos.y = 0.0 + ady - cy2;
    } else if position & POS_EDGE != 0 {
        pos.y = chf / 2.0 + ady;
    }
}

/// `bezier` d'ordre 2 entre trois points.
pub(crate) fn bezier(p: [f32; 3], t: f32) -> f32 {
    let q = 1.0 - t;
    q * (q * p[0] + t * p[1]) + t * (q * p[1] + t * p[2])
}

fn scale_m(x: f32, y: f32) -> Affine2 {
    Affine2 { a: x, d: y, ..Affine2::IDENTITY }
}

fn translate_m(x: f32, y: f32) -> Affine2 {
    Affine2 { tx: x, ty: y, ..Affine2::IDENTITY }
}

fn rotate_m(deg: f32) -> Affine2 {
    let (s, c) = deg.to_radians().sin_cos();
    Affine2 { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
}

fn lerp_m(a: &Affine2, b: &Affine2, t: f32) -> Affine2 {
    let l = |x: f32, y: f32| (1.0 - t) * x + t * y;
    Affine2 { a: l(a.a, b.a), b: l(a.b, b.b), c: l(a.c, b.c), d: l(a.d, b.d), tx: l(a.tx, b.tx), ty: l(a.ty, b.ty) }
}

/// `calculate_bounds_item` : comme celui de libobs, avec l'alignement du
/// plugin ; écrit le rognage du cadre seulement quand il y en a un.
#[allow(clippy::too_many_arguments)]
fn calculate_bounds_item(
    it: &It,
    origin: &mut Vec2,
    scale: &mut Vec2,
    cx: &mut u32,
    cy: &mut u32,
    calc_width: &mut f32,
    calc_height: &mut f32,
    bounds_crop: &mut Crop,
    bt: BoundsType,
) {
    let mut width = *cx as f32 * scale.x.abs();
    let mut height = *cy as f32 * scale.y.abs();
    let item_aspect = width / height;
    let bounds = it.bounds();
    let bounds_aspect = bounds.x / bounds.y;
    let mut bt = bt;
    if bt == BoundsType::MaxOnly && (width > bounds.x || height > bounds.y) {
        bt = BoundsType::ScaleInner;
    }
    match bt {
        BoundsType::ScaleInner | BoundsType::ScaleOuter => {
            let mut use_width = bounds_aspect < item_aspect;
            if bt == BoundsType::ScaleOuter {
                use_width = !use_width;
            }
            let mul = if use_width { bounds.x / width } else { bounds.y / height };
            *scale = Vec2::new(scale.x * mul, scale.y * mul);
        }
        BoundsType::ScaleToWidth => {
            let mul = bounds.x / width;
            *scale = Vec2::new(scale.x * mul, scale.y * mul);
        }
        BoundsType::ScaleToHeight => {
            let mul = bounds.y / height;
            *scale = Vec2::new(scale.x * mul, scale.y * mul);
        }
        BoundsType::Stretch => {
            scale.x = (bounds.x / *cx as f32).copysign(scale.x);
            scale.y = (bounds.y / *cy as f32).copysign(scale.y);
        }
        _ => {}
    }
    width = *cx as f32 * scale.x;
    height = *cy as f32 * scale.y;
    *calc_width = width.abs();
    *calc_height = height.abs();
    let width_diff = bounds.x - *calc_width;
    let height_diff = bounds.y - *calc_height;
    *cx = bounds.x as u32;
    *cy = bounds.y as u32;
    add_alignment(origin, it.bounds_align(), -width_diff as i32, -height_diff as i32);
    if crop_to_bounds(it, bt) && (width_diff < -0.1 || height_diff < -0.1) {
        let crop_width = width_diff < -0.1;
        let crop_flipped = if crop_width { width < 0.0 } else { height < 0.0 };
        let crop_diff = if crop_width { width_diff } else { height_diff };
        let crop_scale = if crop_width { scale.x } else { scale.y };
        let mut crop_origin = if crop_width { origin.x } else { origin.y };
        let mask = if crop_width { LEFT | RIGHT } else { TOP | BOTTOM };
        let crop_align = it.bounds_align() & mask;
        let overdraw = (crop_diff / crop_scale).abs();
        let overdraw_tl = if crop_align & (TOP | LEFT) != 0 {
            0.0
        } else if crop_align & (BOTTOM | RIGHT) != 0 {
            overdraw
        } else {
            overdraw / 2.0
        };
        let overdraw_br = overdraw - overdraw_tl;
        let (crop_br, crop_tl);
        if crop_flipped {
            if crop_align == 0 {
                crop_origin *= 2.0;
            } else if crop_align & (TOP | LEFT) != 0 {
                crop_origin -= crop_diff;
            }
            crop_br = overdraw_tl.round() as i32;
            crop_tl = overdraw_br.round() as i32;
        } else {
            crop_origin = 0.0;
            crop_br = overdraw_br.round() as i32;
            crop_tl = overdraw_tl.round() as i32;
        }
        if crop_width {
            bounds_crop.right = crop_br as u32;
            bounds_crop.left = crop_tl as u32;
            origin.x = crop_origin;
        } else {
            bounds_crop.bottom = crop_br as u32;
            bounds_crop.top = crop_tl as u32;
            origin.y = crop_origin;
        }
    }
    origin.x += if width < 0.0 { width } else { 0.0 };
    origin.y += if height < 0.0 { height } else { 0.0 };
}

/// `move_get_draw_transform` : matrice de l'élément dans sa scène, de
/// taille `size` ; `bounds_crop` est celui de l'image précédente.
fn draw_transform(it: &It, size: (u32, u32), flip_h: bool, flip_v: bool, bounds_crop: &mut Crop) -> Affine2 {
    let (width, height) = size;
    let mut origin = Vec2::new(0.0, 0.0);
    let mut scale = it.scale();
    let crop = it.item.crop;
    let crop_cx = crop.left + crop.right + bounds_crop.left + bounds_crop.right;
    let mut cx = if crop_cx > width { 2 } else { width - crop_cx };
    let crop_cy = crop.top + crop.bottom + bounds_crop.top + bounds_crop.bottom;
    let mut cy = if crop_cy > height { 2 } else { height - crop_cy };
    let bt = it.item.bounds_type;
    let (mut width_diff, mut height_diff) = (0.0f32, 0.0f32);
    if bt != BoundsType::None {
        calculate_bounds_item(
            it,
            &mut origin,
            &mut scale,
            &mut cx,
            &mut cy,
            &mut width_diff,
            &mut height_diff,
            bounds_crop,
            bt,
        );
    } else {
        cx = (cx as f32 * scale.x.abs()) as u32;
        cy = (cy as f32 * scale.y.abs()) as u32;
    }
    let align = it.align();
    add_alignment(&mut origin, align, cx as i32, cy as i32);
    let pos = it.pos();
    if scale.x < 0.0 && flip_h {
        scale.x *= -1.0;
        if bt != BoundsType::None {
            origin.x += width_diff;
        } else if align & RIGHT != 0 {
            origin.x -= cx as f32;
        } else if align & LEFT != 0 {
            origin.x += cx as f32;
        }
    }
    if scale.y < 0.0 && flip_v {
        scale.y *= -1.0;
        if bt != BoundsType::None {
            origin.y += height_diff;
        } else if align & BOTTOM != 0 {
            origin.y -= cy as f32;
        } else if align & TOP == 0 {
            origin.y += cy as f32;
        }
    }
    scale_m(scale.x, scale.y)
        .then(&translate_m(-origin.x, -origin.y))
        .then(&rotate_m(it.item.rot))
        .then(&translate_m(pos.x, pos.y))
}

/// Dessin d'un élément à un instant de la transition.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// L'élément dessiné est celui de B (sinon celui de A).
    pub use_b: bool,
    /// Avancement de l'élément, et sa valeur bornée pour la
    /// sous-transition (`ot`).
    pub t: f32,
    pub ot: f32,
    /// Taille de la source (ou de sa sous-transition).
    pub size: (u32, u32),
    /// Texture intermédiaire : taille et décalage de la source dedans.
    pub texture: Option<((u32, u32), (f32, f32))>,
    pub xf: Affine2,
    pub output_scale: (f32, f32),
    pub scale_filter: ScaleFilter,
    pub blend: BlendType,
    pub srgb: bool,
}

/// `render2_item` sans le dessin : `size_a` / `size_b` sont les tailles
/// des sources de A et de B, `canvas` celle de la transition,
/// `transition` vrai quand l'élément passe par une sous-transition.
pub fn frame(
    item: &mut MoveItem,
    move_t: f32,
    canvas: (u32, u32),
    size_a: Option<(u32, u32)>,
    size_b: Option<(u32, u32)>,
    transition: bool,
) -> Option<Frame> {
    let use_b = match (&item.a, &item.b) {
        (Some(_), Some(_)) => move_t > 0.5,
        (Some(_), None) => false,
        (None, Some(_)) => true,
        (None, None) => return None,
    };
    let scene_item = if use_b { item.b.clone()? } else { item.a.clone()? };
    let (mut width, mut height) = if use_b { size_b? } else { size_a? };
    let move_out = !use_b && item.a.is_some();
    let both = item.a.is_some() && item.b.is_some();

    let mut t;
    if item.start_percentage > 0 || item.end_percentage < 100 {
        t = 0.0;
        if item.start_percentage > item.end_percentage {
            let avg = (item.start_percentage + item.end_percentage) as f32 / 200.0;
            if move_t > avg {
                t = 1.0;
            }
        } else if (move_t as f64 * 100.0) < item.start_percentage as f64 {
            t = 0.0;
        } else if (move_t as f64 * 100.0) > item.end_percentage as f64 {
            t = 1.0;
        } else {
            let duration = item.end_percentage - item.start_percentage;
            t = move_t - item.start_percentage as f32 / 100.0;
            t = t / duration as f32 * 100.0;
            t = get_eased(t, item.easing, item.easing_function);
        }
    } else {
        t = get_eased(move_t, item.easing, item.easing_function);
    }
    let ot = if t > 1.0 {
        1.0
    } else if t <= 0.0 {
        0.0001
    } else {
        t
    };

    if both && transition {
        let (wa, ha) = size_a?;
        let (wb, hb) = size_b?;
        if wa != wb {
            width = ((1.0 - t) * wa as f32 + t * wb as f32).round() as u32;
        }
        if ha != hb {
            height = ((1.0 - t) * ha as f32 + t * hb as f32).round() as u32;
        }
    }
    let size = (width, height);

    let crop = if let (Some(a), Some(b)) = (&item.a, &item.b) {
        let flip_crop = |it: &It| {
            let c = it.item.crop;
            if !(item.flip_h || item.flip_v) {
                return c;
            }
            let s = it.scale();
            let (left, right) = if s.x < 0.0 && item.flip_h { (c.right, c.left) } else { (c.left, c.right) };
            let (top, bottom) = if s.y < 0.0 && item.flip_v { (c.bottom, c.top) } else { (c.top, c.bottom) };
            Crop { left, top, right, bottom }
        };
        let (ca, cb) = (flip_crop(a), flip_crop(b));
        let l = |x: u32, y: u32| ((1.0 - ot) * x as f32 + ot * y as f32).round() as i32 as u32;
        Crop {
            left: l(ca.left, cb.left),
            top: l(ca.top, cb.top),
            right: l(ca.right, cb.right),
            bottom: l(ca.bottom, cb.bottom),
        }
    } else if item.move_scene {
        let c = scene_item.item.crop;
        let f = if item.a.is_some() { 1.0 - ot } else { ot };
        let m = |x: u32| (f * x as f32).round() as i32 as u32;
        Crop { left: m(c.left), top: m(c.top), right: m(c.right), bottom: m(c.bottom) }
    } else {
        scene_item.item.crop
    };
    let crop_cx = crop.left + crop.right;
    let mut cx: i32 = if crop_cx > width { 2 } else { (width - crop_cx) as i32 };
    let crop_cy = crop.top + crop.bottom;
    let mut cy: i32 = if crop_cy > height { 2 } else { (height - crop_cy) as i32 };

    let mut original_scale = scene_item.scale();
    let mut scale;
    if let (Some(a), Some(b)) = (&item.a, &item.b) {
        let (sa, sb) = (a.scale(), b.scale());
        scale = Vec2::new((1.0 - t) * sa.x + t * sb.x, (1.0 - t) * sa.y + t * sb.y);
    } else {
        scale = scene_item.scale();
        if scene_item.item.bounds_type == BoundsType::None {
            if item.move_scene {
                if item.a.is_some() {
                    scale = Vec2::new((1.0 - t) * scale.x + t, (1.0 - t) * scale.y + t);
                } else {
                    scale = Vec2::new((1.0 - t) + t * scale.x, (1.0 - t) + t * scale.y);
                }
            } else if !move_out && item.zoom != 1.0 {
                scale = Vec2::new(
                    (1.0 - t) * scale.x * item.zoom + t * scale.x,
                    (1.0 - t) * scale.y * item.zoom + t * scale.y,
                );
            } else if move_out && item.zoom != 1.0 {
                scale = Vec2::new(
                    (1.0 - t) * scale.x + t * scale.x * item.zoom,
                    (1.0 - t) * scale.y + t * scale.y * item.zoom,
                );
            }
        }
    }
    let tex_w = cx.max(0) as u32;
    let tex_h = cy.max(0) as u32;
    let mut original_cx = cx;
    let mut original_cy = cy;
    let mut origin = Vec2::new(0.0, 0.0);
    let mut origin2 = Vec2::new(0.0, 0.0);
    let (canvas_w, canvas_h) = canvas;
    let bt_a = item.a.as_ref().map_or(BoundsType::None, |a| a.item.bounds_type);
    let bt_b = item.b.as_ref().map_or(BoundsType::None, |b| b.item.bounds_type);

    if scene_item.item.bounds_type != BoundsType::None {
        let mut bounds;
        if let (Some(a), Some(b)) = (&item.a, &item.b) {
            let (ba, bb) = (a.bounds(), b.bounds());
            bounds = Vec2::new((1.0 - t) * ba.x + t * bb.x, (1.0 - t) * ba.y + t * bb.y);
        } else if item.move_scene {
            bounds = scene_item.bounds();
            if item.a.is_some() {
                bounds =
                    Vec2::new((1.0 - t) * bounds.x + t * canvas_w as f32, (1.0 - t) * bounds.y + t * canvas_h as f32);
            } else {
                bounds =
                    Vec2::new((1.0 - t) * canvas_w as f32 + t * bounds.x, (1.0 - t) * canvas_h as f32 + t * bounds.y);
            }
        } else {
            bounds = scene_item.bounds();
            if !move_out && item.zoom != 1.0 {
                bounds = Vec2::new(
                    (1.0 - t) * bounds.x * item.zoom + t * bounds.x,
                    (1.0 - t) * bounds.y * item.zoom + t * bounds.y,
                );
            } else if move_out && item.zoom != 1.0 {
                bounds = Vec2::new(
                    (1.0 - t) * bounds.x + t * bounds.x * item.zoom,
                    (1.0 - t) * bounds.y + t * bounds.y * item.zoom,
                );
            }
        }
        match (&item.a, &item.b) {
            (Some(a), Some(b)) if a.bounds_align() != b.bounds_align() || bt_a != bt_b => {
                calculate_move_bounds_data(a, b, t, &mut origin, &mut scale, &mut cx, &mut cy, bounds);
            }
            _ => calculate_bounds_data(&scene_item, &mut origin, &mut scale, &mut cx, &mut cy, bounds),
        }
        let original_bounds = scene_item.bounds();
        calculate_bounds_data(
            &scene_item,
            &mut origin2,
            &mut original_scale,
            &mut original_cx,
            &mut original_cy,
            original_bounds,
        );
    } else {
        original_cx = (cx as f32 * original_scale.x).round() as i32;
        original_cy = (cy as f32 * original_scale.y).round() as i32;
        cx = (cx as f32 * scale.x).round() as i32;
        cy = (cy as f32 * scale.y).round() as i32;
    }
    match (&item.a, &item.b) {
        (Some(a), Some(b)) if a.align() != b.align() => {
            add_move_alignment(&mut origin, a.align(), b.align(), t, cx, cy);
        }
        _ => add_alignment(&mut origin, scene_item.align(), cx, cy),
    }

    let mut xf = scale_m(scale.x, scale.y).then(&translate_m(-origin.x, -origin.y));
    let mut rd = 0.0f32;
    let rot = if let (Some(a), Some(b)) = (&item.a, &item.b) {
        rd = rot_diff(a.item.rot, b.item.rot);
        a.item.rot + t * rd
    } else if item.move_scene {
        rd = rot_diff(0.0, scene_item.item.rot);
        if item.a.is_some() { rd * (1.0 - t) } else { rd * t }
    } else {
        scene_item.item.rot
    };
    xf = xf.then(&rotate_m(rot));

    let canvas_corner = |alignment: u32| {
        let mut p = Vec2::new(0.0, 0.0);
        if alignment & RIGHT != 0 {
            p.x += canvas_w as f32;
        } else if alignment & LEFT == 0 {
            p.x += canvas_w as f32 / 2.0;
        }
        if alignment & BOTTOM != 0 {
            p.y += canvas_h as f32;
        } else if alignment & TOP == 0 {
            // Le plugin ajoute ici la moitié de la hauteur à x.
            p.x += canvas_h as f32 / 2.0;
        }
        p
    };
    let edge = |other: &It| {
        let alignment = scene_item.align();
        if item.position & POS_CENTER != 0 {
            let mut p = Vec2::new(canvas_w as f32 / 2.0, canvas_h as f32 / 2.0);
            if item.zoom == 1.0 {
                pos_add_center(&mut p, alignment, cx as u32, cy as u32);
            }
            p
        } else if item.position & POS_EDGE != 0 || item.position & POS_SWIPE != 0 {
            let mut p = other.pos();
            calc_edge_position(
                &mut p,
                item.position,
                canvas_w,
                canvas_h,
                alignment,
                original_cx,
                original_cy,
                item.zoom,
                rot,
            );
            p
        } else {
            let mut p = other.pos();
            if item.zoom != 1.0 {
                pos_subtract_center(&mut p, alignment, original_cx, original_cy);
            }
            p
        }
    };
    let pos_a = match &item.a {
        Some(a) => a.pos(),
        None if item.move_scene => canvas_corner(scene_item.align()),
        None => edge(item.b.as_ref()?),
    };
    let pos_b = match &item.b {
        Some(b) => b.pos(),
        None if item.move_scene => canvas_corner(scene_item.align()),
        None => edge(item.a.as_ref()?),
    };
    let pos = if item.curve != 0.0 {
        let diff_x = (pos_a.x - pos_b.x).abs();
        let diff_y = (pos_a.y - pos_b.y).abs();
        let mut control = Vec2::new(0.5 * pos_a.x + 0.5 * pos_b.x, 0.5 * pos_a.y + 0.5 * pos_b.y);
        if control.x >= canvas_w as f32 / 2.0 {
            control.x += diff_y * item.curve;
        } else {
            control.x -= diff_y * item.curve;
        }
        if control.y >= canvas_h as f32 / 2.0 {
            control.y += diff_x * item.curve;
        } else {
            control.y -= diff_x * item.curve;
        }
        Vec2::new(bezier([pos_a.x, control.x, pos_b.x], t), bezier([pos_a.y, control.y, pos_b.y], t))
    } else {
        Vec2::new((1.0 - t) * pos_a.x + t * pos_b.x, (1.0 - t) * pos_a.y + t * pos_b.y)
    };
    xf = xf.then(&translate_m(pos.x, pos.y));
    let output_scale = (scale.x, scale.y);

    let texture_on =
        item.a.as_ref().is_some_and(item_texture_enabled) || item.b.as_ref().is_some_and(item_texture_enabled);
    let (fh, fv) = (item.flip_h, item.flip_v);
    let transform_a = match (&item.a, size_a) {
        (Some(a), Some(s)) => Some(draw_transform(a, s, fh, fv, &mut item.bounds_crop_a)),
        _ => None,
    };
    let transform_b = match (&item.b, size_b) {
        (Some(b), Some(s)) => Some(draw_transform(b, s, fh, fv, &mut item.bounds_crop_b)),
        _ => None,
    };
    let bounds_crop = if both || item.move_scene {
        let (a, b) = (item.bounds_crop_a, item.bounds_crop_b);
        let l = |x: u32, y: u32| ((1.0 - ot) * x as f32 + ot * y as f32).round() as i32 as u32;
        Crop {
            left: l(a.left, b.left),
            top: l(a.top, b.top),
            right: l(a.right, b.right),
            bottom: l(a.bottom, b.bottom),
        }
    } else if item.a.is_some() {
        item.bounds_crop_a
    } else {
        item.bounds_crop_b
    };
    let texture = (texture_on && tex_w > 0 && tex_h > 0).then(|| {
        (
            (
                tex_w.saturating_sub(bounds_crop.left + bounds_crop.right),
                tex_h.saturating_sub(bounds_crop.top + bounds_crop.bottom),
            ),
            ((crop.left + bounds_crop.left) as f32, (crop.top + bounds_crop.top) as f32),
        )
    });
    if let (Some(ta), Some(tb)) = (&transform_a, &transform_b)
        && (rd.abs() as f64 <= 90.0
            || fh
            || fv
            || (bt_a == BoundsType::None && bt_b != BoundsType::None)
            || (bt_a != BoundsType::None && bt_b == BoundsType::None))
    {
        xf = lerp_m(ta, tb, t);
    }
    Some(Frame {
        use_b,
        t,
        ot,
        size,
        texture,
        xf,
        output_scale,
        scale_filter: scene_item.item.scale_filter,
        blend: scene_item.item.blend_type,
        srgb: scene_item.item.blend_method != BlendMethod::SrgbOff,
    })
}

/// Place d'une source de `source` pixels dans une transition de `tr`
/// pixels (`recalculate_transition_matrix`, alignée au centre).
pub fn transition_matrix(tr: (u32, u32), source: (u32, u32), scale_type: i64) -> Option<Affine2> {
    let (tr_cx, tr_cy) = (tr.0 as f32, tr.1 as f32);
    let (mut scx, mut scy) = (source.0 as f32, source.1 as f32);
    if scx == 0.0 || scy == 0.0 {
        return None;
    }
    let tr_aspect = tr_cx / tr_cy;
    let source_aspect = scx / scy;
    let mut st = scale_type;
    let mut scale = Vec2::new(1.0, 1.0);
    if st == SCALE_MAX_ONLY && (scx > tr_cx || scy > tr_cy) {
        st = SCALE_ASPECT;
    }
    if st == SCALE_ASPECT {
        let use_width = tr_aspect < source_aspect;
        let s = if use_width { tr_cx / scx } else { tr_cy / scy };
        scale = Vec2::new(s, s);
    } else if st == SCALE_STRETCH {
        scale = Vec2::new(tr_cx / scx, tr_cy / scy);
    }
    scx *= scale.x;
    scy *= scale.y;
    // `add_alignment` de libobs, alignement au centre : moitié entière.
    let pos = Vec2::new((((tr_cx - scx) as i32) / 2) as f32, (((tr_cy - scy) as i32) / 2) as f32);
    Some(scale_m(scale.x, scale.y).then(&translate_m(pos.x, pos.y)))
}

/// Mélange du son (`mix_a`, `mix_b`).
pub fn audio_mix(t: f32) -> (f32, f32) {
    let c = ease::cubic_in_out(t);
    (1.0 - c, c)
}

#[cfg(test)]
mod tests;
