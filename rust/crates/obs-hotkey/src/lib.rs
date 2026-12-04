//! Raccourcis clavier d'OBS (`obs-hotkey.c`, `obs-hotkey-name-map.c`).
//!
//! Même modèle que libobs : des raccourcis enregistrés (par l'interface, une
//! source, une sortie, un encodeur ou un service), des paires
//! (« afficher » / « masquer »…) et une liste globale de combinaisons de
//! touches, dans l'ordre où elles ont été chargées. Les combinaisons
//! s'enregistrent dans les mêmes tableaux JSON que le C.
//!
//! Différences voulues avec le C :
//! - les rappels et les signaux sont appelés une fois le verrou relâché, dans
//!   l'ordre où le C les appelle : un rappel peut donc rappeler le moteur sans
//!   interblocage (le C s'appuie sur un verrou récursif) ;
//! - désenregistrer un raccourci dont une touche est enfoncée appelle son
//!   rappel de relâchement avec ses propres données ; le C le fait sur la
//!   mémoire qu'il vient de libérer ;
//! - `set_name` et `set_description` prennent le verrou (pas le C).

mod keys;

pub use keys::KEY_COUNT;

use compact_str::CompactString;
use obs_callback::{Calldata, SignalHandler};
use obs_data::{Data, DataArray};
use smallvec::SmallVec;
use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

// ------------------------------------------------------------------ touches

/// Une touche (`obs_key_t`). Les valeurs sont celles de `enum obs_key`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(pub u32);

impl Key {
    /// `obs_key_to_name` : chaîne vide pour une valeur hors table.
    pub fn name(self) -> &'static str {
        keys::KEY_NAMES.get(self.0 as usize).copied().unwrap_or("")
    }

    /// `obs_key_from_name` : `OBS_KEY_NONE` pour un nom inconnu.
    pub fn from_name(name: &str) -> Key {
        static MAP: std::sync::OnceLock<foldhash::HashMap<&'static str, u32>> = std::sync::OnceLock::new();
        let map = MAP.get_or_init(|| {
            let mut m = foldhash::HashMap::default();
            for (i, n) in keys::KEY_NAMES.iter().enumerate() {
                m.entry(*n).or_insert(i as u32);
            }
            m
        });
        Key(map.get(name).copied().unwrap_or(0))
    }

    /// La valeur désigne une touche de la table.
    pub fn is_valid(self) -> bool {
        self.0 < KEY_COUNT
    }

    /// `obs_key_to_virtual_key` (Windows) : `VK_LWIN` pour la touche Windows,
    /// 0 pour une touche sans code.
    pub fn to_virtual_key(self) -> i32 {
        if self == Key::META {
            return 0x5B;
        }
        keys::VIRTUAL_KEYS.get(self.0 as usize).map_or(0, |v| i32::from(*v))
    }

    /// `obs_key_from_virtual_key` : la première touche de ce code.
    pub fn from_virtual_key(code: i32) -> Key {
        keys::VIRTUAL_KEYS.iter().position(|v| i32::from(*v) == code).map_or(Key::NONE, |i| Key(i as u32))
    }

    /// Toutes les touches, dans l'ordre de la table.
    pub fn all() -> impl Iterator<Item = Key> {
        (0..KEY_COUNT).map(Key)
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            "" => write!(f, "Key({})", self.0),
            n => f.write_str(n),
        }
    }
}

/// Touches de modification (`INTERACT_*` de `obs-interaction.h`).
pub mod modifiers {
    pub const CAPS: u32 = 1;
    pub const SHIFT: u32 = 1 << 1;
    pub const CONTROL: u32 = 1 << 2;
    pub const ALT: u32 = 1 << 3;
    pub const COMMAND: u32 = 1 << 7;
}

/// Combinaison de touches (`obs_key_combination_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyCombination {
    pub modifiers: u32,
    pub key: Key,
}

impl KeyCombination {
    pub fn new(modifiers: u32, key: Key) -> Self {
        Self { modifiers, key }
    }

    /// `obs_key_combination_is_empty`
    pub fn is_empty(&self) -> bool {
        self.modifiers == 0 && self.key == Key::NONE
    }
}

// ------------------------------------------------------------------ types

pub type HotkeyId = usize;
pub type PairId = usize;
/// `OBS_INVALID_HOTKEY_ID`
pub const INVALID_HOTKEY_ID: HotkeyId = usize::MAX;
/// `OBS_INVALID_HOTKEY_PAIR_ID`
pub const INVALID_PAIR_ID: PairId = usize::MAX;

/// Qui a enregistré un raccourci (`obs_hotkey_registerer_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistererType {
    Frontend,
    Source,
    Output,
    Encoder,
    Service,
}

impl RegistererType {
    pub fn to_int(self) -> u32 {
        match self {
            RegistererType::Frontend => 0,
            RegistererType::Source => 1,
            RegistererType::Output => 2,
            RegistererType::Encoder => 3,
            RegistererType::Service => 4,
        }
    }
}

/// Référence faible vers l'objet qui a enregistré le raccourci.
pub type Registerer = Weak<dyn Any + Send + Sync>;

/// Description d'un raccourci, telle qu'elle est au moment de l'appel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyInfo {
    pub id: HotkeyId,
    pub name: CompactString,
    pub description: CompactString,
    pub registerer_type: RegistererType,
    /// L'autre raccourci de la paire, ou [`INVALID_HOTKEY_ID`].
    pub pair_partner_id: HotkeyId,
}

/// Rappel d'un raccourci simple (`obs_hotkey_func`).
pub type HotkeyFn = Arc<dyn Fn(HotkeyId, &HotkeyInfo, bool) + Send + Sync>;
/// Rappel d'un membre de paire (`obs_hotkey_active_func`) : renvoie `true`
/// si l'action a eu lieu.
pub type PairFn = Arc<dyn Fn(PairId, &HotkeyInfo, bool) -> bool + Send + Sync>;
/// Rappel de routage (`obs_hotkey_callback_router_func`).
pub type RouterFn = Arc<dyn Fn(HotkeyId, bool) + Send + Sync>;

/// Une combinaison liée à un raccourci (`obs_hotkey_binding_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub key: KeyCombination,
    pub pressed: bool,
    pub modifiers_match: bool,
    pub hotkey_id: HotkeyId,
}

/// État d'une paire (pour l'inspection).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairInfo {
    pub pair_id: PairId,
    pub id: [HotkeyId; 2],
    pub pressed0: bool,
    pub pressed1: bool,
}

/// Identifiant des données de raccourcis d'un objet (`obs_context_data` :
/// `hotkey_data`, `hotkeys`, `hotkey_pairs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContextId(u64);

/// Textes des raccourcis créés par libobs (`obs_hotkeys_set_audio_hotkeys_translations`…).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texts {
    pub mute: String,
    pub unmute: String,
    pub push_to_mute: String,
    pub push_to_talk: String,
    pub monitor_on: String,
    pub monitor_off: String,
    /// `%1` est remplacé par le nom de la source.
    pub sceneitem_show: String,
    pub sceneitem_hide: String,
}

impl Default for Texts {
    /// Valeurs de `obs_init_hotkeys`.
    fn default() -> Self {
        Self {
            mute: "Mute".into(),
            unmute: "Unmute".into(),
            push_to_mute: "Push-to-mute".into(),
            push_to_talk: "Push-to-talk".into(),
            monitor_on: String::new(),
            monitor_off: String::new(),
            sceneitem_show: "Show '%1'".into(),
            sceneitem_hide: "Hide '%1'".into(),
        }
    }
}

/// Déclarations des signaux globaux des raccourcis (`obs.c`).
pub const HOTKEY_SIGNALS: [&str; 4] = [
    "void hotkey_layout_change()",
    "void hotkey_register(ptr hotkey)",
    "void hotkey_unregister(ptr hotkey)",
    "void hotkey_bindings_changed(ptr hotkey)",
];

// ------------------------------------------------------------------ interne

#[derive(Clone)]
enum Func {
    Plain(HotkeyFn),
    Pair { pair: PairId, second: bool, func: PairFn },
}

struct Hotkey {
    /// Partagée avec les rappels et les signaux, recopiée seulement quand
    /// elle change (nom, description, partenaire).
    info: Arc<HotkeyInfo>,
    func: Func,
    pressed: i32,
    registerer: Option<Registerer>,
}

struct Pair {
    id: [HotkeyId; 2],
    pressed: [bool; 2],
}

#[derive(Default)]
struct Context {
    data: Data,
    hotkeys: Vec<HotkeyId>,
    pairs: Vec<PairId>,
}

/// Ce qui doit se produire une fois le verrou relâché, dans l'ordre.
enum Event {
    Signal(&'static str, Arc<HotkeyInfo>),
    Call { func: Func, info: Arc<HotkeyInfo>, pressed: bool },
    Route { router: RouterFn, id: HotkeyId, pressed: bool },
}

struct State {
    hotkeys: BTreeMap<HotkeyId, Hotkey>,
    next_id: HotkeyId,
    pairs: BTreeMap<PairId, Pair>,
    next_pair_id: PairId,
    bindings: Vec<Binding>,
    contexts: BTreeMap<ContextId, Context>,
    next_context: u64,
    thread_disable_press: bool,
    strict_modifiers: bool,
    reroute: bool,
    router: Option<RouterFn>,
    translations: BTreeMap<u32, String>,
    texts: Texts,
    events: SmallVec<[Event; 2]>,
}

impl State {
    fn info(&self, id: HotkeyId) -> Option<HotkeyInfo> {
        self.hotkeys.get(&id).map(|h| (*h.info).clone())
    }

    fn signal(&mut self, name: &'static str, id: HotkeyId) {
        if let Some(h) = self.hotkeys.get(&id) {
            self.events.push(Event::Signal(name, h.info.clone()));
        }
    }

    fn call(&mut self, id: HotkeyId, pressed: bool) {
        if !self.reroute {
            if let Some(h) = self.hotkeys.get(&id) {
                self.events.push(Event::Call { func: h.func.clone(), info: h.info.clone(), pressed });
            }
        } else if let Some(router) = &self.router {
            self.events.push(Event::Route { router: router.clone(), id, pressed });
        }
    }

    fn register(
        &mut self,
        ctx: Option<ContextId>,
        rtype: RegistererType,
        registerer: Option<Registerer>,
        name: &str,
        description: &str,
        func: Func,
    ) -> HotkeyId {
        if self.next_id.wrapping_add(1) == INVALID_HOTKEY_ID {
            log::warn!("obs-hotkey: Available hotkey ids exhausted");
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.hotkeys.insert(
            id,
            Hotkey {
                info: Arc::new(HotkeyInfo {
                    id,
                    name: name.into(),
                    description: description.into(),
                    registerer_type: rtype,
                    pair_partner_id: INVALID_HOTKEY_ID,
                }),
                func,
                pressed: 0,
                registerer,
            },
        );
        if let Some(c) = ctx {
            let array = self.contexts.get(&c).and_then(|c| c.data.get_array(name).cloned());
            if let Some(array) = array {
                self.load_bindings_array(id, &array);
            }
            if let Some(c) = self.contexts.get_mut(&c) {
                c.hotkeys.push(id);
            }
        }
        self.signal("hotkey_register", id);
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn register_pair(
        &mut self,
        ctx: Option<ContextId>,
        rtype: RegistererType,
        registerer: Option<Registerer>,
        names: [&str; 2],
        descriptions: [&str; 2],
        funcs: [PairFn; 2],
    ) -> PairId {
        if self.next_pair_id.wrapping_add(1) == INVALID_PAIR_ID {
            log::warn!("obs-hotkey: Available hotkey pair ids exhausted");
        }
        let pair = self.next_pair_id;
        self.next_pair_id = self.next_pair_id.wrapping_add(1);
        self.pairs.insert(pair, Pair { id: [INVALID_HOTKEY_ID; 2], pressed: [false; 2] });
        if let Some(c) = ctx.and_then(|c| self.contexts.get_mut(&c)) {
            c.pairs.push(pair);
        }
        let [f0, f1] = funcs;
        let id0 = self.register(
            ctx,
            rtype,
            registerer.clone(),
            names[0],
            descriptions[0],
            Func::Pair { pair, second: false, func: f0 },
        );
        let id1 = self.register(
            ctx,
            rtype,
            registerer,
            names[1],
            descriptions[1],
            Func::Pair { pair, second: true, func: f1 },
        );
        if let Some(p) = self.pairs.get_mut(&pair) {
            p.id = [id0, id1];
        }
        if let Some(h) = self.hotkeys.get_mut(&id0) {
            Arc::make_mut(&mut h.info).pair_partner_id = id1;
        }
        if let Some(h) = self.hotkeys.get_mut(&id1) {
            Arc::make_mut(&mut h.info).pair_partner_id = id0;
        }
        pair
    }

    fn create_binding(&mut self, id: HotkeyId, key: KeyCombination) {
        self.bindings.push(Binding { key, pressed: false, modifiers_match: false, hotkey_id: id });
    }

    /// `load_binding` : comme le C, une combinaison vide est gardée (sa
    /// vérification teste le pointeur des modificateurs, jamais nul).
    fn load_binding(&mut self, id: HotkeyId, d: &Data) {
        let mut m = 0;
        for (name, flag) in MODIFIER_NAMES {
            if d.get_bool(name) {
                m |= flag;
            }
        }
        let key = Key::from_name(d.get_string("key"));
        self.create_binding(id, KeyCombination::new(m, key));
    }

    fn load_bindings_array(&mut self, id: HotkeyId, array: &DataArray) {
        for d in array.iter() {
            self.load_binding(id, d);
        }
        if !array.is_empty() {
            self.signal("hotkey_bindings_changed", id);
        }
    }

    fn press(&mut self, idx: usize) {
        self.bindings[idx].pressed = true;
        let id = self.bindings[idx].hotkey_id;
        let Some(h) = self.hotkeys.get_mut(&id) else { return };
        let was = h.pressed;
        h.pressed += 1;
        if was != 0 {
            return;
        }
        self.call(id, true);
    }

    fn release(&mut self, idx: usize) {
        self.bindings[idx].pressed = false;
        let id = self.bindings[idx].hotkey_id;
        let Some(h) = self.hotkeys.get_mut(&id) else { return };
        h.pressed -= 1;
        if h.pressed != 0 {
            return;
        }
        self.call(id, false);
    }

    /// Relâche (dans l'ordre) puis retire les combinaisons du raccourci,
    /// en un seul parcours quand il n'en a pas.
    fn remove_bindings(&mut self, id: HotkeyId) -> bool {
        let mine: SmallVec<[usize; 4]> =
            self.bindings.iter().enumerate().filter(|(_, b)| b.hotkey_id == id).map(|(i, _)| i).collect();
        if mine.is_empty() {
            return false;
        }
        for i in mine {
            if self.bindings[i].pressed {
                self.release(i);
            }
        }
        self.bindings.retain(|b| b.hotkey_id != id);
        true
    }

    fn save_hotkey(&self, id: HotkeyId) -> DataArray {
        let mut out = DataArray::new();
        for b in self.bindings.iter().filter(|b| b.hotkey_id == id) {
            let mut d = Data::new();
            for (name, flag) in MODIFIER_NAMES {
                if b.key.modifiers & flag == flag {
                    d.set_bool(name, true);
                }
            }
            d.set_string("key", b.key.key.name());
            out.push(d);
        }
        out
    }

    fn unregister(&mut self, id: HotkeyId) {
        if id >= self.next_id || !self.hotkeys.contains_key(&id) {
            return;
        }
        self.signal("hotkey_unregister", id);
        // Relâche les combinaisons enfoncées tant que le raccourci existe.
        self.remove_bindings(id);
        self.hotkeys.remove(&id);
    }

    fn unregister_pair(&mut self, pair: PairId) {
        if pair >= self.next_pair_id {
            return;
        }
        let Some(p) = self.pairs.get(&pair) else { return };
        let ids = p.id;
        self.unregister(ids[0]);
        self.unregister(ids[1]);
        self.pairs.remove(&pair);
    }

    /// Un passage de `query_hotkeys`. Les appuis et relâchements sont
    /// appliqués après le parcours, dans l'ordre des combinaisons : le
    /// traitement d'une combinaison ne lit que son propre état, le résultat
    /// est donc celui du C.
    fn query(&mut self, modifiers: u32, is_pressed: &impl Fn(Key) -> bool) {
        let (no_press, strict) = (self.thread_disable_press, self.strict_modifiers);
        let mut actions: SmallVec<[(usize, bool); 8]> = SmallVec::new();
        for (idx, b) in self.bindings.iter_mut().enumerate() {
            if let Some(press) = handle_binding(b, modifiers, no_press, strict, is_pressed) {
                actions.push((idx, press));
            }
        }
        for (idx, press) in actions {
            if press { self.press(idx) } else { self.release(idx) }
        }
    }
}

/// `handle_binding` : `Some(true)` pour appuyer, `Some(false)` pour relâcher.
#[inline]
fn handle_binding(
    b: &mut Binding,
    modifiers: u32,
    no_press: bool,
    strict: bool,
    is_pressed: &impl Fn(Key) -> bool,
) -> Option<bool> {
    let matches = modifiers_match(b, modifiers, strict);
    let modifiers_only = b.key.key == Key::NONE;

    if !strict && b.key.modifiers == 0 {
        b.modifiers_match = true;
    }

    let reset = if (b.key.modifiers == 0 && modifiers_only) || (!b.modifiers_match && !modifiers_only) || !matches {
        true
    } else {
        // Une combinaison sans touche ne dépend que des modificateurs.
        !(modifiers_only || is_pressed(b.key.key))
    };

    if !reset {
        return (!b.pressed && !no_press).then_some(true);
    }
    b.modifiers_match = matches;
    b.pressed.then_some(false)
}

const MODIFIER_NAMES: [(&str, u32); 4] = [
    ("shift", modifiers::SHIFT),
    ("control", modifiers::CONTROL),
    ("alt", modifiers::ALT),
    ("command", modifiers::COMMAND),
];

fn modifiers_match(b: &Binding, modifiers: u32, strict: bool) -> bool {
    if strict { b.key.modifiers == modifiers } else { b.key.modifiers & modifiers == b.key.modifiers }
}

// ------------------------------------------------------------------ moteur

/// Le gestionnaire de raccourcis (`obs->hotkeys`).
pub struct Hotkeys {
    state: Mutex<State>,
    signals: Option<Arc<SignalHandler>>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Hotkeys {
    /// `signals` reçoit `hotkey_register`, `hotkey_unregister` et
    /// `hotkey_bindings_changed` (paramètre `key` : un [`HotkeyInfo`]).
    pub fn new(signals: Option<Arc<SignalHandler>>) -> Self {
        Self {
            state: Mutex::new(State {
                hotkeys: BTreeMap::new(),
                next_id: 0,
                pairs: BTreeMap::new(),
                next_pair_id: 0,
                bindings: Vec::new(),
                contexts: BTreeMap::new(),
                next_context: 0,
                thread_disable_press: false,
                strict_modifiers: true,
                reroute: false,
                router: None,
                translations: BTreeMap::new(),
                texts: Texts::default(),
                events: SmallVec::new(),
            }),
            signals,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Exécute `f` sous le verrou, puis les rappels et signaux qu'il a produits.
    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let (r, events) = {
            let mut s = self.lock();
            let r = f(&mut s);
            (r, std::mem::take(&mut s.events))
        };
        if !events.is_empty() {
            self.dispatch(events);
        }
        r
    }

    fn dispatch(&self, events: SmallVec<[Event; 2]>) {
        for e in events {
            match e {
                Event::Signal(name, info) => {
                    if let Some(sh) = &self.signals {
                        let mut cd = Calldata::new();
                        cd.set_ptr("key", Some(info));
                        sh.signal(name, &mut cd);
                    }
                }
                Event::Route { router, id, pressed } => router(id, pressed),
                Event::Call { func, info, pressed } => self.run(func, &info, pressed),
            }
        }
    }

    /// Appelle un rappel ; pour une paire, applique `obs_hotkey_pair_*_func`.
    fn run(&self, func: Func, info: &HotkeyInfo, pressed: bool) {
        match func {
            Func::Plain(f) => f(info.id, info, pressed),
            Func::Pair { pair, second, func } => {
                let (me, other) = if second { (1, 0) } else { (0, 1) };
                let state = self.lock().pairs.get(&pair).map(|p| p.pressed);
                let flags = state.unwrap_or([false; 2]);
                if flags[other] {
                    return;
                }
                if flags[me] && !pressed {
                    if let Some(p) = self.lock().pairs.get_mut(&pair) {
                        p.pressed[me] = false;
                    }
                } else if func(pair, info, pressed)
                    && let Some(p) = self.lock().pairs.get_mut(&pair)
                {
                    p.pressed[me] = pressed;
                }
            }
        }
    }

    // ------------------------------------------------------------ contextes

    /// Crée les données de raccourcis d'un objet (`hotkey_data` du fichier).
    pub fn create_context(&self, data: Data) -> ContextId {
        let mut s = self.lock();
        let id = ContextId(s.next_context);
        s.next_context += 1;
        s.contexts.insert(id, Context { data, hotkeys: Vec::new(), pairs: Vec::new() });
        id
    }

    /// `obs_hotkeys_context_release` : désenregistre les raccourcis et les
    /// paires de l'objet.
    pub fn release_context(&self, ctx: ContextId) {
        self.with(|s| {
            let Some(c) = s.contexts.remove(&ctx) else { return };
            for id in c.hotkeys {
                s.unregister(id);
            }
            for p in c.pairs {
                s.unregister_pair(p);
            }
        });
    }

    /// Données de raccourcis actuelles de l'objet.
    pub fn context_data(&self, ctx: ContextId) -> Data {
        self.lock().contexts.get(&ctx).map(|c| c.data.clone()).unwrap_or_default()
    }

    /// Modifie les données de raccourcis de l'objet (migration d'anciens noms).
    pub fn update_context_data(&self, ctx: ContextId, f: impl FnOnce(&mut Data)) {
        if let Some(c) = self.lock().contexts.get_mut(&ctx) {
            f(&mut c.data);
        }
    }

    /// `save_context_hotkeys` : `None` si l'objet n'a jamais enregistré de
    /// raccourci ; sinon un objet avec, dans l'ordre d'enregistrement, les
    /// combinaisons de chaque raccourci encore présent.
    pub fn save_context(&self, ctx: ContextId) -> Option<Data> {
        let s = self.lock();
        let c = s.contexts.get(&ctx)?;
        if c.hotkeys.is_empty() {
            return None;
        }
        let mut out = Data::new();
        for id in &c.hotkeys {
            if let Some(h) = s.hotkeys.get(id) {
                out.set_array(&h.info.name, s.save_hotkey(*id));
            }
        }
        Some(out)
    }

    /// Ce que `obs_save_source` écrit dans « hotkeys » : les raccourcis
    /// enregistrés s'il y en a (ils remplacent alors les données de
    /// l'objet), sinon les données lues.
    pub fn save_context_data(&self, ctx: ContextId) -> Data {
        let saved = self.save_context(ctx);
        let mut s = self.lock();
        let Some(c) = s.contexts.get_mut(&ctx) else { return saved.unwrap_or_default() };
        if let Some(d) = saved {
            c.data = d;
        }
        c.data.clone()
    }

    /// `obs_hotkeys_load_source` (et encodeur, sortie, service) : ajoute les
    /// combinaisons de `data` aux raccourcis de l'objet.
    pub fn load_context(&self, ctx: ContextId, data: &Data) {
        self.with(|s| {
            let ids = s.contexts.get(&ctx).map(|c| c.hotkeys.clone()).unwrap_or_default();
            for id in ids {
                let Some(name) = s.hotkeys.get(&id).map(|h| h.info.name.clone()) else { continue };
                if let Some(array) = data.get_array(&name) {
                    s.load_bindings_array(id, array);
                }
            }
        });
    }

    // ------------------------------------------------------------ enregistrement

    /// `obs_hotkey_register_frontend`
    pub fn register_frontend(
        &self,
        name: &str,
        description: &str,
        func: impl Fn(HotkeyId, &HotkeyInfo, bool) + Send + Sync + 'static,
    ) -> HotkeyId {
        self.register(None, RegistererType::Frontend, None, name, description, Arc::new(func))
    }

    /// `obs_hotkey_register_internal` : avec un contexte, les combinaisons
    /// enregistrées sous `name` dans ses données sont chargées.
    pub fn register(
        &self,
        ctx: Option<ContextId>,
        rtype: RegistererType,
        registerer: Option<Registerer>,
        name: &str,
        description: &str,
        func: HotkeyFn,
    ) -> HotkeyId {
        self.with(|s| s.register(ctx, rtype, registerer, name, description, Func::Plain(func)))
    }

    /// `obs_hotkey_pair_register_frontend`
    pub fn register_pair_frontend(&self, names: [&str; 2], descriptions: [&str; 2], funcs: [PairFn; 2]) -> PairId {
        self.register_pair(None, RegistererType::Frontend, None, names, descriptions, funcs)
    }

    /// `register_hotkey_pair_internal`
    pub fn register_pair(
        &self,
        ctx: Option<ContextId>,
        rtype: RegistererType,
        registerer: Option<Registerer>,
        names: [&str; 2],
        descriptions: [&str; 2],
        funcs: [PairFn; 2],
    ) -> PairId {
        self.with(|s| s.register_pair(ctx, rtype, registerer, names, descriptions, funcs))
    }

    /// `obs_hotkey_unregister`
    pub fn unregister(&self, id: HotkeyId) {
        self.with(|s| s.unregister(id));
    }

    /// `obs_hotkey_pair_unregister`
    pub fn unregister_pair(&self, pair: PairId) {
        self.with(|s| s.unregister_pair(pair));
    }

    pub fn set_name(&self, id: HotkeyId, name: &str) {
        if let Some(h) = self.lock().hotkeys.get_mut(&id) {
            Arc::make_mut(&mut h.info).name = name.into();
        }
    }

    pub fn set_description(&self, id: HotkeyId, description: &str) {
        if let Some(h) = self.lock().hotkeys.get_mut(&id) {
            Arc::make_mut(&mut h.info).description = description.into();
        }
    }

    pub fn pair_set_names(&self, pair: PairId, names: [&str; 2]) {
        let ids = self.lock().pairs.get(&pair).map(|p| p.id);
        if let Some([a, b]) = ids {
            self.set_name(a, names[0]);
            self.set_name(b, names[1]);
        }
    }

    pub fn pair_set_descriptions(&self, pair: PairId, descriptions: [&str; 2]) {
        let ids = self.lock().pairs.get(&pair).map(|p| p.id);
        if let Some([a, b]) = ids {
            self.set_description(a, descriptions[0]);
            self.set_description(b, descriptions[1]);
        }
    }

    // ------------------------------------------------------------ combinaisons

    /// `obs_hotkey_load_bindings` : remplace les combinaisons du raccourci.
    pub fn load_bindings(&self, id: HotkeyId, combinations: &[KeyCombination]) {
        self.with(|s| {
            if !s.hotkeys.contains_key(&id) {
                return;
            }
            let changed = s.remove_bindings(id);
            for c in combinations {
                s.create_binding(id, *c);
            }
            if !combinations.is_empty() || changed {
                s.signal("hotkey_bindings_changed", id);
            }
        });
    }

    /// `obs_hotkey_load` : remplace les combinaisons par celles du tableau.
    pub fn load(&self, id: HotkeyId, data: &DataArray) {
        self.with(|s| {
            if s.hotkeys.contains_key(&id) {
                s.remove_bindings(id);
                s.load_bindings_array(id, data);
            }
        });
    }

    /// `obs_hotkey_pair_load`
    pub fn pair_load(&self, pair: PairId, data0: Option<&DataArray>, data1: Option<&DataArray>) {
        if data0.is_none() && data1.is_none() {
            return;
        }
        let empty = DataArray::new();
        self.with(|s| {
            let Some(ids) = s.pairs.get(&pair).map(|p| p.id) else { return };
            for (id, data) in ids.into_iter().zip([data0, data1]) {
                if s.hotkeys.contains_key(&id) {
                    s.remove_bindings(id);
                    s.load_bindings_array(id, data.unwrap_or(&empty));
                }
            }
        });
    }

    /// `obs_hotkey_save`
    pub fn save(&self, id: HotkeyId) -> Option<DataArray> {
        let s = self.lock();
        s.hotkeys.contains_key(&id).then(|| s.save_hotkey(id))
    }

    /// `obs_hotkey_pair_save`
    pub fn pair_save(&self, pair: PairId) -> (Option<DataArray>, Option<DataArray>) {
        let s = self.lock();
        let Some(p) = s.pairs.get(&pair) else { return (None, None) };
        let get = |id| s.hotkeys.contains_key(&id).then(|| s.save_hotkey(id));
        (get(p.id[0]), get(p.id[1]))
    }

    // ------------------------------------------------------------ inspection

    /// `obs_enum_hotkeys` : dans l'ordre d'enregistrement.
    pub fn hotkeys(&self) -> Vec<HotkeyInfo> {
        let s = self.lock();
        s.hotkeys.keys().filter_map(|id| s.info(*id)).collect()
    }

    pub fn info(&self, id: HotkeyId) -> Option<HotkeyInfo> {
        self.lock().info(id)
    }

    /// Nombre de combinaisons enfoncées qui tiennent le raccourci.
    pub fn pressed_count(&self, id: HotkeyId) -> Option<i32> {
        self.lock().hotkeys.get(&id).map(|h| h.pressed)
    }

    /// `obs_hotkey_get_registerer`
    pub fn registerer(&self, id: HotkeyId) -> Option<Arc<dyn Any + Send + Sync>> {
        self.lock().hotkeys.get(&id).and_then(|h| h.registerer.as_ref()).and_then(Weak::upgrade)
    }

    /// `obs_enum_hotkey_bindings` : dans l'ordre de chargement.
    pub fn bindings(&self) -> Vec<Binding> {
        self.lock().bindings.clone()
    }

    pub fn pairs(&self) -> Vec<PairInfo> {
        self.lock()
            .pairs
            .iter()
            .map(|(id, p)| PairInfo { pair_id: *id, id: p.id, pressed0: p.pressed[0], pressed1: p.pressed[1] })
            .collect()
    }

    pub fn pair(&self, pair: PairId) -> Option<PairInfo> {
        self.lock().pairs.get(&pair).map(|p| PairInfo {
            pair_id: pair,
            id: p.id,
            pressed0: p.pressed[0],
            pressed1: p.pressed[1],
        })
    }

    // ------------------------------------------------------------ événements

    /// `obs_hotkey_inject_event`
    pub fn inject_event(&self, combo: KeyCombination, pressed: bool) {
        self.with(|s| {
            let strict = s.strict_modifiers;
            let mut presses: SmallVec<[usize; 8]> = SmallVec::new();
            for (i, b) in s.bindings.iter_mut().enumerate() {
                if !modifiers_match(b, combo.modifiers, strict) {
                    continue;
                }
                if b.key.key == Key::NONE || (b.key.key == combo.key && pressed) {
                    b.modifiers_match = true;
                    if !b.pressed {
                        presses.push(i);
                    }
                }
            }
            // Appuyer une combinaison ne change pas l'état des suivantes.
            for i in presses {
                s.press(i);
            }
        });
    }

    /// Un passage du fil des raccourcis (`query_hotkeys`) : `is_pressed`
    /// dit si une touche est enfoncée en ce moment.
    pub fn query(&self, is_pressed: impl Fn(Key) -> bool) {
        let mut m = 0;
        for (key, flag) in [
            (Key::SHIFT, modifiers::SHIFT),
            (Key::CONTROL, modifiers::CONTROL),
            (Key::ALT, modifiers::ALT),
            (Key::META, modifiers::COMMAND),
        ] {
            if is_pressed(key) {
                m |= flag;
            }
        }
        self.with(|s| s.query(m, &is_pressed));
    }

    /// `obs_hotkey_enable_background_press`
    pub fn enable_background_press(&self, enable: bool) {
        self.lock().thread_disable_press = !enable;
    }

    /// Modificateurs stricts (vrai par défaut, comme `obs_init_hotkeys`).
    pub fn set_strict_modifiers(&self, strict: bool) {
        self.lock().strict_modifiers = strict;
    }

    /// `obs_hotkey_trigger_routed_callback`
    pub fn trigger_routed_callback(&self, id: HotkeyId, pressed: bool) {
        let call = {
            let s = self.lock();
            if !s.reroute {
                return;
            }
            s.hotkeys.get(&id).map(|h| (h.func.clone(), h.info.clone()))
        };
        if let Some((func, info)) = call {
            self.run(func, &info, pressed);
        }
    }

    /// `obs_hotkey_set_callback_routing_func`
    pub fn set_callback_routing_func(&self, router: Option<RouterFn>) {
        self.lock().router = router;
    }

    /// `obs_hotkey_enable_callback_rerouting`
    pub fn enable_callback_rerouting(&self, enable: bool) {
        self.lock().reroute = enable;
    }

    // ------------------------------------------------------------ textes

    /// `obs_set_key_translation`
    pub fn set_key_translation(&self, key: Key, translation: Option<&str>) {
        let mut s = self.lock();
        match translation {
            Some(t) => s.translations.insert(key.0, t.to_owned()),
            None => s.translations.remove(&key.0),
        };
    }

    /// `obs_get_hotkey_translation` : `None` pour `OBS_KEY_NONE`.
    pub fn key_translation(&self, key: Key, default: &str) -> Option<String> {
        if key == Key::NONE {
            return None;
        }
        Some(self.lock().translations.get(&key.0).cloned().unwrap_or_else(|| default.to_owned()))
    }

    pub fn texts(&self) -> Texts {
        self.lock().texts.clone()
    }

    pub fn set_texts(&self, texts: Texts) {
        self.lock().texts = texts;
    }
}

/// Fil qui interroge le clavier toutes les 25 ms (`obs_hotkey_thread`).
pub struct HotkeyThread {
    stop: Arc<(Mutex<bool>, std::sync::Condvar)>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl HotkeyThread {
    /// `is_pressed` lit l'état des touches de la plateforme.
    pub fn spawn(hotkeys: Arc<Hotkeys>, is_pressed: impl Fn(Key) -> bool + Send + 'static) -> Self {
        let stop = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let s = stop.clone();
        let handle = std::thread::Builder::new()
            .name("libobs: hotkey thread".into())
            .spawn(move || {
                let (lock, cv) = &*s;
                let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    let (g, _) = cv
                        .wait_timeout(stopped, std::time::Duration::from_millis(25))
                        .unwrap_or_else(|e| e.into_inner());
                    stopped = g;
                    if *stopped {
                        break;
                    }
                    drop(stopped);
                    hotkeys.query(&is_pressed);
                    stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                }
            })
            .expect("fil des raccourcis");
        Self { stop, handle: Some(handle) }
    }
}

impl Drop for HotkeyThread {
    fn drop(&mut self) {
        *self.stop.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.stop.1.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests;
