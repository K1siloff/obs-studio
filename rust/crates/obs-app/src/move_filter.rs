//! Filtres de Move d'Exeldro (obs-move-transition 3.2.2) : le socle commun
//! (`move-filter.c` : déclencheurs, durée et délais, accélération,
//! mouvement suivant ou simultané, inversion, raccourcis « Démarrer » et
//! « Maintenir », paquets UDP) et le filtre « Move Source »
//! (`move-source-filter.c`) qui fait glisser un élément de la scène du
//! filtre vers une autre position, taille, rotation, cadre et rognage, et
//! change en route sa visibilité, son ordre, son média et son son ; « Move
//! Value » (`move-value-filter.c`, dans [`value`]) qui fait glisser un
//! réglage d'une source ou d'un filtre ; « Move Action »
//! (`move-action-filter.c`, dans [`action`]) qui lance une action au
//! départ et à la fin du mouvement ; « Audio Move » (`audio-move.c`, dans
//! [`audio`]) que le niveau du son de sa source fait agir ; « Move Source
//! Swap » (`move-source-swap-filter.c`, dans [`swap`]) qui échange deux
//! éléments de la scène ; « Move Video Capture Device »
//! (`move-directshow-filter.cpp`, dans [`directshow`]) qui fait glisser
//! les réglages matériels d'une caméra.
//!
//! Les filtres agissent sur la collection par [`World`] : l'application
//! le fournit, les tests aussi.

use crate::move_transition::{EASE_IN_OUT, EASING_CUBIC, get_eased};
use obs_data::{Data, Vec2};
use obs_properties::{ComboFormat, ComboType, GroupType, Properties, PropertyContainer, TextInfoType, TextType};
use obs_scene::{Canvas, Crop, SceneItem, Source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

pub const SOURCE_ID: &str = "move_source_filter";
pub const SOURCE_NAME: &str = "Move Source";

mod action;
mod audio;
mod directshow;
mod swap;
mod value;
pub(crate) mod value_fmt;
pub use action::{
    ACTION_FRONTEND_HOTKEY, ACTION_ID, ACTION_NAME, ACTION_SETTING, ACTION_SOURCE_HOTKEY, AUDIO_ACTION_ID, Action,
    ActionCtx, ActionSide, External, MoveAction, Queued, action_defaults, action_properties, hotkey_end,
    rename_in_settings,
};
pub use audio::{AUDIO_MOVE_ID, AUDIO_MOVE_NAME, AudioMove, AudioMoveCtx, audio_move_defaults, audio_move_properties};
pub use directshow::{
    Camera, DIRECTSHOW_ID, DIRECTSHOW_NAME, DirectshowCtx, DsState, MoveDirectshow, OpenCamera, directshow_defaults,
    directshow_properties,
};
pub use swap::{
    MoveSwap, SWAP_ID, SWAP_NAME, SwapCtx, swap_ctx, swap_defaults, swap_properties, swap_rename_in_settings,
};
pub use value::{AUDIO_VALUE_ID, MoveValue, VALUE_ID, VALUE_NAME, ValueCtx, value_defaults, value_properties};

/// `is_move_filter`
pub fn is_move_filter(id: &str) -> bool {
    matches!(
        id,
        "move_source_filter"
            | "move_source_swap_filter"
            | "move_value_filter"
            | "move_audio_value_filter"
            | "move_action_filter"
            | "move_audio_action_filter"
            | "move_directshow_filter"
    )
}

/// Filtres de Move réécrits ici (les autres restent inertes, sans
/// raccourci ni bouton).
pub fn is_ported(id: &str) -> bool {
    id == SOURCE_ID
        || id == SWAP_ID
        || id == DIRECTSHOW_ID
        || value::is_value_filter(id)
        || action::is_action_filter(id)
}

/// `execute` d'une action de « Move Action » (`move_action_execute`).
pub fn execute_action(w: &mut dyn World, a: &Action, reverse: bool) -> Option<External> {
    action::execute(w, a, reverse)
}

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/move-transition.913/\">Move Transition</a> (3.2.2) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

pub const TRIGGER_NONE: u32 = 0;
pub const TRIGGER_ACTIVATE: u32 = 1;
pub const TRIGGER_DEACTIVATE: u32 = 2;
pub const TRIGGER_SHOW: u32 = 3;
pub const TRIGGER_HIDE: u32 = 4;
pub const TRIGGER_ENABLE: u32 = 5;
pub const TRIGGER_SOURCE_ACTIVATE: u32 = 6;
pub const TRIGGER_SOURCE_DEACTIVATE: u32 = 7;
pub const TRIGGER_SOURCE_SHOW: u32 = 8;
pub const TRIGGER_SOURCE_HIDE: u32 = 9;
pub const TRIGGER_MEDIA_STARTED: u32 = 11;
pub const TRIGGER_MEDIA_ENDED: u32 = 12;
pub const TRIGGER_LOAD: u32 = 13;
pub const TRIGGER_MOVE_MATCH: u32 = 14;
pub const TRIGGER_MOVE_IN: u32 = 15;
pub const TRIGGER_MOVE_OUT: u32 = 16;
pub const TRIGGER_UDP: u32 = 17;

const NEXT_MOVE_ON_END: i64 = 0;
const NEXT_MOVE_ON_HOTKEY: i64 = 1;
const NEXT_MOVE_REVERSE: &str = "Reverse";

pub const VIS_NONE: i64 = 0;
pub const VIS_SHOW_START: i64 = 1;
pub const VIS_HIDE_END: i64 = 2;
pub const VIS_TOGGLE: i64 = 3;
pub const VIS_SHOW_END: i64 = 4;
pub const VIS_HIDE_START: i64 = 5;
pub const VIS_TOGGLE_START: i64 = 6;
pub const VIS_TOGGLE_END: i64 = 7;
pub const VIS_SHOW_START_END: i64 = 8;
pub const VIS_HIDE_START_END: i64 = 9;
pub const VIS_SHOW_MIDPOINT: i64 = 10;
pub const VIS_HIDE_MIDPOINT: i64 = 11;
pub const VIS_TOGGLE_MIDPOINT: i64 = 12;

pub const ORDER_NONE: i64 = 0;
pub const ORDER_RELATIVE: i64 = 1 << 0;
pub const ORDER_ABSOLUTE: i64 = 1 << 1;
pub const ORDER_START: i64 = 1 << 2;
pub const ORDER_END: i64 = 1 << 3;
pub const ORDER_MIDPOINT: i64 = 1 << 4;

pub const MEDIA_NONE: i64 = 0;
pub const MEDIA_PLAY: i64 = 1;
pub const MEDIA_PAUSE: i64 = 2;
pub const MEDIA_STOP: i64 = 3;
pub const MEDIA_RESTART: i64 = 4;
pub const MEDIA_NEXT: i64 = 5;
pub const MEDIA_PREVIOUS: i64 = 6;
pub const MEDIA_PLAY_FROM: i64 = 7;
pub const MEDIA_PAUSE_AT: i64 = 8;

pub const MUTE_NONE: i64 = 0;
pub const MUTE_MUTE_START: i64 = 1;
pub const MUTE_UNMUTE_START: i64 = 2;
pub const MUTE_MUTE_END: i64 = 3;
pub const MUTE_UNMUTE_END: i64 = 4;
pub const MUTE_MUTE_DURING: i64 = 5;
pub const MUTE_UNMUTE_DURING: i64 = 6;
pub const MUTE_MUTE_MIDPOINT: i64 = 7;
pub const MUTE_UNMUTE_MIDPOINT: i64 = 8;

pub(crate) use crate::media::MediaState;

/// Actions média (`obs_source_media_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCmd {
    PlayPause(bool),
    Restart,
    Stop,
    Next,
    Previous,
    SetTime(i64),
}

/// Ordre d'un élément (`obs_sceneitem_set_order`,
/// `obs_sceneitem_set_order_position`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Up,
    Down,
    Position(i64),
}

/// La collection et le reste de l'application, vus des filtres. Une scène
/// et une source se désignent par leur uuid.
pub trait World {
    /// `obs_frontend_get_transition_duration`
    fn transition_duration(&self) -> u64;
    fn filter_enabled(&self, parent: &str, filter: &str) -> bool;
    fn set_filter_enabled(&mut self, parent: &str, filter: &str, on: bool);
    /// Réglages d'un filtre, réécrits sans étape d'annulation.
    fn set_filter_settings(&mut self, parent: &str, filter: &str, settings: &Data);
    /// Filtres d'une source : uuid, nom, type.
    fn filters(&self, source: &str) -> Vec<(String, String, String)>;
    /// Éléments d'une scène ou d'un groupe (du bas vers le haut), avec
    /// leur source et le canevas de la scène.
    fn scene(&self, scene: &str) -> Option<(Canvas, Vec<(SceneItem, Source)>)>;
    fn edit_item(&mut self, scene: &str, id: i64, f: &mut dyn FnMut(&mut SceneItem));
    fn set_visible(&mut self, scene: &str, id: i64, visible: bool);
    fn set_order(&mut self, scene: &str, id: i64, order: Order);
    fn source(&self, uuid: &str) -> Option<Source>;
    /// `obs_get_source_by_name`
    fn source_named(&self, name: &str) -> Option<Source>;
    fn set_muted(&mut self, uuid: &str, muted: bool);
    fn set_volume(&mut self, uuid: &str, volume: f32);
    fn media_state(&self, uuid: &str) -> MediaState;
    fn media_duration(&self, uuid: &str) -> i64;
    fn media(&mut self, uuid: &str, cmd: MediaCmd);
    /// Source `parent` (`filter` : `None`) ou l'un de ses filtres, vue par
    /// « Move Value » ; `props` : propriétés construites aussi.
    fn value_target(&self, parent: &str, filter: Option<&str>, props: bool) -> Option<ValueTarget>;
    /// Réglages de cette source ou de ce filtre modifiés puis appliqués
    /// (`obs_source_update`), sans étape d'annulation.
    fn edit_value_target(&mut self, parent: &str, filter: Option<&str>, f: &mut dyn FnMut(&mut Data));
    fn set_balance(&mut self, uuid: &str, balance: f32);
    /// `obs_source_get_audio_mixers` : 0 pour une source sans son.
    fn mixers(&self, uuid: &str) -> u32;
    /// `obs_source_set_audio_mixers` (sans effet sur une source sans son).
    fn set_mixers(&mut self, uuid: &str, mixers: u32);
    /// `obs_source_get_width` / `obs_source_get_height` (0 sans image).
    fn source_size(&self, _uuid: &str) -> (u32, u32) {
        (0, 0)
    }
    /// `LoadDevice` : interfaces du périphérique de capture vidéo `device`
    /// (vide : aucun).
    fn open_camera(&mut self, _device: &str) -> Option<Arc<dyn Camera>> {
        None
    }
}

/// Source ou filtre dont « Move Value » fait glisser un réglage.
#[derive(Clone, Debug, Default)]
pub struct ValueTarget {
    /// Identifiant sans version.
    pub id: String,
    /// Réglages avec leurs valeurs par défaut (`obs_source_get_settings`).
    pub settings: Data,
    /// Propriétés, rappels appliqués (`obs_source_properties`).
    pub props: Option<Properties>,
    /// Entrée avec du son : volume et balance proposés.
    pub audio_input: bool,
    pub volume: f32,
    pub balance: f32,
}

/// Ce qui arrive à un filtre ou à la source qu'il vise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// La source du filtre devient active (programme), cesse de l'être,
    /// est montrée ou cachée.
    Activate(String),
    Deactivate(String),
    Show(String),
    Hide(String),
    /// Même chose pour une source quelconque (celle que vise un filtre).
    SourceActivate(String),
    SourceDeactivate(String),
    SourceShow(String),
    SourceHide(String),
    MediaStarted(String),
    MediaEnded(String),
    /// Transition Move : source appariée, qui apparaît ou qui disparaît
    /// (ses filtres et ceux de sa scène).
    MoveMatch(String),
    MoveIn(String),
    MoveOut(String),
    /// Filtre nommé par un filtre de surcharge de Move, cherché sur la
    /// scène de l'élément puis sur sa source (`sceneitem_start_move`).
    Start {
        scene: Option<String>,
        source: String,
        name: String,
    },
}

// ------------------------------------------------------------ socle

/// `struct move_filter`
#[derive(Clone, Debug, Default)]
pub struct Base {
    pub filter_name: String,
    pub holding: bool,
    pub custom_duration: bool,
    pub duration: u64,
    pub start_delay: u64,
    pub end_delay: u64,
    pub start_trigger: u32,
    pub stop_trigger: u32,
    pub moving: bool,
    pub running_duration: f32,
    pub simultaneous_move_name: String,
    pub next_move_name: Option<String>,
    pub enabled: bool,
    pub easing: i64,
    pub easing_function: i64,
    /// Filtres déjà lancés par le raccourci (uuid ; `None` : aucun).
    pub filters_done: Vec<Option<String>>,
    pub next_move_on: i64,
    pub reverse: bool,
    pub enabled_match_moving: bool,
    pub udp_start: Option<(u16, String)>,
    pub udp_stop: Option<(u16, String)>,
}

/// `move_filter_defaults`
fn base_defaults(s: &mut Data) {
    s.set_default_bool("enabled_match_moving", true);
    s.set_default_int("duration", 300);
    s.set_default_int("start_trigger_udp_port", 3000);
    s.set_default_int("stop_trigger_udp_port", 3000);
}

// ------------------------------------------------------- Move source

/// `struct move_source_info`
#[derive(Clone, Debug, Default)]
pub struct MoveSource {
    pub source_name: Option<String>,
    /// Élément visé (identifiant dans la scène du filtre).
    pub item: Option<i64>,
    pub curve: f32,
    pub transform: bool,
    pub pos_from: Vec2,
    pub pos_to: Vec2,
    pub rot_from: f32,
    pub rot_to: f32,
    pub scale_from: Vec2,
    pub scale_to: Vec2,
    pub bounds_from: Vec2,
    pub bounds_to: Vec2,
    pub crop_from: Crop,
    pub crop_to: Crop,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub change_visibility: i64,
    pub visibility_toggled: bool,
    pub change_order: i64,
    pub order_position: i64,
    pub media_action_start: i64,
    pub media_time_start: i64,
    pub media_action_end: i64,
    pub media_time_end: i64,
    pub audio_fade: bool,
    pub audio_fade_from: f32,
    pub audio_fade_to: f32,
    pub mute_action: i64,
    pub midpoint: bool,
}

/// `move_source_defaults`
pub fn source_defaults(s: &mut Data) {
    base_defaults(s);
    s.set_default_bool("custom_duration", true);
    s.set_default_bool("transform", true);
    s.set_default_int("easing_match", EASE_IN_OUT);
    s.set_default_int("easing_function_match", EASING_CUBIC);
    s.set_default_double("curve_match", 0.0);
}

/// `obs_data_get_char`
fn get_char(d: Option<&Data>, k: &str) -> char {
    d.map(|d| d.get_string(k)).and_then(|s| s.chars().next()).unwrap_or(' ')
}

fn get_f(d: Option<&Data>, k: &str) -> f32 {
    d.map_or(0.0, |d| d.get_double(k) as f32)
}

/// `calc_sign`
pub fn calc_sign(sign: char, from: f32, to: f32) -> f32 {
    match sign {
        '+' => from + to,
        '-' => from - to,
        '*' => from * to,
        '/' => {
            if to == 0.0 {
                from
            } else {
                from / to
            }
        }
        _ => to,
    }
}

/// Valeurs de l'élément comme les lit libobs (`obs_sceneitem_get_pos`,
/// `_get_scale`, `_get_bounds`, `_get_crop`, `_get_rot`).
fn item_values(it: &SceneItem, canvas: Canvas) -> (Vec2, f32, Vec2, Vec2, Crop) {
    (it.absolute_pos(canvas), it.rot, it.canvas_scale(canvas), it.absolute_bounds(canvas), it.crop)
}

/// `scene_item_set_info_internal` en coordonnées relatives.
fn set_item_values(it: &mut SceneItem, canvas: Canvas, pos: Vec2, rot: f32, scale: Vec2, bounds: Vec2, crop: Crop) {
    it.pos = obs_scene::item::pos_from_absolute(pos, canvas);
    it.rot = rot;
    it.bounds = obs_scene::item::size_from_absolute(bounds, canvas);
    it.scale = relative_scale(it, canvas, scale);
    it.crop = crop;
}

/// `item_relative_scale` : échelle du canevas remise en échelle relative.
fn relative_scale(it: &SceneItem, canvas: Canvas, scale: Vec2) -> Vec2 {
    if it.is_group || it.is_scene {
        scale
    } else {
        let f = it.scale_ref.y / canvas.height as f32;
        Vec2::new(scale.x * f, scale.y * f)
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

impl MoveSource {
    /// `calc_relative_to`
    fn calc_relative_to(&mut self, s: &Data) {
        self.rot_to = calc_sign(get_char(Some(s), "rot_sign"), self.rot_from, s.get_double("rot") as f32);
        let pos = s.get_obj("pos");
        self.pos_to.x = calc_sign(get_char(pos, "x_sign"), self.pos_from.x, get_f(pos, "x"));
        self.pos_to.y = calc_sign(get_char(pos, "y_sign"), self.pos_from.y, get_f(pos, "y"));
        let scale = s.get_obj("scale");
        self.scale_to.x = calc_sign(get_char(scale, "x_sign"), self.scale_from.x, get_f(scale, "x"));
        self.scale_to.y = calc_sign(get_char(scale, "y_sign"), self.scale_from.y, get_f(scale, "y"));
        let bounds = s.get_obj("bounds");
        self.bounds_to.x = calc_sign(get_char(bounds, "x_sign"), self.bounds_from.x, get_f(bounds, "x"));
        self.bounds_to.y = calc_sign(get_char(bounds, "y_sign"), self.bounds_from.y, get_f(bounds, "y"));
        let crop = s.get_obj("crop");
        let c = |side: &str, from: u32| {
            let v = crop.map_or(0, |c| c.get_int(side)) as f32;
            calc_sign(get_char(crop, &format!("{side}_sign")), from as f32, v) as i32 as u32
        };
        self.crop_to = Crop {
            left: c("left", self.crop_from.left),
            top: c("top", self.crop_from.top),
            right: c("right", self.crop_from.right),
            bottom: c("bottom", self.crop_from.bottom),
        };
    }
}

/// `update_transform_text` : `bounds` vaut `Some(vrai)` quand l'élément
/// visé a un cadre, `None` sans élément.
pub fn transform_text(s: &Data, bounds: Option<bool>) -> String {
    let (pos, scale, bnd, crop) = (s.get_obj("pos"), s.get_obj("scale"), s.get_obj("bounds"), s.get_obj("crop"));
    let ci = |k: &str| crop.map_or(0, |c| c.get_int(k)) as i32;
    let head = format!(
        "pos: x{}{:.1} y{}{:.1} rot:{}{:.1}",
        get_char(pos, "x_sign"),
        pos.map_or(0.0, |p| p.get_double("x")),
        get_char(pos, "y_sign"),
        pos.map_or(0.0, |p| p.get_double("y")),
        get_char(Some(s), "rot_sign"),
        s.get_double("rot")
    );
    let vec = |label: &str, d: Option<&Data>| {
        format!(
            " {label}: x{}{:.3} y{}{:.3}",
            get_char(d, "x_sign"),
            d.map_or(0.0, |p| p.get_double("x")),
            get_char(d, "y_sign"),
            d.map_or(0.0, |p| p.get_double("y"))
        )
    };
    let tail = format!(
        " crop: l{}{} t{}{} r{}{} b{}{}",
        get_char(crop, "left_sign"),
        ci("left"),
        get_char(crop, "top_sign"),
        ci("top"),
        get_char(crop, "right_sign"),
        ci("right"),
        get_char(crop, "bottom_sign"),
        ci("bottom")
    );
    match bounds {
        Some(false) => format!("{head}{}{tail}", vec("scale", scale)),
        Some(true) => format!("{head}{}{tail}", vec("bounds", bnd)),
        None => format!("{head}{}{}{tail}", vec("scale", scale), vec("bounds", bnd)),
    }
}

/// Valeur lue par le mini `sscanf` du texte de transformation.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scanned {
    C(char),
    F(f32),
    D(i32),
}

/// `sscanf` réduit aux formats de `move_source_transform_text_changed` :
/// `%c` lit un caractère quel qu'il soit, `%f` et `%d` sautent les blancs
/// puis lisent un nombre, un blanc du format en avale autant qu'il y en a.
fn sscanf(text: &str, fmt: &str) -> Vec<Scanned> {
    let t: Vec<char> = text.chars().collect();
    let f: Vec<char> = fmt.chars().collect();
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    let skip_ws = |i: &mut usize| {
        while *i < t.len() && t[*i].is_whitespace() {
            *i += 1;
        }
    };
    while j < f.len() {
        if f[j] == '%' && j + 1 < f.len() {
            match f[j + 1] {
                'c' => {
                    if i >= t.len() {
                        return out;
                    }
                    out.push(Scanned::C(t[i]));
                    i += 1;
                }
                'f' | 'd' => {
                    skip_ws(&mut i);
                    let start = i;
                    if i < t.len() && (t[i] == '+' || t[i] == '-') {
                        i += 1;
                    }
                    let digits = i;
                    while i < t.len() && t[i].is_ascii_digit() {
                        i += 1;
                    }
                    if f[j + 1] == 'f' {
                        if i < t.len() && t[i] == '.' {
                            i += 1;
                            while i < t.len() && t[i].is_ascii_digit() {
                                i += 1;
                            }
                        }
                        if i < t.len() && (t[i] == 'e' || t[i] == 'E') {
                            let save = i;
                            i += 1;
                            if i < t.len() && (t[i] == '+' || t[i] == '-') {
                                i += 1;
                            }
                            if i < t.len() && t[i].is_ascii_digit() {
                                while i < t.len() && t[i].is_ascii_digit() {
                                    i += 1;
                                }
                            } else {
                                i = save;
                            }
                        }
                    }
                    let s: String = t[start..i].iter().collect();
                    let has_digit = t[digits..i].iter().any(|c| c.is_ascii_digit());
                    if !has_digit {
                        return out;
                    }
                    if f[j + 1] == 'f' {
                        match s.parse::<f32>() {
                            Ok(v) => out.push(Scanned::F(v)),
                            Err(_) => return out,
                        }
                    } else {
                        match s.parse::<i64>() {
                            Ok(v) => out.push(Scanned::D(v as i32)),
                            Err(_) => return out,
                        }
                    }
                }
                _ => return out,
            }
            j += 2;
        } else if f[j].is_whitespace() {
            skip_ws(&mut i);
            j += 1;
        } else {
            if i >= t.len() || t[i] != f[j] {
                return out;
            }
            i += 1;
            j += 1;
        }
    }
    out
}

fn set_vec2_sign(s: &mut Data, name: &str, v: Vec2, xs: char, ys: char) {
    let mut o = Data::new();
    o.set_double("x", f64::from(v.x));
    o.set_string("x_sign", &xs.to_string());
    o.set_double("y", f64::from(v.y));
    o.set_string("y_sign", &ys.to_string());
    s.set_obj(name, o);
}

fn set_crop_sign(s: &mut Data, c: Crop, signs: [char; 4]) {
    let mut o = Data::new();
    for ((k, v), sign) in
        [("left", c.left), ("top", c.top), ("right", c.right), ("bottom", c.bottom)].into_iter().zip(signs)
    {
        o.set_double(k, f64::from(v));
        o.set_string(&format!("{k}_sign"), &sign.to_string());
    }
    s.set_obj("crop", o);
}

/// `move_source_transform_text_changed` : le texte relu dans les réglages
/// (vrai quand il a fallu le réécrire, faute de pouvoir le lire).
pub fn transform_text_changed(s: &mut Data, bounds: Option<bool>) -> bool {
    let text = s.get_string("transform_text").to_owned();
    let (fmt, n) = match bounds {
        Some(false) => ("pos: x%c%f y%c%f rot:%c%f scale: x%c%f y%c%f crop: l%c%d t%c%d r%c%d b%c%d", 18),
        Some(true) => ("pos: x%c%f y%c%f rot:%c%f bounds: x%c%f y%c%f crop: l%c%d t%c%d r%c%d b%c%d", 18),
        None => ("pos: x%c%f y%c%f rot:%c%f scale: x%c%f y%c%f bounds: x%c%f y%c%f crop: l%c%d t%c%d r%c%d b%c%d", 22),
    };
    let v = sscanf(&text, fmt);
    if v.len() != n {
        let t = transform_text(s, bounds);
        s.set_string("transform_text", &t);
        return true;
    }
    let c = |k: usize| match v[k] {
        Scanned::C(c) => c,
        _ => ' ',
    };
    let f = |k: usize| match v[k] {
        Scanned::F(x) => x,
        _ => 0.0,
    };
    let d = |k: usize| match v[k] {
        Scanned::D(x) => x as u32,
        _ => 0,
    };
    let mut k = 6;
    match bounds {
        Some(false) => {
            set_vec2_sign(s, "scale", Vec2::new(f(7), f(9)), c(6), c(8));
            k += 4;
        }
        Some(true) => {
            set_vec2_sign(s, "bounds", Vec2::new(f(7), f(9)), c(6), c(8));
            k += 4;
        }
        None => {
            set_vec2_sign(s, "scale", Vec2::new(f(7), f(9)), c(6), c(8));
            set_vec2_sign(s, "bounds", Vec2::new(f(11), f(13)), c(10), c(12));
            k += 8;
        }
    }
    set_vec2_sign(s, "pos", Vec2::new(f(1), f(3)), c(0), c(2));
    s.set_double("rot", f64::from(f(5)));
    s.set_string("rot_sign", &c(4).to_string());
    let crop = Crop { left: d(k + 1), top: d(k + 3), right: d(k + 5), bottom: d(k + 7) };
    set_crop_sign(s, crop, [c(k), c(k + 2), c(k + 4), c(k + 6)]);
    false
}

/// « Transformation relative » (`move_source_relative`) : rien ne change
/// tant qu'on n'y touche pas.
pub fn relative_settings(s: &mut Data, bounds: Option<bool>) {
    s.set_double("rot", 0.0);
    s.set_string("rot_sign", "+");
    set_vec2_sign(s, "pos", Vec2::new(0.0, 0.0), '+', '+');
    set_vec2_sign(s, "scale", Vec2::new(1.0, 1.0), '*', '*');
    set_vec2_sign(s, "bounds", Vec2::new(1.0, 1.0), '*', '*');
    set_crop_sign(s, Crop::default(), ['+'; 4]);
    let t = transform_text(s, bounds);
    s.set_string("transform_text", &t);
}

// ---------------------------------------------------------- instances

#[derive(Clone, Debug)]
pub enum Kind {
    Source(Box<MoveSource>),
    Value(Box<MoveValue>),
    Action(Box<MoveAction>),
    Swap(Box<MoveSwap>),
    DirectShow(Box<MoveDirectshow>),
}

/// Un filtre de Move de la collection.
#[derive(Clone, Debug)]
pub struct Inst {
    pub uuid: String,
    pub parent: String,
    pub settings: Data,
    pub base: Base,
    pub kind: Kind,
}

/// Port UDP écouté (`udp_server_thread`) : paquets reçus.
struct Udp {
    port: u16,
    rx: mpsc::Receiver<String>,
    stop: Arc<AtomicBool>,
}

impl Drop for Udp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn udp_listen(port: u16) -> Option<Udp> {
    // Les tests écoutent en boucle locale seulement.
    let host = if cfg!(test) { "127.0.0.1" } else { "0.0.0.0" };
    let sock = match std::net::UdpSocket::bind((host, port)) {
        Ok(s) => s,
        Err(_) => {
            log::error!("[Move Transition] Error listening on udp port {port}");
            return None;
        }
    };
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(200)));
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let spawned = std::thread::Builder::new().name("move_udp_server_thread".into()).spawn(move || {
        let mut buf = [0u8; 512];
        while !flag.load(Ordering::SeqCst) {
            match sock.recv_from(&mut buf) {
                // Paquet de 512 octets ou plus : ignoré (`recv_len < BUFLEN`).
                Ok((n, _)) if n < buf.len() => {
                    let end = buf[..n].iter().position(|&b| b == 0).unwrap_or(n);
                    if tx.send(String::from_utf8_lossy(&buf[..end]).into_owned()).is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => {
                    log::error!("[Move Transition] Error receiving udp");
                    break;
                }
            }
        }
    });
    spawned.ok()?;
    Some(Udp { port, rx, stop })
}

/// Tous les filtres de Move de la collection et leur état.
#[derive(Default)]
pub struct MoveFilters {
    pub list: Vec<Inst>,
    udp: Vec<Udp>,
    /// Actions de « Move Action » à jouer (`obs_queue_task`).
    actions: Vec<Queued>,
    /// Filtres « Audio Move ».
    pub audio: Vec<AudioMove>,
}

impl MoveFilters {
    fn idx(&self, uuid: &str) -> Option<usize> {
        self.list.iter().position(|f| f.uuid == uuid)
    }

    #[cfg(test)]
    pub fn get(&self, uuid: &str) -> Option<&Inst> {
        self.list.iter().find(|f| f.uuid == uuid)
    }

    /// Suit la collection : `filters` donne chaque filtre de Move avec sa
    /// source. Un filtre nouveau ou dont les réglages ont changé passe par
    /// son `update` (et `load` à la première fois).
    pub fn sync(&mut self, w: &mut dyn World, filters: &[(String, Source)]) {
        self.audio_sync(w, filters);
        self.list.retain(|f| filters.iter().any(|(p, s)| p == &f.parent && s.uuid == f.uuid));
        for (parent, f) in filters {
            if !is_ported(&f.id) {
                continue;
            }
            match self.idx(&f.uuid) {
                Some(i) => {
                    let name_changed = self.list[i].base.filter_name != f.name;
                    if self.list[i].settings != f.settings || name_changed {
                        self.list[i].settings = f.settings.clone();
                        self.list[i].base.filter_name = f.name.clone();
                        self.update(w, i);
                    }
                }
                None => {
                    let value = f.id != SOURCE_ID;
                    let kind = if action::is_action_filter(&f.id) {
                        Kind::Action(Box::default())
                    } else if f.id == SWAP_ID {
                        Kind::Swap(Box::default())
                    } else if f.id == DIRECTSHOW_ID {
                        Kind::DirectShow(Box::default())
                    } else if value {
                        Kind::Value(Box::default())
                    } else {
                        Kind::Source(Box::default())
                    };
                    self.list.push(Inst {
                        uuid: f.uuid.clone(),
                        parent: parent.clone(),
                        settings: f.settings.clone(),
                        // `enabled` part faux (`bzalloc`) : le premier tick voit le
                        // filtre s'activer.
                        base: Base { filter_name: f.name.clone(), ..Base::default() },
                        kind,
                    });
                    let i = self.list.len() - 1;
                    self.update(w, i);
                    if value {
                        // `move_value_create` (`move_action_create`,
                        // `move_source_swap_create`) puis `load` : `update`
                        // deux fois.
                        self.update(w, i);
                        continue;
                    }
                    // `move_source_load` : texte de la transformation.
                    let bounds = self.target_bounds(w, i);
                    let mut s = self.list[i].settings.clone();
                    let t = transform_text(&s, bounds);
                    if s.get_string("transform_text") != t {
                        s.set_string("transform_text", &t);
                        self.list[i].settings = s.clone();
                        w.set_filter_settings(&self.list[i].parent.clone(), &self.list[i].uuid.clone(), &s);
                    }
                }
            }
        }
        self.sync_udp();
    }

    fn sync_udp(&mut self) {
        let mut ports: Vec<u16> = Vec::new();
        for f in &self.list {
            for (p, _) in f.base.udp_start.iter().chain(f.base.udp_stop.iter()) {
                if !ports.contains(p) {
                    ports.push(*p);
                }
            }
        }
        self.udp.retain(|u| ports.contains(&u.port));
        for p in ports {
            if !self.udp.iter().any(|u| u.port == p)
                && let Some(u) = udp_listen(p)
            {
                self.udp.push(u);
            }
        }
    }

    /// Réglages avec leurs valeurs par défaut.
    fn eff(&self, i: usize) -> Data {
        let mut s = self.list[i].settings.clone();
        match self.list[i].kind {
            Kind::Source(_) => source_defaults(&mut s),
            Kind::Value(_) => value_defaults(&mut s),
            Kind::Action(_) => action_defaults(&mut s),
            Kind::Swap(_) => swap_defaults(&mut s),
            Kind::DirectShow(_) => directshow_defaults(&mut s),
        }
        s
    }

    /// Élément visé, retrouvé par le nom de sa source s'il le faut
    /// (`find_sceneitem`) ; oublié s'il a disparu (`item_remove`).
    fn target(&mut self, w: &dyn World, i: usize) -> Option<(Canvas, SceneItem, Source)> {
        let parent = self.list[i].parent.clone();
        let Kind::Source(ms) = &mut self.list[i].kind else { return None };
        let (canvas, items) = w.scene(&parent)?;
        if let Some(id) = ms.item {
            if let Some((it, s)) = items.iter().find(|(it, _)| it.id == id) {
                return Some((canvas, it.clone(), s.clone()));
            }
            ms.item = None;
        }
        let name = ms.source_name.clone().filter(|n| !n.is_empty())?;
        let (it, s) = items.iter().find(|(_, s)| s.name == name)?;
        ms.item = Some(it.id);
        Some((canvas, it.clone(), s.clone()))
    }

    /// L'élément visé a-t-il un cadre ?
    pub fn target_bounds(&mut self, w: &dyn World, i: usize) -> Option<bool> {
        self.target(w, i).map(|(_, it, _)| it.bounds_type != obs_scene::BoundsType::None)
    }

    // --------------------------------------------------------- socle

    /// `move_filter_update`
    fn base_update(&mut self, w: &mut dyn World, i: usize, s: &Data) {
        let enabled = w.filter_enabled(&self.list[i].parent, &self.list[i].uuid);
        let b = &mut self.list[i].base;
        b.enabled_match_moving = s.get_bool("enabled_match_moving");
        let start_now = b.enabled_match_moving && !b.moving && enabled;
        if start_now {
            self.start(w, i);
        }
        let b = &mut self.list[i].base;
        b.custom_duration = s.get_bool("custom_duration");
        if b.custom_duration {
            b.duration = s.get_int("duration") as u64;
        }
        b.start_delay = s.get_int("start_delay") as u64;
        b.end_delay = s.get_int("end_delay") as u64;
        b.easing = s.get_int("easing_match");
        b.easing_function = s.get_int("easing_function_match");
        b.start_trigger = s.get_int("start_trigger") as u32;
        let port = |k: &str| match s.get_int(k) as u16 {
            0 => 3000,
            p => p,
        };
        b.udp_start = (b.start_trigger == TRIGGER_UDP)
            .then(|| (port("start_trigger_udp_port"), s.get_string("start_trigger_udp_packet").to_owned()));
        b.stop_trigger = s.get_int("stop_trigger") as u32;
        b.udp_stop = (b.stop_trigger == TRIGGER_UDP)
            .then(|| (port("stop_trigger_udp_port"), s.get_string("stop_trigger_udp_packet").to_owned()));
        b.simultaneous_move_name = s.get_string("simultaneous_move").to_owned();
        let next = s.get_string("next_move");
        if b.next_move_name.as_deref() != Some(next) {
            b.next_move_name = Some(next.to_owned());
            b.reverse = false;
        }
        b.next_move_on = s.get_int("next_move_on");
    }

    /// `move_filter_start`
    pub fn start(&mut self, w: &mut dyn World, i: usize) {
        match self.list[i].kind {
            Kind::Source(_) => self.source_start(w, i),
            Kind::Value(_) => self.value_start(w, i),
            Kind::Action(_) => self.action_start(w, i),
            Kind::Swap(_) => self.swap_start(w, i),
            Kind::DirectShow(_) => self.ds_start(w, i),
        }
    }

    /// `move_filter_stop`
    pub fn stop(&mut self, w: &mut dyn World, i: usize) {
        let (parent, uuid) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        let b = &mut self.list[i].base;
        if b.holding {
            return;
        }
        b.moving = false;
        if b.enabled_match_moving && w.filter_enabled(&parent, &uuid) {
            w.set_filter_enabled(&parent, &uuid, false);
        }
    }

    /// Filtre de Move nommé `name` sur `parent`, sinon sur la source que
    /// vise le filtre `i` (`get_alternative_filter`).
    fn filter_named(&mut self, w: &dyn World, i: usize, parent: &str, name: &str) -> Option<(String, String)> {
        if let Some((u, _, id)) = w.filters(parent).into_iter().find(|(_, n, _)| n == name) {
            return Some((u, id));
        }
        if matches!(self.list[i].kind, Kind::Swap(_)) {
            return self.swap_alternative(w, i, name);
        }
        let (_, _, src) = self.target(w, i)?;
        w.filters(&src.uuid).into_iter().find(|(_, n, _)| n == name).map(|(u, _, id)| (u, id))
    }

    /// `move_filter_start_internal`
    fn start_internal(&mut self, w: &mut dyn World, i: usize) -> bool {
        let (parent, uuid) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        let enabled = w.filter_enabled(&parent, &uuid);
        let td = w.transition_duration();
        let b = &mut self.list[i].base;
        if !b.custom_duration {
            b.duration = td;
        }
        if b.moving && !b.holding && enabled {
            if b.next_move_on == NEXT_MOVE_ON_HOTKEY && b.next_move_name.as_deref() == Some(NEXT_MOVE_REVERSE) {
                b.reverse = !b.reverse;
                b.running_duration = (b.duration + b.start_delay + b.end_delay) as f32 / 1000.0 - b.running_duration;
            }
            return false;
        }
        b.running_duration = 0.0;
        b.moving = true;
        if b.enabled_match_moving && !enabled {
            b.enabled = true;
            w.set_filter_enabled(&parent, &uuid, true);
        }
        let sim = self.list[i].base.simultaneous_move_name.clone();
        if !sim.is_empty()
            && self.list[i].base.filter_name != sim
            && let Some((f, id)) = self.filter_named(w, i, &parent, &sim)
            && is_move_filter(&id)
            && let Some(j) = self.idx(&f)
        {
            self.start(w, j);
        }
        true
    }

    /// `move_filter_ended`
    fn ended(&mut self, w: &mut dyn World, i: usize) {
        let (parent, uuid) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        let b = self.list[i].base.clone();
        let reverse_next = b.next_move_name.as_deref() == Some(NEXT_MOVE_REVERSE);
        if b.enabled_match_moving
            && (b.reverse || b.next_move_on == NEXT_MOVE_ON_HOTKEY || !reverse_next)
            && w.filter_enabled(&parent, &uuid)
        {
            w.set_filter_enabled(&parent, &uuid, false);
        }
        let next = b.next_move_name.clone().unwrap_or_default();
        if b.next_move_on == NEXT_MOVE_ON_END && !next.is_empty() && b.filter_name != next {
            if reverse_next {
                let r = !self.list[i].base.reverse;
                self.list[i].base.reverse = r;
                if r {
                    self.start(w, i);
                }
            } else if let Some((f, id)) = self.filter_named(w, i, &parent, &next)
                && is_move_filter(&id)
                && let Some(j) = self.idx(&f)
            {
                self.start(w, j);
            }
        } else if b.next_move_on == NEXT_MOVE_ON_HOTKEY && reverse_next {
            self.list[i].base.reverse = !self.list[i].base.reverse;
        }
    }

    /// `move_filter_tick` : avancement de 0 à 1 (accéléré) quand le
    /// filtre bouge.
    fn base_tick(&mut self, w: &mut dyn World, i: usize, seconds: f32) -> Option<f32> {
        let (parent, uuid) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        let enabled = w.filter_enabled(&parent, &uuid);
        if self.list[i].base.enabled != enabled {
            let b = &self.list[i].base;
            if enabled && (b.start_trigger == TRIGGER_ENABLE || (b.enabled_match_moving && !b.moving)) {
                self.start(w, i);
            }
            if enabled && self.list[i].base.stop_trigger == TRIGGER_ENABLE {
                self.stop(w, i);
            }
            self.list[i].base.enabled = enabled;
        }
        let b = &self.list[i].base;
        if b.enabled_match_moving && enabled != b.moving {
            if enabled {
                self.start(w, i);
            } else {
                self.stop(w, i);
            }
        }
        let enabled = w.filter_enabled(&parent, &uuid);
        let b = &mut self.list[i].base;
        if !b.moving || !enabled {
            return None;
        }
        b.running_duration += seconds;
        if b.running_duration * 1000.0 < (if b.reverse { b.end_delay } else { b.start_delay }) as f32 {
            return None;
        }
        if b.holding {
            self.start(w, i);
            let b = &mut self.list[i].base;
            b.running_duration = (b.start_delay + b.duration) as f32 / 1000.0;
            return Some(1.0);
        }
        if b.running_duration * 1000.0 >= (b.start_delay + b.duration + b.end_delay) as f32 {
            b.moving = false;
        }
        if b.duration == 0 {
            return Some(1.0);
        }
        let mut t = (b.running_duration * 1000.0 - (if b.reverse { b.end_delay } else { b.start_delay }) as f32)
            / b.duration as f32;
        if t >= 1.0 {
            t = 1.0;
        }
        if b.reverse {
            t = 1.0 - t;
        }
        Some(get_eased(t, b.easing, b.easing_function))
    }

    /// Raccourci « Démarrer » d'un filtre (`move_filter_start_hotkey`).
    pub fn start_hotkey(&mut self, w: &mut dyn World, uuid: &str) {
        let Some(i) = self.idx(uuid) else { return };
        let me = self.list[i].uuid.clone();
        let b = self.list[i].base.clone();
        let next_name0 = b.next_move_name.clone().unwrap_or_default();
        if b.next_move_on != NEXT_MOVE_ON_HOTKEY || next_name0.is_empty() {
            self.start(w, i);
            return;
        }
        if b.filters_done.is_empty() {
            self.start(w, i);
            self.list[i].base.filters_done.push(Some(me));
            return;
        }
        let parent0 = self.list[i].parent.clone();
        if b.moving && w.filter_enabled(&parent0, &me) && next_name0 != NEXT_MOVE_REVERSE {
            self.list[i].base.moving = false;
            if b.enabled_match_moving {
                w.set_filter_enabled(&parent0, &me, false);
            }
        }
        let restart = |s: &mut Self, w: &mut dyn World| {
            s.start(w, i);
            s.list[i].base.filters_done = vec![Some(me.clone())];
        };
        let mut next_name = next_name0;
        let mut filter: Option<String> = Some(me.clone());
        let mut parent = parent0;
        let mut next_on = b.next_move_on;
        let mut k = 0;
        while k < self.list[i].base.filters_done.len() {
            if next_name.is_empty() {
                restart(self, w);
                return;
            }
            let fi = filter.as_deref().and_then(|f| self.idx(f));
            if next_on != NEXT_MOVE_ON_HOTKEY {
                self.list[i].base.filters_done.push(filter.clone());
            } else if next_name == NEXT_MOVE_REVERSE
                && let Some(j) = fi
            {
                self.start(w, j);
                self.list[i].base.filters_done.clear();
                return;
            }
            let found = self.filter_named(w, i, &parent, &next_name);
            filter = found.as_ref().map(|(u, _)| u.clone());
            if let Some((f, id)) = found {
                // Un filtre d'un autre type : tout reprend au début.
                let Some(j) = self.idx(&f).filter(|_| is_move_filter(&id)) else {
                    restart(self, w);
                    return;
                };
                let fd = self.list[j].base.clone();
                let (fp, fu) = (self.list[j].parent.clone(), self.list[j].uuid.clone());
                if fd.moving
                    && w.filter_enabled(&fp, &fu)
                    && (fd.reverse || fd.next_move_name.as_deref().is_none_or(|n| n != NEXT_MOVE_REVERSE))
                {
                    self.list[j].base.moving = false;
                    if fd.enabled_match_moving {
                        w.set_filter_enabled(&fp, &fu, false);
                    }
                }
                parent = fp;
                next_name = fd.next_move_name.unwrap_or_default();
                next_on = fd.next_move_on;
            }
            k += 1;
        }
        if self.list[i].base.filters_done.contains(&filter) {
            restart(self, w);
            return;
        }
        if let Some(j) = filter.as_deref().and_then(|f| self.idx(f)) {
            self.start(w, j);
        }
        self.list[i].base.filters_done.push(filter);
    }

    /// Raccourci « Maintenir » (`move_filter_hold_hotkey`).
    pub fn hold_hotkey(&mut self, w: &mut dyn World, uuid: &str, pressed: bool) {
        let Some(i) = self.idx(uuid) else { return };
        if pressed {
            self.start(w, i);
            self.list[i].base.holding = true;
            return;
        }
        let b = &mut self.list[i].base;
        b.running_duration = (b.start_delay + b.duration) as f32 / 1000.0;
        b.holding = false;
    }

    /// Un événement : chaque filtre concerné démarre ou s'arrête selon ses
    /// déclencheurs (`move_filter_activate`… `move_source_source_show`…).
    pub fn event(&mut self, w: &mut dyn World, e: &Event) {
        if let Event::Start { scene, source, name } = e {
            let find = |p: &str| self.list.iter().position(|f| f.parent == p && f.base.filter_name == *name);
            let on_scene = scene.as_deref().and_then(|sc| {
                // Un autre filtre de ce nom sur la scène arrête la recherche.
                w.filters(sc).iter().any(|(_, n, _)| n == name).then(|| find(sc))
            });
            let j = match on_scene {
                Some(j) => j,
                None => find(source),
            };
            if let Some(j) = j {
                self.start(w, j);
            }
            return;
        }
        for i in 0..self.list.len() {
            let parent = self.list[i].parent.clone();
            // Sources visées : celle de « Move Source », les deux de « Move
            // Source Swap » (sans les signaux de média).
            let (names, media) = match &self.list[i].kind {
                Kind::Source(ms) => ([ms.source_name.clone(), None], true),
                Kind::Swap(sw) => ([sw.source_name1.clone(), sw.source_name2.clone()], false),
                Kind::Value(_) | Kind::Action(_) | Kind::DirectShow(_) => ([None, None], false),
            };
            let uuids: Vec<String> = names.iter().flatten().filter_map(|n| w.source_named(n).map(|s| s.uuid)).collect();
            let target_uuid = uuids.iter().find(|u| match e {
                Event::SourceActivate(x) | Event::SourceDeactivate(x) | Event::SourceShow(x) | Event::SourceHide(x) => {
                    x == *u
                }
                Event::MediaStarted(x) | Event::MediaEnded(x) => media && x == *u,
                _ => false,
            });
            let target_uuid = target_uuid.cloned();
            let trig = match e {
                Event::Activate(u) if *u == parent => TRIGGER_ACTIVATE,
                Event::Deactivate(u) if *u == parent => TRIGGER_DEACTIVATE,
                Event::Show(u) if *u == parent => TRIGGER_SHOW,
                Event::Hide(u) if *u == parent => TRIGGER_HIDE,
                Event::SourceActivate(u) if Some(u) == target_uuid.as_ref() => TRIGGER_SOURCE_ACTIVATE,
                Event::SourceDeactivate(u) if Some(u) == target_uuid.as_ref() => TRIGGER_SOURCE_DEACTIVATE,
                Event::SourceShow(u) if Some(u) == target_uuid.as_ref() => TRIGGER_SOURCE_SHOW,
                Event::SourceHide(u) if Some(u) == target_uuid.as_ref() => TRIGGER_SOURCE_HIDE,
                Event::MediaStarted(u) if Some(u) == target_uuid.as_ref() => TRIGGER_MEDIA_STARTED,
                Event::MediaEnded(u) if Some(u) == target_uuid.as_ref() => TRIGGER_MEDIA_ENDED,
                Event::MoveMatch(u) if *u == parent => TRIGGER_MOVE_MATCH,
                Event::MoveIn(u) if *u == parent => TRIGGER_MOVE_IN,
                Event::MoveOut(u) if *u == parent => TRIGGER_MOVE_OUT,
                _ => continue,
            };
            if self.list[i].base.start_trigger == trig {
                self.start(w, i);
            }
            if self.list[i].base.stop_trigger == trig {
                self.stop(w, i);
            }
        }
    }

    /// Bouton des propriétés : « Démarrer », « Lire la transformation »,
    /// « Transformation relative ».
    pub fn click(&mut self, w: &mut dyn World, uuid: &str, key: &str) {
        let Some(i) = self.idx(uuid) else { return };
        match key {
            "move_source_start" | "move_filter_start" => self.start(w, i),
            "transform_get" => self.get_transform(w, i),
            "value_get" if matches!(self.list[i].kind, Kind::DirectShow(_)) => self.ds_get_value(w, i),
            "value_get" => self.value_get(w, i),
            "values_get" => self.value_get_all(w, i),
            "setting_refresh" => self.value_setting_refresh(w, i),
            "switch_to_relative" => {
                let bounds = self.target_bounds(w, i);
                let mut s = self.list[i].settings.clone();
                relative_settings(&mut s, bounds);
                self.list[i].settings = s.clone();
                self.update(w, i);
                let (p, u) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
                w.set_filter_settings(&p, &u, &s);
            }
            _ => {}
        }
    }

    /// Chaque image : paquets UDP reçus, puis chaque filtre avance.
    pub fn tick(&mut self, w: &mut dyn World, seconds: f32) {
        let mut packets: Vec<(u16, String)> = Vec::new();
        for u in &self.udp {
            while let Ok(p) = u.rx.try_recv() {
                packets.push((u.port, p));
            }
        }
        // Chaque paquet : les départs, puis les arrêts.
        for (port, p) in packets {
            for i in 0..self.list.len() {
                if let Some((sp, pk)) = self.list[i].base.udp_start.clone()
                    && sp == port
                    && (pk.is_empty() || pk == p)
                {
                    self.start(w, i);
                }
            }
            for i in 0..self.list.len() {
                if let Some((sp, pk)) = self.list[i].base.udp_stop.clone()
                    && sp == port
                    && (pk.is_empty() || pk == p)
                {
                    self.stop(w, i);
                }
            }
        }
        for i in 0..self.list.len() {
            match self.list[i].kind {
                Kind::Source(_) => self.source_tick(w, i, seconds),
                Kind::Value(_) => self.value_tick(w, i, seconds),
                Kind::Action(_) => self.action_tick(w, i, seconds),
                Kind::Swap(_) => self.swap_tick(w, i, seconds),
                Kind::DirectShow(_) => self.ds_tick(w, i, seconds),
            }
        }
        for a in &mut self.audio {
            a.tick(w);
        }
    }

    /// `update` du filtre.
    fn update(&mut self, w: &mut dyn World, i: usize) {
        match self.list[i].kind {
            Kind::Source(_) => self.source_update(w, i),
            Kind::Value(_) => self.value_update(w, i),
            Kind::Action(_) => self.action_update(w, i),
            Kind::Swap(_) => self.swap_update(w, i),
            Kind::DirectShow(_) => self.ds_update(w, i),
        }
    }

    // ------------------------------------------------------ Move source

    /// `move_source_update`
    fn source_update(&mut self, w: &mut dyn World, i: usize) {
        let mut s = self.eff(i);
        let name = s.get_string("source").to_owned();
        {
            let Kind::Source(ms) = &mut self.list[i].kind else { return };
            if ms.source_name.as_deref() != Some(name.as_str()) {
                // `move_source_source_changed` : le nom n'est gardé que si
                // la source existe.
                ms.source_name = w.source_named(&name).map(|_| name.clone());
                ms.item = None;
            }
        }
        self.base_update(w, i, &s);
        // Anciens réglages : rognage à plat, transformation relative.
        let mut migrated = false;
        if ["crop_left", "crop_top", "crop_right", "crop_bottom"].iter().any(|k| s.has_user_value(k)) {
            let mut o = s.get_obj("crop").cloned().unwrap_or_default();
            for k in ["left", "top", "right", "bottom"] {
                o.set_int(k, s.get_int(&format!("crop_{k}")));
                s.unset_user_value(&format!("crop_{k}"));
            }
            s.set_obj("crop", o);
            migrated = true;
        }
        if s.has_user_value("transform_relative") {
            if s.get_bool("transform_relative") {
                for k in ["pos", "scale", "bounds"] {
                    if let Some(mut o) = s.get_obj(k).cloned() {
                        o.set_string("x_sign", "+");
                        o.set_string("y_sign", "+");
                        s.set_obj(k, o);
                    }
                }
                s.set_string("rot_sign", "+");
                if let Some(mut o) = s.get_obj("crop").cloned() {
                    for k in ["left_sign", "top_sign", "right_sign", "bottom_sign"] {
                        o.set_string(k, "+");
                    }
                    s.set_obj("crop", o);
                }
            }
            s.unset_user_value("transform_relative");
            migrated = true;
        }
        if migrated {
            let mut user = self.list[i].settings.clone();
            for k in ["crop_left", "crop_top", "crop_right", "crop_bottom", "transform_relative"] {
                user.unset_user_value(k);
            }
            for k in ["crop", "pos", "scale", "bounds", "rot_sign"] {
                if let Some(it) = s.item(k).and_then(|it| it.value(obs_data::Slot::User)) {
                    user.set_value(obs_data::Slot::User, k, it.clone());
                }
            }
            self.list[i].settings = user.clone();
            let (p, u) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
            w.set_filter_settings(&p, &u, &user);
        }
        let Kind::Source(ms) = &mut self.list[i].kind else { return };
        ms.change_visibility = s.get_int("change_visibility");
        ms.curve = s.get_double("curve_match") as f32;
        ms.transform = s.get_bool("transform");
        ms.calc_relative_to(&s);
        ms.change_order = s.get_int("change_order");
        ms.order_position = s.get_int("order_position");
        ms.media_action_start = s.get_int("media_action_start");
        ms.media_time_start = s.get_int("media_action_start_time");
        ms.media_action_end = s.get_int("media_action_end");
        ms.media_time_end = s.get_int("media_action_end_time");
        ms.mute_action = s.get_int("mute_action");
        ms.audio_fade = s.get_bool("audio_fade");
        ms.audio_fade_to = s.get_double("audio_fade_percent") as f32 / 100.0;
        if self.list[i].base.start_trigger == TRIGGER_LOAD {
            self.source_start(w, i);
        }
    }

    /// Ordre changé (`CHANGE_ORDER_*`).
    fn change_order(&mut self, w: &mut dyn World, i: usize) {
        let parent = self.list[i].parent.clone();
        let Kind::Source(ms) = &self.list[i].kind else { return };
        let (Some(id), co, op) = (ms.item, ms.change_order, ms.order_position) else { return };
        if co & ORDER_RELATIVE != 0 && op != 0 {
            let step = if op > 0 { Order::Up } else { Order::Down };
            for _ in 0..op.unsigned_abs() {
                w.set_order(&parent, id, step);
            }
        } else if co & ORDER_ABSOLUTE != 0 {
            w.set_order(&parent, id, Order::Position(op as i32 as i64));
        }
    }

    /// `move_source_media_action`
    fn media_action(w: &mut dyn World, src: &str, action: i64, time: i64) {
        let play = |w: &mut dyn World| match w.media_state(src) {
            MediaState::Paused => w.media(src, MediaCmd::PlayPause(false)),
            MediaState::Playing => {}
            _ => w.media(src, MediaCmd::Restart),
        };
        match action {
            MEDIA_PLAY => play(w),
            MEDIA_PAUSE => w.media(src, MediaCmd::PlayPause(true)),
            MEDIA_STOP => w.media(src, MediaCmd::Stop),
            MEDIA_RESTART => w.media(src, MediaCmd::Restart),
            MEDIA_NEXT => w.media(src, MediaCmd::Next),
            MEDIA_PREVIOUS => w.media(src, MediaCmd::Previous),
            MEDIA_PLAY_FROM => {
                let d = w.media_duration(src);
                if time < 0 && d + time > 0 {
                    play(w);
                    w.media(src, MediaCmd::SetTime(d + time));
                } else if time >= 0 && time <= d {
                    play(w);
                    w.media(src, MediaCmd::SetTime(time));
                }
            }
            MEDIA_PAUSE_AT => {
                let d = w.media_duration(src);
                if time < 0 && d + time > 0 {
                    w.media(src, MediaCmd::SetTime(d + time));
                    w.media(src, MediaCmd::PlayPause(true));
                } else if time >= 0 && time <= d {
                    w.media(src, MediaCmd::SetTime(time));
                    w.media(src, MediaCmd::PlayPause(true));
                }
            }
            _ => {}
        }
    }

    /// `move_source_start`
    fn source_start(&mut self, w: &mut dyn World, i: usize) {
        let Some((canvas, it, src)) = self.target(w, i) else { return };
        if !self.start_internal(w, i) {
            return;
        }
        let parent = self.list[i].parent.clone();
        let co = match &self.list[i].kind {
            Kind::Source(ms) => ms.change_order,
            Kind::Value(_) | Kind::Action(_) | Kind::Swap(_) | Kind::DirectShow(_) => return,
        };
        if co & ORDER_START != 0 {
            self.change_order(w, i);
        }
        let reverse = self.list[i].base.reverse;
        let Kind::Source(ms) = &mut self.list[i].kind else { return };
        let cv = ms.change_visibility;
        if matches!(cv, VIS_SHOW_START | VIS_SHOW_START_END | VIS_TOGGLE) && !it.visible {
            w.set_visible(&parent, it.id, true);
            ms.visibility_toggled = true;
        } else {
            ms.visibility_toggled = false;
        }
        if cv == VIS_TOGGLE_START {
            w.set_visible(&parent, it.id, !it.visible);
        } else if matches!(cv, VIS_HIDE_START | VIS_HIDE_START_END) {
            w.set_visible(&parent, it.id, false);
        }
        Self::media_action(w, &src.uuid, ms.media_action_start, ms.media_time_start);
        if matches!(ms.mute_action, MUTE_MUTE_START | MUTE_MUTE_DURING) && !src.muted {
            w.set_muted(&src.uuid, true);
        } else if matches!(ms.mute_action, MUTE_UNMUTE_START | MUTE_UNMUTE_DURING) && src.muted {
            w.set_muted(&src.uuid, false);
        }
        if !reverse {
            // Valeurs relues après les changements d'ordre et de visibilité.
            let it = w
                .scene(&parent)
                .and_then(|(_, items)| items.into_iter().find(|(x, _)| x.id == it.id))
                .map_or(it, |x| x.0);
            let (pos, rot, scale, bounds, crop) = item_values(&it, canvas);
            ms.rot_from = rot;
            ms.pos_from = Vec2::new(finite(pos.x), finite(pos.y));
            ms.scale_from = Vec2::new(finite(scale.x), finite(scale.y));
            ms.bounds_from = Vec2::new(finite(bounds.x), finite(bounds.y));
            ms.crop_from = crop;
            ms.canvas_width = canvas.width;
            ms.canvas_height = canvas.height;
            let s = self.eff(i);
            let Kind::Source(ms) = &mut self.list[i].kind else { return };
            ms.calc_relative_to(&s);
            ms.audio_fade_from = w.source(&src.uuid).map_or(1.0, |s| s.volume);
        }
        let Kind::Source(ms) = &mut self.list[i].kind else { return };
        ms.midpoint = false;
    }

    /// `move_source_ended`
    fn source_ended(&mut self, w: &mut dyn World, i: usize) {
        self.ended(w, i);
        let parent = self.list[i].parent.clone();
        let Some((_, it, src)) = self.target(w, i) else { return };
        let Kind::Source(ms) = &self.list[i].kind else { return };
        let ms = ms.clone();
        match ms.change_visibility {
            VIS_HIDE_END | VIS_SHOW_START_END => w.set_visible(&parent, it.id, false),
            VIS_SHOW_END | VIS_HIDE_START_END => w.set_visible(&parent, it.id, true),
            VIS_TOGGLE_END => w.set_visible(&parent, it.id, !it.visible),
            VIS_TOGGLE if !ms.visibility_toggled => w.set_visible(&parent, it.id, false),
            _ => {}
        }
        Self::media_action(w, &src.uuid, ms.media_action_end, ms.media_time_end);
        let muted = w.source(&src.uuid).is_some_and(|s| s.muted);
        if matches!(ms.mute_action, MUTE_MUTE_END | MUTE_UNMUTE_DURING) && !muted {
            w.set_muted(&src.uuid, true);
        } else if matches!(ms.mute_action, MUTE_UNMUTE_END | MUTE_MUTE_DURING) && muted {
            w.set_muted(&src.uuid, false);
        }
        if ms.change_order & ORDER_END != 0 {
            self.change_order(w, i);
        }
    }

    /// `move_source_tick`
    fn source_tick(&mut self, w: &mut dyn World, i: usize, seconds: f32) {
        let Some(t) = self.base_tick(w, i, seconds) else { return };
        let parent = self.list[i].parent.clone();
        let Some((canvas, it, src)) = self.target(w, i) else {
            self.list[i].base.moving = false;
            return;
        };
        let Kind::Source(ms) = &mut self.list[i].kind else { return };
        if !ms.midpoint && t >= 0.5 {
            ms.midpoint = true;
            match ms.change_visibility {
                VIS_SHOW_MIDPOINT => w.set_visible(&parent, it.id, true),
                VIS_HIDE_MIDPOINT => w.set_visible(&parent, it.id, false),
                VIS_TOGGLE_MIDPOINT => w.set_visible(&parent, it.id, !it.visible),
                _ => {}
            }
            let (co, mute) = (ms.change_order, ms.mute_action);
            if co & ORDER_MIDPOINT != 0 {
                self.change_order(w, i);
            }
            let muted = w.source(&src.uuid).is_some_and(|s| s.muted);
            if mute == MUTE_MUTE_MIDPOINT && !muted {
                w.set_muted(&src.uuid, true);
            } else if mute == MUTE_UNMUTE_MIDPOINT && muted {
                w.set_muted(&src.uuid, false);
            }
        }
        let Kind::Source(ms) = &self.list[i].kind else { return };
        let ms = ms.clone();
        let ot = t.clamp(0.0, 1.0);
        if ms.audio_fade {
            w.set_volume(&src.uuid, (1.0 - ot) * ms.audio_fade_from + ot * ms.audio_fade_to);
        }
        if ms.transform {
            let pos = if ms.curve != 0.0 {
                let diff_x = (ms.pos_from.x - ms.pos_to.x).abs();
                let diff_y = (ms.pos_from.y - ms.pos_to.y).abs();
                let mut c = Vec2::new(0.5 * ms.pos_from.x + 0.5 * ms.pos_to.x, 0.5 * ms.pos_from.y + 0.5 * ms.pos_to.y);
                if c.x >= ms.canvas_width as f32 / 2.0 {
                    c.x += diff_y * ms.curve;
                } else {
                    c.x -= diff_y * ms.curve;
                }
                if c.y >= ms.canvas_height as f32 / 2.0 {
                    c.y += diff_x * ms.curve;
                } else {
                    c.y -= diff_x * ms.curve;
                }
                let bz = |a: f32, b: f32, e: f32| {
                    let q = 1.0 - t;
                    q * (q * a + t * b) + t * (q * b + t * e)
                };
                Vec2::new(bz(ms.pos_from.x, c.x, ms.pos_to.x), bz(ms.pos_from.y, c.y, ms.pos_to.y))
            } else {
                Vec2::new((1.0 - t) * ms.pos_from.x + t * ms.pos_to.x, (1.0 - t) * ms.pos_from.y + t * ms.pos_to.y)
            };
            let rot = (1.0 - t) * ms.rot_from + t * ms.rot_to;
            let scale = Vec2::new(
                (1.0 - t) * ms.scale_from.x + t * ms.scale_to.x,
                (1.0 - t) * ms.scale_from.y + t * ms.scale_to.y,
            );
            let bounds = Vec2::new(
                (1.0 - t) * ms.bounds_from.x + t * ms.bounds_to.x,
                (1.0 - t) * ms.bounds_from.y + t * ms.bounds_to.y,
            );
            let l = |a: u32, b: u32| ((1.0 - ot) * a as f32 + ot * b as f32) as i32 as u32;
            let crop = Crop {
                left: l(ms.crop_from.left, ms.crop_to.left),
                top: l(ms.crop_from.top, ms.crop_to.top),
                right: l(ms.crop_from.right, ms.crop_to.right),
                bottom: l(ms.crop_from.bottom, ms.crop_to.bottom),
            };
            w.edit_item(&parent, it.id, &mut |x| set_item_values(x, canvas, pos, rot, scale, bounds, crop));
        }
        if !self.list[i].base.moving {
            self.source_ended(w, i);
        }
    }

    /// `move_source_get_transform` : réglages repris de l'élément visé.
    fn get_transform(&mut self, w: &mut dyn World, i: usize) {
        let Some((canvas, it, _)) = self.target(w, i) else { return };
        let (pos, rot, scale, bounds, crop) = item_values(&it, canvas);
        let mut s = self.list[i].settings.clone();
        s.set_double("rot", f64::from(rot));
        s.set_string("rot_sign", " ");
        set_vec2_sign(&mut s, "pos", pos, ' ', ' ');
        set_vec2_sign(&mut s, "scale", scale, ' ', ' ');
        set_vec2_sign(&mut s, "bounds", bounds, ' ', ' ');
        set_crop_sign(&mut s, crop, [' '; 4]);
        self.list[i].settings = s.clone();
        self.update(w, i);
        let bounds = Some(it.bounds_type != obs_scene::BoundsType::None);
        let t = transform_text(&s, bounds);
        s.set_string("transform_text", &t);
        self.list[i].settings = s.clone();
        let (p, u) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        w.set_filter_settings(&p, &u, &s);
    }
}

// ------------------------------------------------------- propriétés

/// Ce que les propriétés d'un filtre de Move montrent de la collection.
#[derive(Clone, Debug, Default)]
pub struct PropsCtx {
    /// La source du filtre est une scène ou un groupe.
    pub scene: bool,
    /// Sources des éléments de la scène.
    pub items: Vec<String>,
    /// Filtres de Move de la scène puis de la source visée.
    pub move_filters: Vec<String>,
    /// Élément visé : a un cadre, est un média, a du son.
    pub target: Option<(bool, bool, bool)>,
}

/// Listes des propriétés d'un filtre posé sur `parent` et visant la
/// source `target` de sa scène : noms des filtres de Move de la scène puis
/// de la source (`prop_list_add_move_source_filter`), et ce qu'est
/// l'élément visé (cadre, média, son).
pub fn props_lists(l: &crate::model::Loaded, parent: &str, target: &str) -> (Vec<String>, Option<(bool, bool, bool)>) {
    const AUDIO: u32 = 1 << 1;
    const CONTROLLABLE_MEDIA: u32 = 1 << 13;
    let moves = |s: &Source| -> Vec<String> {
        s.filters.iter().filter(|f| is_move_filter(&f.id)).map(|f| f.name.clone()).collect()
    };
    let mut names = l.source(parent).map(moves).unwrap_or_default();
    let found = l.scenes.iter().find(|(s, _)| s.uuid == parent).and_then(|(_, scene)| {
        scene.items.iter().find_map(|it| {
            let src = l.source(&it.source_uuid).filter(|s| !target.is_empty() && s.name == target)?;
            Some((it, src))
        })
    });
    let target = found.map(|(it, src)| {
        names.extend(moves(src));
        let flags = crate::ws_requests::output_flags(&src.versioned_id);
        (it.bounds_type != obs_scene::BoundsType::None, flags & CONTROLLABLE_MEDIA != 0, flags & AUDIO != 0)
    });
    (names, target)
}

fn add_easings(p: &mut obs_properties::Property) {
    for (n, v) in [("Sans accélération", 0), ("Accélérer", 1), ("Ralentir", 2), ("Accélérer puis ralentir", 3)] {
        p.list_add_int(n, v);
    }
}

fn add_easing_functions(p: &mut obs_properties::Property) {
    for (n, v) in [
        ("Quadratique", 1),
        ("Cubique", 2),
        ("Quartique", 3),
        ("Quintique", 4),
        ("Sinusoïdale", 5),
        ("Circulaire", 6),
        ("Exponentielle", 7),
        ("Élastique", 8),
        ("Rebond", 9),
        ("Recul", 10),
    ] {
        p.list_add_int(n, v);
    }
}

fn udp_visibility(props: &mut Properties, s: &Data, trigger: &str, port: &str, packet: &str) -> bool {
    let udp = s.get_int(trigger) == i64::from(TRIGGER_UDP);
    let mut changed = false;
    for k in [port, packet] {
        if let Some(p) = props.get_mut(k)
            && p.visible() != udp
        {
            p.set_visible(udp);
            changed = true;
        }
    }
    changed
}

/// Déclencheurs de départ : tous ; `stop` : ceux d'arrêt (sans « Load »).
/// `source` : ceux de la source visée et de son média aussi.
fn add_triggers(p: &mut obs_properties::Property, stop: bool, source: bool) {
    let none = if stop {
        "Aucun : arrêt seulement à la fin du mouvement ou quand ce filtre est désactivé"
    } else {
        "Aucun : pas de départ automatique, utiliser un raccourci ou le mouvement suivant"
    };
    let mut list: Vec<(&str, u32)> = vec![
        (none, TRIGGER_NONE),
        ("Activation : quand ce filtre devient visible dans le rendu final", TRIGGER_ACTIVATE),
        ("Désactivation : quand ce filtre cesse d'être visible dans le rendu final", TRIGGER_DEACTIVATE),
        ("Affichage : quand ce filtre est affiché n'importe où", TRIGGER_SHOW),
        ("Masquage : quand ce filtre n'est plus affiché nulle part", TRIGGER_HIDE),
        ("Activer : quand l'œil devant ce filtre est activé", TRIGGER_ENABLE),
    ];
    let sources = [
        ("Activation de la source : quand la source devient visible dans le rendu final", TRIGGER_SOURCE_ACTIVATE),
        (
            "Désactivation de la source : quand la source cesse d'être visible dans le rendu final",
            TRIGGER_SOURCE_DEACTIVATE,
        ),
        ("Affichage de la source : quand la source est affichée n'importe où", TRIGGER_SOURCE_SHOW),
        ("Masquage de la source : quand la source n'est plus affichée nulle part", TRIGGER_SOURCE_HIDE),
        ("Média démarré : quand le média de la source commence", TRIGGER_MEDIA_STARTED),
        ("Média terminé : quand la lecture du média de la source se termine", TRIGGER_MEDIA_ENDED),
    ];
    if source {
        list.extend(sources);
    }
    if !stop {
        list.push(("Chargement : quand ce filtre est chargé ou modifié", TRIGGER_LOAD));
    }
    list.extend([
        ("Move apparié : la source est dans les deux scènes d'une transition Move", TRIGGER_MOVE_MATCH),
        ("Move entrant : la source n'est que dans la nouvelle scène d'une transition Move", TRIGGER_MOVE_IN),
        ("Move sortant : la source n'est que dans l'ancienne scène d'une transition Move", TRIGGER_MOVE_OUT),
        ("UDP : quand un paquet UDP arrive sur le port indiqué", TRIGGER_UDP),
    ]);
    for (n, v) in list {
        p.list_add_int(n, i64::from(v));
    }
}

fn add_media_actions(p: &mut obs_properties::Property) {
    for (n, v) in [
        ("Aucune", MEDIA_NONE),
        ("Lecture", MEDIA_PLAY),
        ("Pause", MEDIA_PAUSE),
        ("Arrêt", MEDIA_STOP),
        ("Relancer", MEDIA_RESTART),
        ("Suivant", MEDIA_NEXT),
        ("Précédent", MEDIA_PREVIOUS),
        ("Lire depuis", MEDIA_PLAY_FROM),
        ("Pause à", MEDIA_PAUSE_AT),
    ] {
        p.list_add_int(n, v);
    }
}

/// `move_source_properties`
pub fn source_properties(ctx: &PropsCtx) -> Properties {
    let mut ppts = Properties::new();
    if !ctx.scene {
        if let Some(p) =
            ppts.add_text("warning", "Ce filtre ne marche que sur les scènes et les groupes", TextType::Info)
        {
            p.text_set_info_type(TextInfoType::Warning);
        }
        ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
        return ppts;
    }
    let mut g = Properties::new();
    if let Some(p) = g.add_list("source", "Source", ComboType::List, ComboFormat::String) {
        for n in &ctx.items {
            p.list_add_string(n, n);
        }
    }
    if let Some(p) = g.add_int("start_delay", "Délai de départ", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    let mut d = Properties::new();
    if let Some(p) = d.add_int("duration", "", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    g.add_group("custom_duration", "Durée personnalisée", GroupType::Checkable, d);
    if let Some(p) = g.add_int("end_delay", "Délai de fin", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    if let Some(p) = g.add_list("easing_match", "Accélération", ComboType::List, ComboFormat::Int) {
        add_easings(p);
    }
    if let Some(p) = g.add_list("easing_function_match", "Fonction d'accélération", ComboType::List, ComboFormat::Int)
    {
        add_easing_functions(p);
    }
    ppts.add_group("general", "Général", GroupType::Normal, g);

    let mut g = Properties::new();
    let bounds = ctx.target.map(|t| t.0);
    if let Some(p) = g.add_text("transform_text", "Transformation", TextType::Default) {
        p.set_modified_callback(move |_, _, s| transform_text_changed(s, bounds));
    }
    g.add_button("transform_get", "Lire la transformation", |_, _| true);
    g.add_button("switch_to_relative", "Transformation relative", |_, _| true);
    g.add_float_slider("curve_match", "Courbe", -2.0, 2.0, 0.01);
    ppts.add_group("transform", "Transformation", GroupType::Checkable, g);

    let mut g = Properties::new();
    if let Some(p) = g.add_list("change_visibility", "Visibilité", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Sans changement", VIS_NONE),
            ("Afficher au début du mouvement", VIS_SHOW_START),
            ("Afficher à la fin du mouvement", VIS_SHOW_END),
            ("Afficher pendant le mouvement", VIS_SHOW_START_END),
            ("Masquer au début du mouvement", VIS_HIDE_START),
            ("Masquer à la fin du mouvement", VIS_HIDE_END),
            ("Masquer pendant le mouvement", VIS_HIDE_START_END),
            ("Basculer", VIS_TOGGLE),
            ("Basculer au début du mouvement", VIS_TOGGLE_START),
            ("Basculer à la fin du mouvement", VIS_TOGGLE_END),
            ("Afficher à mi-mouvement", VIS_SHOW_MIDPOINT),
            ("Masquer à mi-mouvement", VIS_HIDE_MIDPOINT),
            ("Basculer à mi-mouvement", VIS_TOGGLE_MIDPOINT),
        ] {
            p.list_add_int(n, v);
        }
    }
    if let Some(p) = g.add_list("change_order", "Ordre", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Sans changement", ORDER_NONE),
            ("Au début, absolu", ORDER_START | ORDER_ABSOLUTE),
            ("À mi-mouvement, absolu", ORDER_MIDPOINT | ORDER_ABSOLUTE),
            ("À la fin, absolu", ORDER_END | ORDER_ABSOLUTE),
            ("Au début, relatif", ORDER_START | ORDER_RELATIVE),
            ("À mi-mouvement, relatif", ORDER_MIDPOINT | ORDER_RELATIVE),
            ("À la fin, relatif", ORDER_END | ORDER_RELATIVE),
        ] {
            p.list_add_int(n, v);
        }
    }
    g.add_int("order_position", "Écart / position", -1000, 1000, 1);
    ppts.add_group("visibility_order", "Visibilité et ordre", GroupType::Normal, g);

    let (media, audio) = ctx.target.map_or((false, false), |t| (t.1, t.2));
    let mut g = Properties::new();
    if let Some(p) = g.add_list("media_action_start", "Action au début", ComboType::List, ComboFormat::Int) {
        add_media_actions(p);
    }
    if let Some(p) = g.add_int("media_action_start_time", "Temps", -1_000_000, 1_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    if let Some(p) = g.add_list("media_action_end", "Action à la fin", ComboType::List, ComboFormat::Int) {
        add_media_actions(p);
    }
    if let Some(p) = g.add_int("media_action_end_time", "Temps", -1_000_000, 1_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    if let Some(p) = ppts.add_group("media_action", "Média", GroupType::Normal, g) {
        p.set_visible(media);
    }

    let mut g = Properties::new();
    if let Some(p) = g.add_list("mute_action", "Sourdine", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Aucune", MUTE_NONE),
            ("Couper au début", MUTE_MUTE_START),
            ("Couper à mi-mouvement", MUTE_MUTE_MIDPOINT),
            ("Couper à la fin", MUTE_MUTE_END),
            ("Rétablir au début", MUTE_UNMUTE_START),
            ("Rétablir à mi-mouvement", MUTE_UNMUTE_MIDPOINT),
            ("Rétablir à la fin", MUTE_UNMUTE_END),
            ("Couper pendant : coupé au début, rétabli à la fin", MUTE_MUTE_DURING),
            ("Rétablir pendant : rétabli au début, coupé à la fin", MUTE_UNMUTE_DURING),
        ] {
            p.list_add_int(n, v);
        }
    }
    let mut f = Properties::new();
    if let Some(p) = f.add_float_slider("audio_fade_percent", "", 0.0, 100.0, 1.0) {
        p.float_set_suffix(Some("%"));
    }
    g.add_group("audio_fade", "Fondu", GroupType::Checkable, f);
    if let Some(p) = ppts.add_group("audio_action", "Son", GroupType::Normal, g) {
        p.set_visible(audio);
    }

    let mut g = Properties::new();
    g.add_bool("enabled_match_moving", "Filtre activé seulement pendant le mouvement");
    if let Some(p) = g.add_list("start_trigger", "Déclencheur de départ", ComboType::List, ComboFormat::Int) {
        add_triggers(p, false, true);
        p.set_modified_callback(|props, _, s| {
            udp_visibility(props, s, "start_trigger", "start_trigger_udp_port", "start_trigger_udp_packet")
        });
    }
    // Port et paquet UDP : au premier niveau, comme dans le plugin.
    ppts.add_int("start_trigger_udp_port", "Port UDP", 1, 65535, 1);
    ppts.add_text("start_trigger_udp_packet", "Paquet UDP", TextType::Default);
    if let Some(p) = g.add_list("stop_trigger", "Déclencheur d'arrêt", ComboType::List, ComboFormat::Int) {
        add_triggers(p, true, true);
        p.set_modified_callback(|props, _, s| {
            udp_visibility(props, s, "stop_trigger", "stop_trigger_udp_port", "stop_trigger_udp_packet")
        });
    }
    ppts.add_int("stop_trigger_udp_port", "Port UDP", 1, 65535, 1);
    ppts.add_text("stop_trigger_udp_packet", "Paquet UDP", TextType::Default);
    for (k, label) in [("simultaneous_move", "Mouvement simultané"), ("next_move", "Mouvement suivant")] {
        if let Some(p) = g.add_list(k, label, ComboType::List, ComboFormat::String) {
            p.list_add_string("Aucun", "");
            if k == "next_move" {
                p.list_add_string("Inverser", NEXT_MOVE_REVERSE);
            }
            for n in &ctx.move_filters {
                p.list_add_string(n, n);
            }
        }
    }
    if let Some(p) = g.add_list("next_move_on", "Mouvement suivant lancé", ComboType::List, ComboFormat::Int) {
        p.list_add_int("À la fin du mouvement", NEXT_MOVE_ON_END);
        p.list_add_int("Par le raccourci", NEXT_MOVE_ON_HOTKEY);
    }
    g.add_button("move_source_start", "Démarrer", |_, _| true);
    ppts.add_group("actions", "Actions", GroupType::Normal, g);
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

/// `move_filter_properties` : le bloc commun des filtres de Move (sauf
/// « Move Source », qui le range dans ses groupes). `moves` : filtres de
/// Move de la source du filtre.
fn filter_properties(ppts: &mut Properties, moves: &[String]) {
    if let Some(p) = ppts.add_int("start_delay", "Délai de départ", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    let mut d = Properties::new();
    if let Some(p) = d.add_int("duration", "", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    ppts.add_group("custom_duration", "Durée personnalisée", GroupType::Checkable, d);
    if let Some(p) = ppts.add_int("end_delay", "Délai de fin", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    if let Some(p) = ppts.add_list("easing_match", "Accélération", ComboType::List, ComboFormat::Int) {
        add_easings(p);
    }
    if let Some(p) =
        ppts.add_list("easing_function_match", "Fonction d'accélération", ComboType::List, ComboFormat::Int)
    {
        add_easing_functions(p);
    }
    trigger_properties(ppts, moves);
}

/// La fin de `move_filter_properties` : déclencheurs, mouvements
/// simultané et suivant, bouton « Démarrer ».
fn trigger_properties(ppts: &mut Properties, moves: &[String]) {
    ppts.add_bool("enabled_match_moving", "Filtre activé seulement pendant le mouvement");
    if let Some(p) = ppts.add_list("start_trigger", "Déclencheur de départ", ComboType::List, ComboFormat::Int) {
        add_triggers(p, false, false);
        p.set_modified_callback(|props, _, s| {
            udp_visibility(props, s, "start_trigger", "start_trigger_udp_port", "start_trigger_udp_packet")
        });
    }
    ppts.add_int("start_trigger_udp_port", "Port UDP", 1, 65535, 1);
    ppts.add_text("start_trigger_udp_packet", "Paquet UDP", TextType::Default);
    if let Some(p) = ppts.add_list("stop_trigger", "Déclencheur d'arrêt", ComboType::List, ComboFormat::Int) {
        add_triggers(p, true, false);
        p.set_modified_callback(|props, _, s| {
            udp_visibility(props, s, "stop_trigger", "stop_trigger_udp_port", "stop_trigger_udp_packet")
        });
    }
    ppts.add_int("stop_trigger_udp_port", "Port UDP", 1, 65535, 1);
    ppts.add_text("stop_trigger_udp_packet", "Paquet UDP", TextType::Default);
    for (k, label) in [("simultaneous_move", "Mouvement simultané"), ("next_move", "Mouvement suivant")] {
        if let Some(p) = ppts.add_list(k, label, ComboType::List, ComboFormat::String) {
            p.list_add_string("Aucun", "");
            if k == "next_move" {
                p.list_add_string("Inverser", NEXT_MOVE_REVERSE);
            }
            for n in moves {
                p.list_add_string(n, n);
            }
        }
    }
    if let Some(p) = ppts.add_list("next_move_on", "Mouvement suivant lancé", ComboType::List, ComboFormat::Int) {
        p.list_add_int("À la fin du mouvement", NEXT_MOVE_ON_END);
        p.list_add_int("Par le raccourci", NEXT_MOVE_ON_HOTKEY);
    }
    ppts.add_button("move_filter_start", "Démarrer", |_, _| true);
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
}

#[cfg(test)]
mod tests;
