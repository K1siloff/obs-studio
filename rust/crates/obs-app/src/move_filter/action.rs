//! « Move Action » de Move (`move-action-filter.c`) : une action quand le
//! mouvement démarre et une autre quand il finit (sortie de l'interface,
//! raccourci, visibilité d'un élément, filtre, sourdine, piste audio,
//! réglage, paquet UDP, requête ou événement obs-websocket). Le filtre
//! laisse passer l'image et le son.
//!
//! Comme le module (`obs_queue_task(OBS_TASK_UI, …)`), les actions sont
//! mises en file pendant le passage des filtres et jouées ensuite par
//! l'application ([`MoveFilters::take_actions`]).

use super::*;
use obs_properties::{ListValue, PropertyKind, PropertyType};

pub const ACTION_ID: &str = "move_action_filter";
pub const AUDIO_ACTION_ID: &str = "move_audio_action_filter";
pub const ACTION_NAME: &str = "Move Action";

pub const ACTION_NONE: i64 = 0;
pub const ACTION_FRONTEND: i64 = 1;
pub const ACTION_SOURCE_HOTKEY: i64 = 2;
pub const ACTION_SOURCE_VISIBILITY: i64 = 3;
pub const ACTION_FILTER_ENABLE: i64 = 4;
pub const ACTION_FRONTEND_HOTKEY: i64 = 5;
pub const ACTION_SOURCE_MUTE: i64 = 6;
pub const ACTION_SOURCE_AUDIO_TRACK: i64 = 7;
pub const ACTION_SETTING: i64 = 8;
pub const ACTION_UDP_PACKET: i64 = 9;
pub const ACTION_WEBSOCKET_REQUEST: i64 = 10;
pub const ACTION_WEBSOCKET_EVENT: i64 = 11;

pub const ENABLE: i64 = 0;
pub const DISABLE: i64 = 1;
pub const TOGGLE: i64 = 2;

pub const DURATION_CUSTOM: u8 = 0;
pub const DURATION_TRANSITION: u8 = 1;
pub const DURATION_INFINITE: u8 = 2;

// `enum obs_property_type`
const PROP_BOOL: i64 = PropertyType::Bool.to_int() as i64;
const PROP_INT: i64 = PropertyType::Int.to_int() as i64;
const PROP_FLOAT: i64 = PropertyType::Float.to_int() as i64;
const PROP_TEXT: i64 = PropertyType::Text.to_int() as i64;
const PROP_PATH: i64 = PropertyType::Path.to_int() as i64;
const PROP_COLOR: i64 = PropertyType::Color.to_int() as i64;
const PROP_BUTTON: i64 = PropertyType::Button.to_int() as i64;
const PROP_GROUP: i64 = PropertyType::Group.to_int() as i64;
const PROP_COLOR_ALPHA: i64 = PropertyType::ColorAlpha.to_int() as i64;

pub(super) fn is_action_filter(id: &str) -> bool {
    id == ACTION_ID || id == AUDIO_ACTION_ID
}

/// `move_filter_defaults` : rien de plus que le socle.
pub fn action_defaults(s: &mut Data) {
    base_defaults(s);
}

/// Actions qui visent une source par son nom.
fn uses_source(action: i64) -> bool {
    matches!(
        action,
        ACTION_SOURCE_HOTKEY | ACTION_FILTER_ENABLE | ACTION_SOURCE_MUTE | ACTION_SOURCE_AUDIO_TRACK | ACTION_SETTING
    )
}

fn is_hotkey(action: i64) -> bool {
    action == ACTION_SOURCE_HOTKEY || action == ACTION_FRONTEND_HOTKEY
}

/// `struct move_action_action`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Action {
    pub action: i64,
    pub canvas_name: Option<String>,
    pub scene_name: Option<String>,
    pub sceneitem_name: Option<String>,
    pub source_name: Option<String>,
    pub filter_name: Option<String>,
    pub setting_name: Option<String>,
    pub hotkey_name: Option<String>,
    pub request_name: Option<String>,
    pub event_name: Option<String>,
    pub setting_type: i64,
    pub frontend_action: i64,
    pub enable: i64,
    pub audio_track: i64,
    pub value_string: Option<String>,
    pub value_int: i64,
    pub value_float: f64,
    pub udp_host: Option<String>,
    pub udp_port: i32,
    pub udp_packet: Option<String>,
    /// `obs_data_create_from_json` (`None` : JSON illisible).
    pub data: Option<Data>,
}

/// `struct move_action_info`
#[derive(Clone, Debug, Default)]
pub struct MoveAction {
    pub duration_type: u8,
    pub start_action: Action,
    pub end_action: Action,
    pub start: bool,
}

/// Action mise en file par un filtre (`obs_queue_task`).
#[derive(Clone, Debug, PartialEq)]
pub enum Queued {
    /// `move_action_execute`
    Execute { filter: String, action: Action },
    /// `move_action_hotkey_end` : le raccourci de l'action de départ est
    /// relâché à la fin du mouvement.
    HotkeyEnd { filter: String, action: Action },
}

/// Ce que l'application fait elle-même pour une action.
#[derive(Clone, Debug, PartialEq)]
pub enum External {
    /// `obs_frontend_*` : 1 à 14, dans l'ordre de la liste.
    Frontend(i64),
    /// `obs_hotkey_trigger_routed_callback` du premier raccourci de ce nom
    /// enregistré par la source `source` (`None` : par l'interface).
    Hotkey { source: Option<String>, name: String, pressed: bool },
    /// `obs_property_button_clicked` d'un bouton de la source (uuid) ou de
    /// l'un de ses filtres (uuid).
    Button { source: String, filter: Option<String>, name: String },
    /// `obs_websocket_call_request`
    Request { name: String, data: Option<Data> },
    /// `obs_websocket_vendor_emit_event`, vendeur « move ».
    Event { name: String, data: Option<Data> },
}

/// Action d'un côté après les reprises d'anciens réglages
/// (`frontend_action` ou `hotkey` sans action).
fn migrated(s: &Data, p: &str) -> (i64, bool) {
    let k = |n: &str| format!("{p}{n}");
    let mut action = s.get_int(&k("action"));
    let mut changed = false;
    if action == ACTION_NONE && s.get_int(&k("frontend_action")) != 0 {
        action = ACTION_FRONTEND;
        changed = true;
    }
    if action == ACTION_NONE && !s.get_string(&k("hotkey")).is_empty() {
        action = ACTION_SOURCE_HOTKEY;
        changed = true;
    }
    (action, changed)
}

/// Un côté de `move_action_update` : `p` vaut "" ou "end_".
fn load_action(a: &mut Action, s: &Data, p: &str, action: i64) {
    let k = |n: &str| format!("{p}{n}");
    let text = |n: &str| s.get_string(&k(n)).to_owned();
    a.frontend_action = s.get_int(&k("frontend_action"));
    a.audio_track = s.get_int(&k("audio_track"));
    a.action = action;
    a.source_name = uses_source(action).then(|| text("source"));
    a.hotkey_name = is_hotkey(action).then(|| text("hotkey"));
    if action == ACTION_UDP_PACKET {
        a.udp_host = Some(text("udp_host"));
        a.udp_port = s.get_int(&k("udp_port")) as i32;
        a.udp_packet = Some(text("udp_packet"));
    } else {
        a.udp_host = None;
        a.udp_packet = None;
    }
    a.request_name = (action == ACTION_WEBSOCKET_REQUEST).then(|| text("request"));
    a.event_name = (action == ACTION_WEBSOCKET_EVENT).then(|| text("event"));
    a.data = if action == ACTION_WEBSOCKET_REQUEST || action == ACTION_WEBSOCKET_EVENT {
        let d = Data::from_json(s.get_string(&k("data"))).ok();
        if action == ACTION_WEBSOCKET_EVENT { Some(d.unwrap_or_default()) } else { d }
    } else {
        None
    };
    a.filter_name = (action == ACTION_FILTER_ENABLE || action == ACTION_SETTING).then(|| text("filter"));
    if action == ACTION_SETTING {
        a.setting_name = Some(text("setting"));
        a.setting_type = s.get_int(&k("setting_type"));
        let color = a.setting_type == PROP_COLOR || a.setting_type == PROP_COLOR_ALPHA;
        a.value_int = s.get_int(&k(if color { "value_color" } else { "value_int" }));
        a.value_float = s.get_double(&k("value_double"));
        a.value_string = (a.setting_type == PROP_TEXT || a.setting_type == PROP_PATH).then(|| text("value_string"));
    } else if a.setting_name.is_some() {
        a.setting_name = None;
        a.value_string = None;
    }
    if action == ACTION_SOURCE_VISIBILITY {
        a.canvas_name = Some(text("canvas"));
        a.scene_name = Some(text("scene"));
        a.sceneitem_name = Some(text("sceneitem"));
    } else {
        a.canvas_name = None;
        a.scene_name = None;
        a.sceneitem_name = None;
    }
    a.enable = s.get_int(&k("enable"));
}

/// `move_action_source_rename` : les noms de scène, d'élément et de
/// source des deux actions suivent un renommage. Vrai si les réglages
/// ont changé.
pub fn rename_in_settings(s: &mut Data, old: &str, new: &str) -> bool {
    let mut changed = false;
    for p in ["", "end_"] {
        let (action, _) = migrated(s, p);
        let mut keys: Vec<&str> = Vec::new();
        if action == ACTION_SOURCE_VISIBILITY {
            keys.extend(["scene", "sceneitem"]);
        }
        if uses_source(action) {
            keys.push("source");
        }
        for n in keys {
            let k = format!("{p}{n}");
            if s.get_string(&k) == old {
                s.set_string(&k, new);
                changed = true;
            }
        }
    }
    changed
}

/// Élément `name` de la scène ou du groupe `scene`, cherché aussi un
/// niveau dans ses groupes (`obs_scene_find_source_recursive`) : scène
/// ou groupe qui le contient, identifiant, visibilité.
pub(super) fn find_item(w: &dyn World, scene: &str, name: &str) -> Option<(String, i64, bool)> {
    let (_, items) = w.scene(scene)?;
    for (it, s) in &items {
        if s.name == name {
            return Some((scene.to_owned(), it.id, it.visible));
        }
        if s.id == "group"
            && let Some((_, inner)) = w.scene(&s.uuid)
            && let Some((c, _)) = inner.iter().find(|(_, x)| x.name == name)
        {
            return Some((s.uuid.clone(), c.id, c.visible));
        }
    }
    None
}

/// Nouvel état d'un interrupteur (`MOVE_ACTION_ENABLE`, `_DISABLE`,
/// `_TOGGLE`) ; `None` : rien à changer.
fn switch(enable: i64, on: bool) -> Option<bool> {
    match enable {
        TOGGLE => Some(!on),
        ENABLE if !on => Some(true),
        DISABLE if on => Some(false),
        _ => None,
    }
}

/// Paquet UDP envoyé (`move_action_execute`, `MOVE_ACTION_UDP_PACKET`) :
/// hôte « 127.0.0.1 », port 3000 et paquet « move-action » par défaut.
pub fn send_udp(host: Option<&str>, port: i32, packet: Option<&str>) {
    use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
    let host = host.filter(|h| !h.is_empty()).unwrap_or("127.0.0.1");
    let port = if port != 0 { port as u16 } else { 3000 };
    let packet = packet.filter(|p| !p.is_empty()).unwrap_or("move-action");
    // `gethostbyname` : la première adresse IPv4.
    let Some(addr) = (host, port).to_socket_addrs().ok().and_then(|mut a| a.find(SocketAddr::is_ipv4)) else {
        return;
    };
    if let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) {
        let _ = sock.send_to(packet.as_bytes(), addr);
    }
}

/// `move_action_execute` : ce qui passe par la collection est fait ici,
/// le reste est rendu à l'application. `reverse` : sens du mouvement au
/// moment de l'action.
pub fn execute(w: &mut dyn World, a: &Action, reverse: bool) -> Option<External> {
    let name = |o: &Option<String>| o.clone().filter(|n| !n.is_empty());
    match a.action {
        ACTION_SOURCE_HOTKEY => {
            let (hotkey, source) = (name(&a.hotkey_name)?, name(&a.source_name)?);
            Some(External::Hotkey { source: Some(source), name: hotkey, pressed: !reverse })
        }
        ACTION_FRONTEND_HOTKEY => {
            Some(External::Hotkey { source: None, name: name(&a.hotkey_name)?, pressed: !reverse })
        }
        ACTION_FRONTEND => (1..=14).contains(&a.frontend_action).then_some(External::Frontend(a.frontend_action)),
        ACTION_SOURCE_VISIBILITY => {
            let (scene, item) = (name(&a.scene_name)?, name(&a.sceneitem_name)?);
            let sc = w.source_named(&scene)?;
            let (at, id, visible) = find_item(w, &sc.uuid, &item)?;
            if let Some(v) = switch(a.enable, visible) {
                w.set_visible(&at, id, v);
            }
            None
        }
        ACTION_FILTER_ENABLE => {
            let (source, filter) = (name(&a.source_name)?, name(&a.filter_name)?);
            let src = w.source_named(&source)?;
            let (f, ..) = w.filters(&src.uuid).into_iter().find(|(_, n, _)| *n == filter)?;
            if let Some(v) = switch(a.enable, w.filter_enabled(&src.uuid, &f)) {
                w.set_filter_enabled(&src.uuid, &f, v);
            }
            None
        }
        ACTION_SOURCE_MUTE => {
            let src = w.source_named(&name(&a.source_name)?)?;
            if let Some(v) = switch(a.enable, src.muted) {
                w.set_muted(&src.uuid, v);
            }
            None
        }
        ACTION_SOURCE_AUDIO_TRACK => {
            if a.audio_track == 0 {
                return None;
            }
            let src = w.source_named(&name(&a.source_name)?)?;
            let mixers = w.mixers(&src.uuid);
            let next = if a.audio_track < 0 {
                const ALL: u32 = 0x3f;
                match a.enable {
                    TOGGLE => Some(mixers ^ ALL),
                    ENABLE if mixers != ALL => Some(ALL),
                    DISABLE if mixers != 0 => Some(0),
                    _ => None,
                }
            } else {
                let map = 1u32.wrapping_shl((a.audio_track - 1) as u32);
                let on = mixers & map != 0;
                switch(a.enable, on).map(|v| if v { mixers.wrapping_add(map) } else { mixers.wrapping_sub(map) })
            };
            if let Some(m) = next {
                w.set_mixers(&src.uuid, m);
            }
            None
        }
        ACTION_SETTING => setting(w, a),
        ACTION_UDP_PACKET => {
            send_udp(a.udp_host.as_deref(), a.udp_port, a.udp_packet.as_deref());
            None
        }
        ACTION_WEBSOCKET_REQUEST => {
            Some(External::Request { name: a.request_name.clone().unwrap_or_default(), data: a.data.clone() })
        }
        ACTION_WEBSOCKET_EVENT => {
            Some(External::Event { name: a.event_name.clone().unwrap_or_default(), data: a.data.clone() })
        }
        _ => None,
    }
}

/// Écriture dans les réglages de la cible.
type Write = Box<dyn FnOnce(&mut Data)>;

/// `MOVE_ACTION_SETTING` : le réglage de la source, ou du filtre nommé
/// s'il existe, prend la valeur ; un bouton est cliqué.
fn setting(w: &mut dyn World, a: &Action) -> Option<External> {
    let source = a.source_name.clone().filter(|n| !n.is_empty())?;
    let src = w.source_named(&source)?;
    let filter = a
        .filter_name
        .as_deref()
        .filter(|n| !n.is_empty())
        .and_then(|n| w.filters(&src.uuid).into_iter().find(|(_, x, _)| x == n).map(|(u, ..)| u));
    let key = a.setting_name.clone().unwrap_or_default();
    let target = w.value_target(&src.uuid, filter.as_deref(), false)?;
    let s = target.settings;
    let mut write: Option<Write> = None;
    match a.setting_type {
        PROP_BOOL => {
            if let Some(v) = switch(a.enable, s.get_bool(&key)) {
                let k = key.clone();
                write = Some(Box::new(move |d| d.set_bool(&k, v)));
            }
        }
        PROP_TEXT | PROP_PATH => {
            if let Some(v) = a.value_string.clone()
                && s.get_string(&key) != v
            {
                let k = key.clone();
                write = Some(Box::new(move |d| d.set_string(&k, &v)));
            }
        }
        PROP_INT | PROP_COLOR | PROP_COLOR_ALPHA => {
            if s.get_int(&key) != a.value_int {
                let (k, v) = (key.clone(), a.value_int);
                write = Some(Box::new(move |d| d.set_int(&k, v)));
            }
        }
        PROP_FLOAT => {
            if s.get_double(&key) != a.value_float {
                let (k, v) = (key.clone(), a.value_float);
                write = Some(Box::new(move |d| d.set_double(&k, v)));
            }
        }
        PROP_BUTTON => return Some(External::Button { source: src.uuid, filter, name: key }),
        _ => {}
    }
    if let Some(f) = write {
        let mut f = Some(f);
        w.edit_value_target(&src.uuid, filter.as_deref(), &mut |d| {
            if let Some(f) = f.take() {
                f(d);
            }
        });
    }
    None
}

impl MoveFilters {
    fn ma(&mut self, i: usize) -> Option<&mut MoveAction> {
        match &mut self.list[i].kind {
            Kind::Action(a) => Some(a),
            _ => None,
        }
    }

    /// Actions en attente, dans l'ordre où les filtres les ont posées.
    pub fn take_actions(&mut self) -> Vec<Queued> {
        std::mem::take(&mut self.actions)
    }

    /// Sens du mouvement du filtre `uuid` à cet instant.
    pub fn reverse_of(&self, uuid: &str) -> bool {
        self.list.iter().find(|f| f.uuid == uuid).is_some_and(|f| f.base.reverse)
    }

    fn queue(&mut self, i: usize, end: bool) {
        let filter = self.list[i].uuid.clone();
        let Some(a) = self.ma(i) else { return };
        let action = if end { a.end_action.clone() } else { a.start_action.clone() };
        self.actions.push(Queued::Execute { filter, action });
    }

    /// `move_action_update`
    pub(super) fn action_update(&mut self, w: &mut dyn World, i: usize) {
        let mut s = self.eff(i);
        let mut user = self.list[i].settings.clone();
        let mut write = false;
        let duration_type = s.get_int("duration_type") as u8;
        let custom = duration_type == DURATION_CUSTOM;
        if !user.has_user_value("custom_duration") || user.get_bool("custom_duration") != custom {
            user.set_bool("custom_duration", custom);
            write = true;
        }
        s.set_bool("custom_duration", custom);
        self.base_update(w, i, &s);
        let mut actions = [0; 2];
        for (side, p) in ["", "end_"].into_iter().enumerate() {
            let (action, changed) = migrated(&s, p);
            if changed {
                let k = format!("{p}action");
                s.set_int(&k, action);
                user.set_int(&k, action);
                write = true;
            }
            actions[side] = action;
        }
        let Some(a) = self.ma(i) else { return };
        a.duration_type = duration_type;
        load_action(&mut a.start_action, &s, "", actions[0]);
        load_action(&mut a.end_action, &s, "end_", actions[1]);
        if write {
            self.write_settings(w, i, &user);
        }
    }

    /// `move_action_start`
    pub(super) fn action_start(&mut self, w: &mut dyn World, i: usize) {
        if !self.start_internal(w, i) {
            return;
        }
        if let Some(a) = self.ma(i) {
            a.start = true;
        }
    }

    /// `move_action_tick`
    pub(super) fn action_tick(&mut self, w: &mut dyn World, i: usize, mut seconds: f32) {
        let (parent, uuid) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        if self.ma(i).is_some_and(|a| a.duration_type == DURATION_INFINITE) {
            let enabled = w.filter_enabled(&parent, &uuid);
            if self.list[i].base.enabled != enabled {
                let b = &self.list[i].base;
                if enabled && (b.start_trigger == TRIGGER_ENABLE || (b.enabled_match_moving && !b.moving)) {
                    self.start(w, i);
                }
                if enabled && self.list[i].base.stop_trigger == TRIGGER_ENABLE {
                    self.stop(w, i);
                    self.queue(i, true);
                    self.ended(w, i);
                }
                self.list[i].base.enabled = enabled;
            }
            let b = &self.list[i].base;
            if b.enabled_match_moving && enabled != b.moving {
                if enabled {
                    self.start(w, i);
                } else {
                    self.stop(w, i);
                    self.queue(i, true);
                    self.ended(w, i);
                }
            }
            let b = &mut self.list[i].base;
            b.running_duration = (b.start_delay + b.duration / 2) as f32 / 1000.0;
            seconds = 0.0;
        }
        if self.base_tick(w, i, seconds).is_none() {
            return;
        }
        if let Some(a) = self.ma(i)
            && a.start
        {
            a.start = false;
            self.queue(i, false);
        }
        if !self.list[i].base.moving {
            let filter = self.list[i].uuid.clone();
            if let Some(a) = self.ma(i)
                && is_hotkey(a.start_action.action)
            {
                let action = a.start_action.clone();
                self.actions.push(Queued::HotkeyEnd { filter, action });
            }
            self.queue(i, true);
            self.ended(w, i);
        }
    }
}

/// `move_action_hotkey_end` : le raccourci de l'action de départ, relâché
/// (ou appuyé si le mouvement repart à l'envers).
pub fn hotkey_end(a: &Action, reverse: bool) -> Option<External> {
    let name = a.hotkey_name.clone().filter(|n| !n.is_empty())?;
    let source = match a.action {
        ACTION_SOURCE_HOTKEY => Some(a.source_name.clone().filter(|n| !n.is_empty())?),
        ACTION_FRONTEND_HOTKEY => None,
        _ => return None,
    };
    Some(External::Hotkey { source, name, pressed: reverse })
}

// ------------------------------------------------------- propriétés

/// Ce qu'un côté (départ ou fin) des propriétés lit de la collection,
/// d'après ses réglages.
#[derive(Clone, Debug, Default)]
pub struct ActionSide {
    /// Scènes du canevas choisi (`obs_canvas_enum_scenes`) ; `None` : pas
    /// de canevas de ce nom.
    pub canvas_scenes: Option<Vec<String>>,
    /// Sources des éléments de la scène ou du groupe choisi.
    pub items: Vec<String>,
    /// La source choisie existe.
    pub source: bool,
    /// Ses filtres.
    pub filters: Vec<String>,
    /// Propriétés du filtre choisi, sinon de la source.
    pub props: Option<Properties>,
    /// Raccourcis de la source : description, nom.
    pub hotkeys: Vec<(String, String)>,
}

/// Ce que les propriétés de « Move Action » lisent de la collection.
#[derive(Clone, Debug, Default)]
pub struct ActionCtx {
    /// `obs_enum_canvases`
    pub canvases: Vec<String>,
    /// Scènes puis groupes, rangés par nom (`add_source_to_prop_list`,
    /// `add_group_to_prop_list`).
    pub scenes: Vec<String>,
    /// Sources puis scènes, rangées par nom (`add_source_to_prop_list`).
    pub sources: Vec<String>,
    /// Raccourcis de l'interface : description, nom.
    pub global_hotkeys: Vec<(String, String)>,
    pub start: ActionSide,
    pub end: ActionSide,
}

/// Les noms d'un côté.
struct Keys {
    p: &'static str,
    end: bool,
}

impl Keys {
    fn k(&self, n: &str) -> String {
        format!("{}{n}", self.p)
    }
}

const START: Keys = Keys { p: "", end: false };
const END: Keys = Keys { p: "end_", end: true };

fn side<'a>(ctx: &'a ActionCtx, k: &Keys) -> &'a ActionSide {
    if k.end { &ctx.end } else { &ctx.start }
}

fn vis(props: &mut Properties, name: &str, v: bool) {
    if let Some(p) = props.get_mut(name) {
        p.set_visible(v);
    }
}

fn list_strings(props: &mut Properties, name: &str, clear: bool, items: &[(String, String)]) {
    if let Some(p) = props.get_mut(name) {
        if clear {
            p.list_clear();
        }
        for (n, v) in items {
            p.list_add(Some(n), ListValue::String(Some(v.as_str().into())));
        }
    }
}

fn pairs(names: &[String]) -> Vec<(String, String)> {
    names.iter().filter(|n| !n.is_empty()).map(|n| (n.clone(), n.clone())).collect()
}

/// `add_properties_to_list` : les réglages, groupes à case compris, sans
/// les textes d'information.
fn add_properties_to_list(ps: &Properties, list: &mut Vec<(String, String)>) {
    for p in ps.iter() {
        let entry = (p.description().unwrap_or_default().to_owned(), p.name().to_owned());
        match p.kind() {
            PropertyKind::Group(g) => {
                if g.group_type == GroupType::Checkable {
                    list.push(entry);
                }
                add_properties_to_list(&g.content, list);
            }
            PropertyKind::Text(t) => {
                if t.text_type != TextType::Info {
                    list.push(entry);
                }
            }
            _ => list.push(entry),
        }
    }
}

/// `move_action_source_changed` (départ) et `_end_source_changed`.
fn source_changed(props: &mut Properties, s: &Data, ctx: &ActionCtx, k: &Keys) -> bool {
    let sd = side(ctx, k);
    let action = s.get_int(&k.k("action"));
    let mut settings: Vec<(String, String)> = Vec::new();
    let mut filters: Vec<(String, String)> = Vec::new();
    if action == ACTION_SETTING {
        filters.push((String::new(), String::new()));
        if let Some(ps) = &sd.props {
            if k.end {
                // La fin ne liste que le premier niveau, groupes et textes
                // d'information compris.
                settings
                    .extend(ps.iter().map(|p| (p.description().unwrap_or_default().to_owned(), p.name().to_owned())));
            } else {
                add_properties_to_list(ps, &mut settings);
            }
        }
    }
    if sd.source {
        filters.extend(pairs(&sd.filters));
    }
    list_strings(props, &k.k("filter"), true, &filters);
    list_strings(props, &k.k("setting"), true, &settings);
    if action == ACTION_SOURCE_HOTKEY {
        let mut list = vec![(String::new(), String::new())];
        list.extend(sd.hotkeys.iter().cloned());
        list_strings(props, &k.k("hotkey"), true, &list);
    }
    true
}

/// Bornes tirées des éléments d'une liste de nombres.
fn list_bounds<T: Copy + PartialOrd>(items: impl Iterator<Item = T>) -> Option<(T, T)> {
    let mut b: Option<(T, T)> = None;
    for v in items {
        b = Some(match b {
            None => (v, v),
            Some((lo, hi)) => (if v < lo { v } else { lo }, if v > hi { v } else { hi }),
        });
    }
    b
}

/// `move_action_setting_changed` et `_end_setting_changed`.
fn setting_changed(props: &mut Properties, s: &mut Data, ctx: &ActionCtx, k: &Keys) -> bool {
    let (vd, vi, vc, vs) = (k.k("value_double"), k.k("value_int"), k.k("value_color"), k.k("value_string"));
    if s.get_int(&k.k("action")) != ACTION_SETTING {
        for n in [&vd, &vi, &vc, &vs] {
            vis(props, n, false);
        }
        return false;
    }
    let sd = side(ctx, k);
    let mut setting_type = s.get_int(&k.k("setting_type"));
    let found = sd.props.as_ref().and_then(|ps| ps.get(s.get_string(&k.k("setting"))));
    if let Some(p) = found {
        setting_type = i64::from(p.property_type().to_int());
        match p.kind() {
            PropertyKind::List(l) => {
                setting_type = match l.format {
                    ComboFormat::Int => {
                        // Le départ borne la valeur aux éléments de la liste.
                        let ints = l.items.iter().map(|it| match it.value {
                            ListValue::Int(v) => v as i32,
                            _ => 0,
                        });
                        if !k.end
                            && let Some((lo, hi)) = list_bounds(ints)
                            && let Some(q) = props.get_mut(&vi)
                        {
                            q.int_set_limits(lo, hi, 1);
                        }
                        PROP_INT
                    }
                    ComboFormat::Float => {
                        let floats = l.items.iter().map(|it| match it.value {
                            ListValue::Float(v) => v,
                            _ => 0.0,
                        });
                        if !k.end
                            && let Some((lo, hi)) = list_bounds(floats)
                            && let Some(q) = props.get_mut(&vd)
                        {
                            q.float_set_limits(lo, hi, 0.001);
                        }
                        PROP_FLOAT
                    }
                    ComboFormat::String => PROP_TEXT,
                    ComboFormat::Bool => PROP_BOOL,
                    _ => setting_type,
                };
            }
            PropertyKind::Float(f) => {
                if let Some(q) = props.get_mut(&vd) {
                    q.float_set_limits(f.min, f.max, f.step);
                }
            }
            PropertyKind::Int(d) => {
                if let Some(q) = props.get_mut(&vi) {
                    q.int_set_limits(d.min, d.max, d.step);
                }
            }
            _ => {}
        }
        s.set_int(&k.k("setting_type"), setting_type);
    }
    let bool_like = setting_type == PROP_BOOL || (!k.end && setting_type == PROP_GROUP);
    vis(props, &k.k("enable"), bool_like);
    vis(props, &vd, setting_type == PROP_FLOAT);
    vis(props, &vi, setting_type == PROP_INT);
    vis(props, &vc, setting_type == PROP_COLOR || setting_type == PROP_COLOR_ALPHA);
    vis(props, &vs, setting_type == PROP_TEXT || setting_type == PROP_PATH);
    true
}

/// `move_action_action_changed` et `_end_action_changed`.
fn action_changed(props: &mut Properties, s: &mut Data, ctx: &ActionCtx, k: &Keys) -> bool {
    let action = s.get_int(&k.k("action"));
    let visibility = action == ACTION_SOURCE_VISIBILITY;
    if visibility {
        list_strings(props, &k.k("canvas"), true, &pairs(&ctx.canvases));
        // Rempli ici, puis refait par le canevas choisi.
        list_strings(props, &k.k("scene"), true, &pairs(&ctx.scenes));
    }
    for n in ["canvas", "scene", "sceneitem"] {
        vis(props, &k.k(n), visibility);
    }
    let sourced = uses_source(action);
    if sourced {
        list_strings(props, &k.k("source"), true, &pairs(&ctx.sources));
    }
    vis(props, &k.k("source"), sourced);
    vis(props, &k.k("filter"), sourced && (action == ACTION_FILTER_ENABLE || action == ACTION_SETTING));
    vis(props, &k.k("hotkey"), if sourced { action == ACTION_SOURCE_HOTKEY } else { action == ACTION_FRONTEND_HOTKEY });
    vis(props, &k.k("setting"), sourced && action == ACTION_SETTING);
    vis(props, &k.k("audio_track"), action == ACTION_SOURCE_AUDIO_TRACK);
    if action == ACTION_FRONTEND_HOTKEY {
        let mut list = vec![(String::new(), String::new())];
        list.extend(ctx.global_hotkeys.iter().cloned());
        list_strings(props, &k.k("hotkey"), true, &list);
    }
    vis(props, &k.k("frontend_action"), action == ACTION_FRONTEND);
    let enable = matches!(
        action,
        ACTION_FILTER_ENABLE | ACTION_SOURCE_VISIBILITY | ACTION_SOURCE_MUTE | ACTION_SOURCE_AUDIO_TRACK
    ) || (action == ACTION_SETTING && s.get_int(&k.k("setting_type")) == PROP_BOOL);
    vis(props, &k.k("enable"), enable);
    setting_changed(props, s, ctx, k);
    for n in ["udp_host", "udp_port", "udp_packet"] {
        vis(props, &k.k(n), action == ACTION_UDP_PACKET);
    }
    vis(props, &k.k("request"), action == ACTION_WEBSOCKET_REQUEST);
    vis(props, &k.k("event"), action == ACTION_WEBSOCKET_EVENT);
    vis(props, &k.k("data"), action == ACTION_WEBSOCKET_REQUEST || action == ACTION_WEBSOCKET_EVENT);
    true
}

/// `move_action_canvas_changed` : les scènes du canevas choisi.
fn canvas_changed(props: &mut Properties, ctx: &ActionCtx, k: &Keys) -> bool {
    let scenes = side(ctx, k).canvas_scenes.as_deref().map(pairs).unwrap_or_default();
    list_strings(props, &k.k("scene"), true, &scenes);
    true
}

/// `move_action_scene_changed` : les éléments de la scène choisie.
fn scene_changed(props: &mut Properties, ctx: &ActionCtx, k: &Keys) -> bool {
    list_strings(props, &k.k("sceneitem"), true, &pairs(&side(ctx, k).items));
    true
}

/// `move_action_duration_type_changed`
fn duration_type_changed(props: &mut Properties, s: &Data) -> bool {
    let custom = s.get_int("duration_type") == i64::from(DURATION_CUSTOM);
    let Some(p) = props.get_mut("duration") else { return false };
    if p.enabled() == custom {
        return false;
    }
    p.set_enabled(custom);
    true
}

/// Le groupe d'une action (départ ou fin).
fn action_group(ctx: &Arc<ActionCtx>, k: &'static Keys) -> Properties {
    let mut g = Properties::new();
    if let Some(p) = g.add_list(&k.k("action"), "Action", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Aucune", ACTION_NONE),
            ("Action de l'interface", ACTION_FRONTEND),
            ("Visibilité d'une source", ACTION_SOURCE_VISIBILITY),
            ("Sourdine d'une source", ACTION_SOURCE_MUTE),
            ("Piste audio d'une source", ACTION_SOURCE_AUDIO_TRACK),
            ("Raccourci d'une source", ACTION_SOURCE_HOTKEY),
            ("Activation d'un filtre", ACTION_FILTER_ENABLE),
            ("Raccourci de l'interface", ACTION_FRONTEND_HOTKEY),
            ("Réglage", ACTION_SETTING),
            ("Paquet UDP", ACTION_UDP_PACKET),
            ("Requête WebSocket", ACTION_WEBSOCKET_REQUEST),
            ("Événement WebSocket", ACTION_WEBSOCKET_EVENT),
        ] {
            p.list_add_int(n, v);
        }
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| action_changed(props, s, &c, k));
    }
    if let Some(p) = g.add_list(&k.k("canvas"), "Canevas", ComboType::Editable, ComboFormat::String) {
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, _| canvas_changed(props, &c, k));
    }
    if let Some(p) = g.add_list(&k.k("scene"), "Scène", ComboType::Editable, ComboFormat::String) {
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, _| scene_changed(props, &c, k));
    }
    g.add_list(&k.k("sceneitem"), "Source", ComboType::Editable, ComboFormat::String);
    for (n, label) in [("source", "Source"), ("filter", "Filtre")] {
        if let Some(p) = g.add_list(&k.k(n), label, ComboType::Editable, ComboFormat::String) {
            let c = ctx.clone();
            p.set_modified_callback(move |props, _, s| source_changed(props, s, &c, k));
        }
    }
    if let Some(p) = g.add_list(&k.k("setting"), "Réglage", ComboType::List, ComboFormat::String) {
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| setting_changed(props, s, &c, k));
    }
    g.add_float(&k.k("value_double"), "Valeur", 0.0, 0.0, 1.0);
    g.add_int(&k.k("value_int"), "Valeur", 0, 0, 1);
    g.add_color_alpha(&k.k("value_color"), "Valeur");
    g.add_text(&k.k("value_string"), "Valeur", TextType::Multiline);
    g.add_text(&k.k("udp_host"), "Hôte UDP", TextType::Default);
    g.add_int(&k.k("udp_port"), "Port UDP", 1, 65535, 1);
    g.add_text(&k.k("udp_packet"), "Paquet UDP", TextType::Default);
    g.add_text(&k.k("request"), "Requête WebSocket", TextType::Default);
    g.add_text(&k.k("event"), "Événement WebSocket", TextType::Default);
    g.add_text(&k.k("data"), "Données WebSocket", TextType::Multiline);
    if let Some(p) = g.add_list(&k.k("audio_track"), "Piste audio", ComboType::List, ComboFormat::Int) {
        p.list_add_int("Aucune", 0);
        p.list_add_int("Toutes", -1);
        for t in 1..=6 {
            p.list_add_int(&format!("Piste {t}"), t);
        }
    }
    if let Some(p) = g.add_list(&k.k("enable"), "Activer", ComboType::List, ComboFormat::Int) {
        p.list_add_int("Activer", ENABLE);
        p.list_add_int("Désactiver", DISABLE);
        p.list_add_int("Basculer", TOGGLE);
    }
    g.add_list(&k.k("hotkey"), "Raccourci", ComboType::List, ComboFormat::String);
    if let Some(p) = g.add_list(&k.k("frontend_action"), "Action de l'interface", ComboType::List, ComboFormat::Int) {
        for (v, n) in [
            "Aucune",
            "Démarrer le streaming",
            "Arrêter le streaming",
            "Démarrer l'enregistrement",
            "Arrêter l'enregistrement",
            "Mettre l'enregistrement en pause",
            "Reprendre l'enregistrement",
            "Démarrer la caméra virtuelle",
            "Arrêter la caméra virtuelle",
            "Démarrer le tampon de relecture",
            "Arrêter le tampon de relecture",
            "Enregistrer le tampon de relecture",
            "Activer le mode studio",
            "Désactiver le mode studio",
            "Faire une capture d'écran",
        ]
        .into_iter()
        .enumerate()
        {
            p.list_add_int(n, v as i64);
        }
    }
    g
}

/// `move_action_properties`. `moves` : filtres de Move de la source.
pub fn action_properties(moves: &[String], ctx: Option<Arc<ActionCtx>>) -> Properties {
    let ctx = ctx.unwrap_or_default();
    let mut ppts = Properties::new();
    ppts.add_group("start_action", "Action au départ", GroupType::Normal, action_group(&ctx, &START));
    let mut d = Properties::new();
    if let Some(p) = d.add_list("duration_type", "Durée", ComboType::List, ComboFormat::Int) {
        p.list_add_int("Durée personnalisée", i64::from(DURATION_CUSTOM));
        p.list_add_int("Durée de la transition", i64::from(DURATION_TRANSITION));
        p.list_add_int("Durée infinie", i64::from(DURATION_INFINITE));
        p.set_modified_callback(|props, _, s| duration_type_changed(props, s));
    }
    if let Some(p) = d.add_int("duration", "Durée personnalisée", 0, 10_000_000, 100) {
        p.int_set_suffix(Some("ms"));
    }
    ppts.add_group("custom_duration", "Durée", GroupType::Normal, d);
    ppts.add_group("end_action", "Action à la fin", GroupType::Normal, action_group(&ctx, &END));
    trigger_properties(&mut ppts, moves);
    ppts
}

#[cfg(test)]
mod tests;
