//! Downstream Keyer 0.4.5 d'Exeldro réécrit (`downstream-keyer.cpp`,
//! `downstream-keyer-dock.cpp`, `output-source.c`) : des « keyers » en
//! onglets, chacun avec sa liste de scènes, qui posent la scène choisie sur
//! un canal de sortie au-dessus du programme (canaux 7 et suivants du
//! canevas principal, 1 et suivants d'un canevas de plus), avec leurs
//! transitions (générale, d'affichage, de masquage, ou celle de Transition
//! Table), la liaison au changement de scène (« Tie »), les scènes exclues,
//! le masquage automatique, leurs raccourcis, le vendeur WebSocket
//! « downstream-keyer » et la source « Output Source » qui montre un canal.

use crate::scene_hotkeys::{Action, Queue, push};
use obs_data::{Data, DataArray};
use obs_hotkey::{ContextId, HotkeyId, Hotkeys, PairFn, PairId, RegistererType};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(crate) const VENDOR: &str = "downstream-keyer";
/// `output_source_info.id` (la faute est celle du module).
pub(crate) const OUTPUT_ID: &str = "ouput_source";
/// `OutputSource`
pub(crate) const OUTPUT_NAME: &str = "Source de sortie";
/// `DownstreamKeyer`
pub(crate) const TITLE: &str = "Downstream Keyer";
/// `MAX_CHANNELS` de libobs.
pub(crate) const MAX_CHANNELS: i64 = 64;
/// Vue du canevas principal (`_dsks[""]`).
pub(crate) const MAIN: &str = "";
/// Premier canal du canevas principal (1 à 6 : périphériques audio).
const MAIN_FIRST: i64 = 7;
/// `DefaultName`
pub(crate) const DEFAULT_NAME: &str = "DSK 1";
/// Noms des raccourcis : ceux du module en anglais (`EnableDSK`,
/// `DisableDSK`, `EnableTie`, `DisableTie`), gardés pour retrouver les
/// touches d'une collection d'OBS ; leurs descriptions en français.
const SHOW_ON: (&str, &str) = ("Show on", "Afficher sur");
const HIDE_ON: (&str, &str) = ("Hide on", "Masquer sur");
const ENABLE_TIE: (&str, &str) = ("Enable Tie", "Activer le lien de");
const DISABLE_TIE: (&str, &str) = ("Disable Tie", "Désactiver le lien de");
/// `channel_names` d'`output-source.c`, traduits comme OBS.
pub(crate) const CHANNEL_NAMES: [&str; 7] =
    ["Programme", "Audio du bureau", "Audio du bureau 2", "Mic/Aux", "Mic/Aux 2", "Mic/Aux 3", "Mic/Aux 4"];

/// `transitionType`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Match = 0,
    Show = 1,
    Hide = 2,
    Override = 3,
}

impl Kind {
    /// Clés de `Save` (nom, durée).
    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Kind::Match => ("transition", "transition_duration"),
            Kind::Show => ("show_transition", "show_transition_duration"),
            Kind::Hide => ("hide_transition", "hide_transition_duration"),
            Kind::Override => ("", ""),
        }
    }
}

/// Transition d'un keyer : son nom (vide : aucune) et sa durée.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tr {
    pub name: String,
    pub ms: i64,
}

impl Default for Tr {
    fn default() -> Self {
        Self { name: String::new(), ms: 300 }
    }
}

/// Ce qu'un raccourci demande à un keyer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    /// `enable_DSK_hotkey` de la scène (clé de la ligne).
    Show(u64),
    /// `disable_DSK_hotkey`
    Hide(u64),
    /// `null_hotkey`
    Null,
    /// `enable_tie_hotkey` / `disable_tie_hotkey`
    Tie(bool),
}

/// Ligne de la liste des scènes d'un keyer.
pub(crate) struct Entry {
    pub key: u64,
    pub name: String,
    /// Scène trouvée au chargement ou à l'ajout (renommage et suppression
    /// suivis par elle).
    uuid: Option<String>,
    /// Paire « Show on » / « Hide on » inscrite sur la scène.
    pair: Option<PairId>,
    /// Ligne choisie, vue par le fil des raccourcis.
    shown: Arc<AtomicBool>,
}

/// Un onglet du dock (`DownstreamKeyer`).
pub(crate) struct Keyer {
    pub id: u64,
    /// `objectName()` : nom à la création, celui des requêtes et des
    /// raccourcis (« Renommer » ne change que l'onglet, comme le module).
    pub object: String,
    /// `tabText` : nom affiché et enregistré.
    pub tab: String,
    pub channel: i64,
    pub scenes: Vec<Entry>,
    /// Ligne choisie (`selectedItems`) et ligne courante (`currentItem`).
    pub selected: Option<usize>,
    pub current: Option<usize>,
    pub tie: bool,
    /// Générale, d'affichage, de masquage.
    pub tr: [Tr; 3],
    pub hide_after: i64,
    pub exclude: BTreeSet<String>,
    hide_at: Option<Instant>,
    next_entry: u64,
    null_hk: Option<HotkeyId>,
    tie_pair: Option<PairId>,
    tie_flag: Arc<AtomicBool>,
}

/// Ce que montre un canal (`obs_view_get_source`) : la scène A, et B
/// pendant la transition qui y joue.
#[derive(Clone, Debug, Default)]
pub(crate) struct Slot {
    pub a: Option<String>,
    pub next: Option<Next>,
    /// Le canal tient une transition du keyer (passée par
    /// `obs_transition_start`), même finie.
    pub held: bool,
}

/// Transition en cours sur un canal.
#[derive(Clone, Debug)]
pub(crate) struct Next {
    pub b: Option<String>,
    pub id: String,
    pub settings: Data,
    pub start: Instant,
    pub ms: u32,
    /// Clé du stinger qui la joue.
    pub stinger: Option<String>,
}

impl Slot {
    /// `obs_transition_get_active_source` : B pendant la transition.
    pub fn active(&self) -> Option<&str> {
        match &self.next {
            Some(n) => n.b.as_deref(),
            None => self.a.as_deref(),
        }
    }

    /// Le canal a une source (`obs_get_output_source` non nul).
    pub fn occupied(&self) -> bool {
        self.held || self.a.is_some() || self.next.is_some()
    }

    /// Avancement de la transition (`calc_time`).
    pub fn t(&self, now: Instant) -> f32 {
        let Some(n) = &self.next else { return 1.0 };
        let d = Duration::from_millis(u64::from(n.ms));
        let e = now.saturating_duration_since(n.start);
        if d.is_zero() || e >= d { 1.0 } else { (e.as_nanos() as f64 / d.as_nanos() as f64) as f32 }
    }

    /// Fin de la transition : B reste ; rend le stinger à arrêter.
    fn tick(&mut self, now: Instant) -> Option<String> {
        if self.next.is_some() && self.t(now) >= 1.0 {
            let n = self.next.take()?;
            self.a = n.b;
            return n.stinger;
        }
        None
    }
}

pub(crate) type Channels = BTreeMap<(String, i64), Slot>;

/// Un dock : celui du canevas principal ou d'un canevas de plus.
pub(crate) struct View {
    /// Nom du canevas (`MAIN` : le principal).
    pub name: String,
    /// `outputChannel` : canal du premier keyer.
    pub channel: i64,
    pub keyers: Vec<Keyer>,
    /// Onglet affiché.
    pub tab: usize,
}

/// Ce que le keyer lit de l'application.
pub(crate) trait Env {
    /// Scène nommée de la vue (`obs_get_source_by_name`,
    /// `obs_canvas_get_source_by_name`) : son uuid.
    fn scene_uuid(&self, view: &str, name: &str) -> Option<String>;
    /// Nom d'une source par uuid.
    fn source_name(&self, uuid: &str) -> Option<String>;
    /// Transition nommée de la liste (`get_transitions`) : type et réglages.
    fn transition(&self, name: &str) -> Option<(String, Data)>;
    /// `get_transition_table_transition`
    fn table(&self, from: &str, to: &str) -> (String, i32);
    /// Stinger prêt et lancé (`obs_transition_start`) : sa durée fixe.
    fn stinger_start(&mut self, key: &str, name: &str, settings: &Data) -> u32;
    fn stinger_stop(&mut self, key: &str);
    /// Scène du canal 0 de la vue (`obs_frontend_get_current_scene`).
    fn current_scene(&self, view: &str) -> Option<String>;
    /// Scène que « + » ajoute : l'aperçu en mode studio.
    fn add_scene(&self, view: &str) -> Option<String>;
    /// Contexte de raccourcis d'une scène.
    fn scene_ctx(&self, uuid: &str) -> Option<ContextId>;
    fn now(&self) -> Instant;
}

fn stinger_key(keyer: u64, kind: Kind) -> String {
    format!("k\u{0}{keyer}\u{0}{}", kind as u8)
}

impl Keyer {
    fn new(id: u64, name: &str, channel: i64, hk: &Arc<Hotkeys>, queue: &Queue) -> Self {
        let mut k = Self {
            id,
            object: name.to_owned(),
            tab: name.to_owned(),
            channel,
            scenes: Vec::new(),
            selected: None,
            current: None,
            tie: false,
            tr: Default::default(),
            hide_after: 0,
            exclude: BTreeSet::new(),
            hide_at: None,
            next_entry: 0,
            null_hk: None,
            tie_pair: None,
            tie_flag: Arc::new(AtomicBool::new(false)),
        };
        // `obs_hotkey_register_frontend` (« Hide on <nom> ») et la paire
        // du lien.
        let q = queue.clone();
        k.null_hk = Some(hk.register_frontend(
            &format!("{} {name}", HIDE_ON.0),
            &format!("{} {name}", HIDE_ON.1),
            move |_, _, pressed| {
                if pressed {
                    push(&q, Action::Dsk { keyer: id, op: Op::Null });
                }
            },
        ));
        let f = |on: bool| -> PairFn {
            let (q, flag) = (queue.clone(), k.tie_flag.clone());
            Arc::new(move |_, _, pressed| {
                if !pressed || flag.load(Ordering::SeqCst) == on {
                    return false;
                }
                flag.store(on, Ordering::SeqCst);
                push(&q, Action::Dsk { keyer: id, op: Op::Tie(on) });
                true
            })
        };
        k.tie_pair = Some(hk.register_pair_frontend(
            [&format!("{} {name}", ENABLE_TIE.0), &format!("{} {name}", DISABLE_TIE.0)],
            [&format!("{} {name}", ENABLE_TIE.1), &format!("{} {name}", DISABLE_TIE.1)],
            [f(true), f(false)],
        ));
        k
    }

    /// `~DownstreamKeyer` : ses raccourcis retirés.
    fn release(&mut self, hk: &Hotkeys) {
        if let Some(id) = self.null_hk.take() {
            hk.unregister(id);
        }
        if let Some(p) = self.tie_pair.take() {
            hk.unregister_pair(p);
        }
        for e in &mut self.scenes {
            if let Some(p) = e.pair.take() {
                hk.unregister_pair(p);
            }
        }
    }

    fn entry(&mut self, name: &str, uuid: Option<String>) -> Entry {
        self.next_entry += 1;
        Entry { key: self.next_entry, name: name.to_owned(), uuid, pair: None, shown: Arc::new(AtomicBool::new(false)) }
    }

    /// `obs_hotkey_pair_register_source` sur la scène de chaque ligne qui
    /// n'a pas encore la sienne.
    fn ensure_pairs(&mut self, hk: &Arc<Hotkeys>, queue: &Queue, env: &dyn Env) {
        let (id, object) = (self.id, self.object.clone());
        for e in self.scenes.iter_mut().filter(|e| e.pair.is_none()) {
            let Some(ctx) = e.uuid.as_deref().and_then(|u| env.scene_ctx(u)) else { continue };
            let f = |on: bool| -> PairFn {
                let (q, flag, key) = (queue.clone(), e.shown.clone(), e.key);
                Arc::new(move |_, _, pressed| {
                    if !pressed || flag.load(Ordering::SeqCst) == on {
                        return false;
                    }
                    flag.store(on, Ordering::SeqCst);
                    push(&q, Action::Dsk { keyer: id, op: if on { Op::Show(key) } else { Op::Hide(key) } });
                    true
                })
            };
            e.pair = Some(hk.register_pair(
                Some(ctx),
                RegistererType::Source,
                None,
                [&format!("{} {object}", SHOW_ON.0), &format!("{} {object}", HIDE_ON.0)],
                [&format!("{} {object}", SHOW_ON.1), &format!("{} {object}", HIDE_ON.1)],
                [f(true), f(false)],
            ));
        }
    }

    /// États vus par le fil des raccourcis.
    fn sync_flags(&self) {
        self.tie_flag.store(self.tie, Ordering::SeqCst);
        for (i, e) in self.scenes.iter().enumerate() {
            e.shown.store(self.selected == Some(i), Ordering::SeqCst);
        }
    }

    fn remove_entry(&mut self, i: usize, hk: &Hotkeys) {
        let e = self.scenes.remove(i);
        if let Some(p) = e.pair {
            hk.unregister_pair(p);
        }
        let fix = |x: &mut Option<usize>| {
            *x = match *x {
                Some(j) if j == i => None,
                Some(j) if j > i => Some(j - 1),
                o => o,
            }
        };
        fix(&mut self.selected);
        fix(&mut self.current);
    }

    /// `findItems(…, Qt::MatchFixedString)` : sans tenir compte de la casse.
    fn find(&self, name: &str) -> Option<usize> {
        self.scenes.iter().position(|e| e.name.to_lowercase() == name.to_lowercase())
    }

    /// `add_scene` : avant la ligne `row` (au bout si hors de la liste).
    fn insert(&mut self, name: &str, uuid: Option<String>, row: i64) {
        let row = if row < 0 || row as usize > self.scenes.len() { self.scenes.len() } else { row as usize };
        let e = self.entry(name, uuid);
        self.scenes.insert(row, e);
        let shift = |x: &mut Option<usize>| {
            if let Some(j) = x
                && *j >= row
            {
                *j += 1;
            }
        };
        shift(&mut self.selected);
        shift(&mut self.current);
    }

    /// `ChangeSceneIndex` : la ligne courante déplacée, choisie sans être
    /// appliquée (signaux bloqués).
    fn move_current(&mut self, offset: i64) -> bool {
        let Some(idx) = self.current else { return false };
        let to = idx as i64 + offset;
        if to < 0 || to as usize >= self.scenes.len() {
            return false;
        }
        let e = self.scenes.remove(idx);
        self.scenes.insert(to as usize, e);
        self.current = Some(to as usize);
        self.selected = Some(to as usize);
        true
    }

    /// `SetTransition` : seulement une transition de la liste.
    pub fn set_transition(&mut self, kind: Kind, name: &str, env: &dyn Env) {
        if kind == Kind::Override {
            return;
        }
        self.tr[kind as usize].name = if env.transition(name).is_some() { name.to_owned() } else { String::new() };
    }

    /// `Save`
    fn to_data(&self, hk: &Hotkeys) -> Data {
        let mut d = Data::new();
        d.set_string("name", &self.tab);
        for kind in [Kind::Match, Kind::Show, Kind::Hide] {
            let (n, ms) = kind.keys();
            let t = &self.tr[kind as usize];
            d.set_string(n, &t.name);
            d.set_int(ms, t.ms);
        }
        d.set_int("hide_after", self.hide_after);
        d.set_bool("tie", self.tie);
        let mut scenes = DataArray::new();
        for e in &self.scenes {
            let mut s = Data::new();
            s.set_string("name", &e.name);
            scenes.push(s);
        }
        d.set_array("scenes", scenes);
        d.set_string("scene", self.current.and_then(|i| self.scenes.get(i)).map_or("", |e| e.name.as_str()));
        d.set_array("null_hotkey", self.null_hk.and_then(|h| hk.save(h)).unwrap_or_default());
        let (e, dis) = self.tie_pair.map(|p| hk.pair_save(p)).unwrap_or_default();
        d.set_array("enable_tie_hotkey", e.unwrap_or_default());
        d.set_array("disable_tie_hotkey", dis.unwrap_or_default());
        let mut ex = DataArray::new();
        for n in &self.exclude {
            let mut s = Data::new();
            s.set_string("name", n);
            ex.push(s);
        }
        d.set_array("exclude_scenes", ex);
        d
    }
}

/// Le module : ses docks, les canaux qu'il tient, ses événements.
pub(crate) struct Dsk {
    hk: Arc<Hotkeys>,
    queue: Queue,
    pub views: Vec<View>,
    pub channels: Channels,
    next_id: u64,
    loaded: bool,
    /// Scène au programme vue à l'image précédente
    /// (`OBS_FRONTEND_EVENT_SCENE_CHANGED`).
    last_scene: Option<Option<String>>,
    /// Ce qui est rangé dans la collection.
    saved: Option<Data>,
    /// `dsk_scene_changed` à envoyer.
    pub events: Vec<Data>,
    /// Fenêtre « Nom du Downstream Keyer ? » : (renommer, nom saisi).
    pub ask: Option<(bool, String)>,
}

/// Clés d'une vue dans les données du module.
fn keys(view: &str) -> (String, String) {
    if view.is_empty() {
        ("downstream_keyers_channel".into(), "downstream_keyers".into())
    } else {
        (format!("{view}_downstream_keyers_channel"), format!("{view}_downstream_keyers"))
    }
}

/// Premier canal permis d'une vue.
fn first_channel(view: &str) -> i64 {
    if view.is_empty() { MAIN_FIRST } else { 1 }
}

impl Dsk {
    pub fn new(hk: Arc<Hotkeys>, queue: Queue) -> Self {
        Self {
            hk,
            queue,
            views: Vec::new(),
            channels: Channels::new(),
            next_id: 0,
            loaded: false,
            last_scene: None,
            saved: None,
            events: Vec::new(),
            ask: None,
        }
    }

    fn new_keyer(&mut self, name: &str, channel: i64) -> Keyer {
        self.next_id += 1;
        Keyer::new(self.next_id, name, channel, &self.hk, &self.queue)
    }

    /// `ClearKeyers` de chaque dock : raccourcis retirés, canaux vidés.
    pub fn clear(&mut self, env: &mut dyn Env) {
        for v in &mut self.views {
            for k in &mut v.keyers {
                k.release(&self.hk);
            }
        }
        self.views.clear();
        for slot in self.channels.values_mut() {
            if let Some(s) = slot.next.take().and_then(|n| n.stinger) {
                env.stinger_stop(&s);
            }
        }
        self.channels.clear();
        self.loaded = false;
        self.last_scene = None;
        self.saved = None;
        self.ask = None;
    }

    /// `frontend_save_load` à l'ouverture d'une collection : le dock
    /// principal et ceux des canevas nommés (`refresh_canvas`).
    pub fn load(&mut self, modules: Option<&Data>, canvases: &[String], env: &mut dyn Env) {
        self.clear(env);
        let empty = Data::new();
        let m = modules.unwrap_or(&empty);
        self.add_view(MAIN, m, env);
        for c in canvases.iter().filter(|c| !c.is_empty()) {
            self.add_view(c, m, env);
        }
        self.loaded = true;
        self.saved = Some(self.to_data());
    }

    /// `add_dock` puis `Load` d'une vue.
    fn add_view(&mut self, name: &str, m: &Data, env: &mut dyn Env) {
        let (ck, ak) = keys(name);
        let first = first_channel(name);
        let mut channel = m.get_int(&ck);
        if channel < first || channel >= MAX_CHANNELS {
            channel = first;
        }
        let mut keyers = Vec::new();
        match m.get_array(&ak) {
            Some(a) if !a.is_empty() => {
                for (i, kd) in a.iter().enumerate() {
                    let mut k = self.new_keyer(kd.get_string("name"), channel + i as i64);
                    self.load_keyer(&mut k, name, kd, env);
                    keyers.push(k);
                }
            }
            _ => keyers.push(self.new_keyer(DEFAULT_NAME, channel)),
        }
        self.views.push(View { name: name.to_owned(), channel, keyers, tab: 0 });
    }

    /// `DownstreamKeyer::Load`
    fn load_keyer(&mut self, k: &mut Keyer, view: &str, d: &Data, env: &mut dyn Env) {
        for kind in [Kind::Match, Kind::Show, Kind::Hide] {
            let (n, ms) = kind.keys();
            k.set_transition(kind, d.get_string(n), env);
            k.tr[kind as usize].ms = d.get_int(ms);
        }
        k.hide_after = d.get_int("hide_after");
        k.tie = d.get_bool("tie");
        let scene = d.get_string("scene");
        for s in d.get_array("scenes").into_iter().flatten() {
            let name = s.get_string("name");
            let uuid = env.scene_uuid(view, name);
            let e = k.entry(name, uuid.clone());
            k.scenes.push(e);
            if name == scene {
                // Le canal montre la scène tout de suite, sans transition.
                if let Some(u) = uuid {
                    self.channels.insert((view.to_owned(), k.channel), Slot { a: Some(u), ..Slot::default() });
                }
                k.current = Some(k.scenes.len() - 1);
                k.selected = k.current;
            }
        }
        if let Some(h) = k.null_hk
            && let Some(a) = d.get_array("null_hotkey")
        {
            self.hk.load(h, a);
        }
        if let Some(p) = k.tie_pair {
            self.hk.pair_load(p, d.get_array("enable_tie_hotkey"), d.get_array("disable_tie_hotkey"));
        }
        k.exclude =
            d.get_array("exclude_scenes").into_iter().flatten().map(|s| s.get_string("name").to_owned()).collect();
        k.ensure_pairs(&self.hk, &self.queue, env);
        k.sync_flags();
    }

    /// Données du module rangées dans `modules` de la collection.
    pub fn to_data(&self) -> Data {
        let mut d = Data::new();
        for v in &self.views {
            let (ck, ak) = keys(&v.name);
            let mut a = DataArray::new();
            for k in &v.keyers {
                a.push(k.to_data(&self.hk));
            }
            d.set_int(&ck, v.channel);
            d.set_array(&ak, a);
        }
        d
    }

    /// À ranger dans la collection : seulement après un changement, pour
    /// ne rien écrire dans celles qui n'en ont pas.
    pub fn take_changes(&mut self) -> Option<Data> {
        if !self.loaded {
            return None;
        }
        let d = self.to_data();
        if self.saved.as_ref() == Some(&d) {
            return None;
        }
        self.saved = Some(d.clone());
        Some(d)
    }

    /// Canevas ajoutés (`OBS_FRONTEND_EVENT_CANVAS_ADDED`) ou retirés
    /// (`remove_canvas`).
    pub fn sync_views(&mut self, canvases: &[String], modules: Option<&Data>, env: &mut dyn Env) {
        if !self.loaded {
            return;
        }
        let gone: Vec<usize> = (0..self.views.len())
            .rev()
            .filter(|&i| !self.views[i].name.is_empty() && !canvases.contains(&self.views[i].name))
            .collect();
        for i in gone {
            let mut v = self.views.remove(i);
            for k in &mut v.keyers {
                k.release(&self.hk);
            }
            self.channels.retain(|(view, _), _| *view != v.name);
        }
        let empty = Data::new();
        for c in canvases.iter().filter(|c| !c.is_empty()) {
            if !self.views.iter().any(|v| v.name == *c) {
                self.add_view(c, modules.unwrap_or(&empty), env);
            }
        }
    }

    fn find_keyer(&self, id: u64) -> Option<(usize, usize)> {
        self.views.iter().enumerate().find_map(|(vi, v)| v.keyers.iter().position(|k| k.id == id).map(|ki| (vi, ki)))
    }

    /// Clé du canal d'un keyer.
    fn slot_key(&self, vi: usize, ki: usize) -> (String, i64) {
        (self.views[vi].name.clone(), self.views[vi].keyers[ki].channel)
    }

    /// `apply_source` : la scène `new` (uuid) passe sur le canal du keyer,
    /// avec la transition qui convient.
    pub fn apply_source(&mut self, vi: usize, ki: usize, new: Option<String>, env: &mut dyn Env) {
        let now = env.now();
        let key = self.slot_key(vi, ki);
        let k = &mut self.views[vi].keyers[ki];
        if new.is_some() && k.hide_after > 0 {
            k.hide_at = Some(now + Duration::from_millis(k.hide_after as u64));
        }
        let prev = self.channels.get(&key).and_then(|s| s.active().map(str::to_owned));
        if prev == new {
            return;
        }
        let k = &self.views[vi].keyers[ki];
        let has = |kind: Kind| {
            let t = &k.tr[kind as usize];
            (!t.name.is_empty() && env.transition(&t.name).is_some()).then(|| (t.name.clone(), t.ms, kind))
        };
        let name = |u: &Option<String>| u.as_deref().and_then(|u| env.source_name(u)).unwrap_or_default();
        let (old_name, new_name) = (name(&prev), name(&new));
        let chosen = match (&prev, &new) {
            (None, Some(_)) if has(Kind::Show).is_some() => has(Kind::Show),
            (Some(_), None) if has(Kind::Hide).is_some() => has(Kind::Hide),
            _ => {
                let (t, ms) = env.table(&old_name, &new_name);
                if !t.is_empty() && env.transition(&t).is_some() {
                    Some((t, i64::from(ms), Kind::Override))
                } else {
                    has(Kind::Match)
                }
            }
        };
        let (object, channel, id) = (k.object.clone(), k.channel, k.id);
        let how = chosen.and_then(|(n, ms, kind)| env.transition(&n).map(|(tid, s)| (tid, s, n, ms, kind)));
        let slot = self.channels.entry(key).or_default();
        if let Some(s) = slot.next.take().and_then(|n| n.stinger) {
            env.stinger_stop(&s);
        }
        match how {
            // `obs_set_output_source`
            None => {
                *slot = Slot { a: new.clone(), next: None, held: false };
            }
            // `obs_transition_set` (A : ce qui était montré) puis
            // `obs_transition_start`.
            Some((tid, settings, tname, ms, kind)) => {
                slot.a = prev.clone();
                slot.held = true;
                if crate::video::instant(&tid) {
                    slot.a = new.clone();
                } else {
                    let stinger = (tid == crate::video::STINGER).then(|| stinger_key(id, kind));
                    let ms = match &stinger {
                        Some(sk) => env.stinger_start(sk, &tname, &settings),
                        None => ms.clamp(0, i64::from(u32::MAX)) as u32,
                    };
                    slot.next = Some(Next { b: new.clone(), id: tid, settings, start: now, ms, stinger });
                }
            }
        }
        let mut ev = Data::new();
        ev.set_string("dsk_name", &object);
        ev.set_int("dsk_channel", channel);
        ev.set_string("new_scene", &new_name);
        ev.set_string("old_scene", &old_name);
        self.events.push(ev);
    }

    /// `apply_selected_source`
    pub fn apply_selected(&mut self, vi: usize, ki: usize, env: &mut dyn Env) {
        let v = &self.views[vi];
        let k = &v.keyers[ki];
        let new = k.selected.and_then(|i| k.scenes.get(i)).and_then(|e| env.scene_uuid(&v.name, &e.name));
        self.apply_source(vi, ki, new, env);
    }

    /// `on_scenesList_itemSelectionChanged`
    fn selection_changed(&mut self, vi: usize, ki: usize, env: &mut dyn Env) {
        self.views[vi].keyers[ki].sync_flags();
        if !self.views[vi].keyers[ki].tie {
            self.apply_selected(vi, ki, env);
        }
    }

    /// Clic sur une ligne : courante et choisie.
    pub fn click(&mut self, vi: usize, ki: usize, row: usize, env: &mut dyn Env) {
        let k = &mut self.views[vi].keyers[ki];
        if row >= k.scenes.len() {
            return;
        }
        k.current = Some(row);
        if k.selected != Some(row) {
            k.selected = Some(row);
            self.selection_changed(vi, ki, env);
        }
    }

    /// `on_actionSceneNull_triggered`
    pub fn null(&mut self, vi: usize, ki: usize, env: &mut dyn Env) {
        let k = &mut self.views[vi].keyers[ki];
        k.current = None;
        if k.selected.take().is_some() {
            self.selection_changed(vi, ki, env);
        }
    }

    /// `SwitchToScene` : vide, aucune ; sinon la ligne de ce nom choisie.
    fn switch_to(&mut self, vi: usize, ki: usize, scene: &str, env: &mut dyn Env) -> bool {
        if scene.is_empty() {
            self.null(vi, ki, env);
            return true;
        }
        let k = &mut self.views[vi].keyers[ki];
        let Some(i) = k.scenes.iter().position(|e| e.name == scene) else { return false };
        if k.selected != Some(i) {
            k.selected = Some(i);
            self.selection_changed(vi, ki, env);
        }
        true
    }

    /// `on_actionAddScene_triggered` : la scène affichée (l'aperçu en mode
    /// studio), avant la ligne courante.
    pub fn add_current(&mut self, vi: usize, ki: usize, env: &mut dyn Env) {
        let view = self.views[vi].name.clone();
        let Some(name) = env.add_scene(&view) else { return };
        let k = &mut self.views[vi].keyers[ki];
        if k.find(&name).is_none() {
            let row = k.current.map_or(-1, |c| c as i64);
            k.insert(&name, env.scene_uuid(&view, &name), row);
            k.ensure_pairs(&self.hk, &self.queue, env);
            k.sync_flags();
        }
    }

    /// `on_actionRemoveScene_triggered` : la ligne courante.
    pub fn remove_current(&mut self, vi: usize, ki: usize, env: &mut dyn Env) {
        let k = &mut self.views[vi].keyers[ki];
        let Some(i) = k.current else { return };
        let was = k.selected == Some(i);
        k.remove_entry(i, &self.hk);
        if was {
            self.selection_changed(vi, ki, env);
        }
    }

    /// Monter (-1) ou descendre (1) la ligne courante.
    pub fn move_scene(&mut self, vi: usize, ki: usize, offset: i64) {
        let k = &mut self.views[vi].keyers[ki];
        if k.move_current(offset) {
            k.sync_flags();
        }
    }

    /// Ligne déplacée à la souris (`InternalMove`).
    pub fn drag_scene(&mut self, vi: usize, ki: usize, from: usize, to: usize) {
        let k = &mut self.views[vi].keyers[ki];
        if from >= k.scenes.len() || to >= k.scenes.len() || from == to {
            return;
        }
        let sel = k.selected.map(|i| k.scenes[i].key);
        let cur = k.current.map(|i| k.scenes[i].key);
        let e = k.scenes.remove(from);
        k.scenes.insert(to, e);
        let pos = |key: Option<u64>, s: &[Entry]| key.and_then(|key| s.iter().position(|e| e.key == key));
        k.selected = pos(sel, &k.scenes);
        k.current = pos(cur, &k.scenes);
    }

    /// Case « Tie » (`LockedCheckBox`) : rien d'autre ne change.
    pub fn set_tie(&mut self, vi: usize, ki: usize, on: bool) {
        let k = &mut self.views[vi].keyers[ki];
        k.tie = on;
        k.sync_flags();
    }

    /// `SetHideAfter`
    pub fn set_hide_after(&mut self, vi: usize, ki: usize, ms: i64) {
        let k = &mut self.views[vi].keyers[ki];
        k.hide_after = ms;
        if ms == 0 {
            k.hide_at = None;
        }
    }

    /// `SetTransition` d'un keyer : celle qui joue sur son canal est
    /// remplacée ; sans transition, le canal montre la scène choisie.
    pub fn set_transition(&mut self, vi: usize, ki: usize, kind: Kind, name: &str, env: &mut dyn Env) {
        let key = self.slot_key(vi, ki);
        let v = &mut self.views[vi];
        let k = &mut v.keyers[ki];
        let old = k.tr[kind as usize].name.clone();
        k.set_transition(kind, name, env);
        if old.is_empty() || !k.tr[kind as usize].name.is_empty() {
            return;
        }
        // `obs_set_output_source` de la scène choisie quand la transition
        // retirée était sur le canal.
        let held = self.channels.get(&key).is_some_and(|s| s.held);
        if !held {
            return;
        }
        let scene = k.current.and_then(|i| k.scenes.get(i)).and_then(|e| env.scene_uuid(&v.name, &e.name));
        let slot = self.channels.entry(key).or_default();
        if let Some(s) = slot.next.take().and_then(|n| n.stinger) {
            env.stinger_stop(&s);
        }
        *slot = Slot { a: scene, next: None, held: false };
    }

    pub fn set_duration(&mut self, vi: usize, ki: usize, kind: Kind, ms: i64) {
        if kind != Kind::Override {
            self.views[vi].keyers[ki].tr[kind as usize].ms = ms;
        }
    }

    /// `AddExcludeScene` / `RemoveExcludeScene` : la scène au programme
    /// est réévaluée si c'est elle.
    pub fn set_excluded(&mut self, vi: usize, ki: usize, scene: &str, on: bool, env: &mut dyn Env) {
        let k = &mut self.views[vi].keyers[ki];
        if on {
            if !k.exclude.insert(scene.to_owned()) {
                return;
            }
        } else {
            k.exclude.remove(scene);
        }
        let view = self.views[vi].name.clone();
        if env.current_scene(&view).as_deref() == Some(scene) {
            self.keyer_scene_changed(vi, ki, scene, env);
        }
    }

    /// `DownstreamKeyer::SceneChanged`
    fn keyer_scene_changed(&mut self, vi: usize, ki: usize, scene: &str, env: &mut dyn Env) {
        if self.views[vi].keyers[ki].exclude.contains(scene) {
            self.apply_source(vi, ki, None, env);
            return;
        }
        let key = self.slot_key(vi, ki);
        if self.channels.get(&key).and_then(Slot::active).is_none() {
            self.apply_selected(vi, ki, env);
            return;
        }
        if self.views[vi].keyers[ki].tie {
            self.apply_selected(vi, ki, env);
        }
    }

    /// `DownstreamKeyerDock::SceneChanged` de chaque dock.
    fn scene_changed(&mut self, env: &mut dyn Env) {
        for vi in 0..self.views.len() {
            let scene = env.current_scene(&self.views[vi].name).unwrap_or_default();
            for ki in 0..self.views[vi].keyers.len() {
                self.keyer_scene_changed(vi, ki, &scene, env);
            }
        }
    }

    /// `Add` : nouveau keyer au bout (`outputChannel` remis à 7 s'il est
    /// plus bas, comme le module).
    pub fn add_keyer(&mut self, vi: usize, name: &str) {
        let v = &mut self.views[vi];
        if v.channel < MAIN_FIRST || v.channel >= MAX_CHANNELS {
            v.channel = MAIN_FIRST;
        }
        let ch = v.channel + v.keyers.len() as i64;
        let k = self.new_keyer(name, ch);
        let v = &mut self.views[vi];
        v.keyers.push(k);
        v.tab = v.keyers.len() - 1;
    }

    /// `Remove` : le canal du canevas principal est vidé ; un dock vide
    /// reprend un keyer par défaut (`AddDefaultKeyer`).
    pub fn remove_keyer(&mut self, vi: usize, ki: usize, env: &mut dyn Env) {
        let key = self.slot_key(vi, ki);
        let mut k = self.views[vi].keyers.remove(ki);
        k.release(&self.hk);
        if self.views[vi].name.is_empty()
            && let Some(slot) = self.channels.remove(&key)
            && let Some(s) = slot.next.and_then(|n| n.stinger)
        {
            env.stinger_stop(&s);
        }
        let v = &mut self.views[vi];
        if v.keyers.is_empty() {
            let first = first_channel(&v.name);
            if v.channel < first || v.channel >= MAX_CHANNELS {
                v.channel = first;
            }
            let ch = v.channel;
            let k = self.new_keyer(DEFAULT_NAME, ch);
            self.views[vi].keyers.push(k);
        }
        let v = &mut self.views[vi];
        v.tab = v.tab.min(v.keyers.len() - 1);
    }

    /// Onglet déplacé (`tabMoved`) : chaque keyer prend le canal de sa
    /// place (`SetOutputChannel`), ce qu'il montrait avec lui.
    pub fn move_keyer(&mut self, vi: usize, from: usize, to: usize) {
        let v = &mut self.views[vi];
        if from >= v.keyers.len() || to >= v.keyers.len() || from == to {
            return;
        }
        let k = v.keyers.remove(from);
        v.keyers.insert(to, k);
        v.tab = to;
        let view = v.name.clone();
        let mut moved = Vec::new();
        for (i, k) in v.keyers.iter_mut().enumerate() {
            let ch = v.channel + i as i64;
            if k.channel != ch {
                moved.push((k.channel, ch));
                k.channel = ch;
            }
        }
        let taken: Vec<(i64, Option<Slot>)> =
            moved.iter().map(|(old, new)| (*new, self.channels.remove(&(view.clone(), *old)))).collect();
        for (new, slot) in taken {
            match slot {
                Some(s) => {
                    self.channels.insert((view.clone(), new), s);
                }
                None => {
                    self.channels.remove(&(view.clone(), new));
                }
            }
        }
    }

    /// Raccourci d'un keyer.
    pub fn hotkey(&mut self, id: u64, op: Op, env: &mut dyn Env) {
        let Some((vi, ki)) = self.find_keyer(id) else { return };
        match op {
            Op::Null => self.null(vi, ki, env),
            Op::Tie(on) => self.set_tie(vi, ki, on),
            Op::Show(key) | Op::Hide(key) => {
                let k = &mut self.views[vi].keyers[ki];
                let Some(i) = k.scenes.iter().position(|e| e.key == key) else { return };
                let show = matches!(op, Op::Show(_));
                let changed = match (show, k.selected == Some(i)) {
                    (true, false) => {
                        k.selected = Some(i);
                        true
                    }
                    (false, true) => {
                        k.selected = None;
                        true
                    }
                    _ => false,
                };
                if changed {
                    self.selection_changed(vi, ki, env);
                } else {
                    k.sync_flags();
                }
            }
        }
    }

    /// Chaque image : scène renommée ou supprimée, raccourcis des scènes,
    /// masquage automatique (`hideTimer`), transitions finies, changement
    /// de la scène au programme.
    pub fn tick(&mut self, program: Option<&str>, env: &mut dyn Env) {
        if !self.loaded {
            return;
        }
        let now = env.now();
        for vi in 0..self.views.len() {
            for ki in 0..self.views[vi].keyers.len() {
                let k = &mut self.views[vi].keyers[ki];
                // `source_rename` / `source_remove`
                let mut i = 0;
                let mut removed_sel = false;
                while i < k.scenes.len() {
                    match k.scenes[i].uuid.as_deref().map(|u| env.source_name(u)) {
                        Some(None) => {
                            removed_sel |= k.selected == Some(i);
                            k.remove_entry(i, &self.hk);
                            continue;
                        }
                        Some(Some(n)) if n != k.scenes[i].name => k.scenes[i].name = n,
                        _ => {}
                    }
                    i += 1;
                }
                k.ensure_pairs(&self.hk, &self.queue, env);
                if removed_sel {
                    self.selection_changed(vi, ki, env);
                }
                let k = &mut self.views[vi].keyers[ki];
                if k.hide_at.is_some_and(|t| now >= t) {
                    k.hide_at = None;
                    self.null(vi, ki, env);
                }
            }
        }
        for slot in self.channels.values_mut() {
            if let Some(s) = slot.tick(now) {
                env.stinger_stop(&s);
            }
        }
        let p = program.map(str::to_owned);
        if self.last_scene.as_ref() != Some(&p) {
            self.last_scene = Some(p);
            self.scene_changed(env);
        }
    }

    /// Stingers que les keyers ont choisis (créés d'avance comme
    /// `obs_source_duplicate`) : clé, nom, réglages.
    pub fn stingers(&self, env: &dyn Env) -> Vec<(String, String, Data)> {
        let mut out = Vec::new();
        for k in self.views.iter().flat_map(|v| &v.keyers) {
            for kind in [Kind::Match, Kind::Show, Kind::Hide] {
                let n = &k.tr[kind as usize].name;
                if let Some((id, s)) = (!n.is_empty()).then(|| env.transition(n)).flatten()
                    && id == crate::video::STINGER
                {
                    out.push((stinger_key(k.id, kind), n.clone(), s));
                }
            }
        }
        out
    }

    fn view_index(&self, name: &str) -> Option<usize> {
        self.views.iter().position(|v| v.name == name)
    }

    fn keyer_index(&self, vi: usize, object: &str) -> Option<usize> {
        self.views[vi].keyers.iter().position(|k| k.object == object)
    }

    /// Requêtes du vendeur « downstream-keyer » ; `None` : inconnue.
    pub fn vendor(&mut self, kind: &str, d: &Data, env: &mut dyn Env) -> Option<Data> {
        let mut r = Data::new();
        let fail = |r: &mut Data, e: &str| {
            r.set_string("error", e);
            r.set_bool("success", false);
        };
        let known = [
            "get_downstream_keyers",
            "get_downstream_keyer",
            "add_downstream_keyer",
            "remove_downstream_keyer",
            "dsk_get_scene",
            "dsk_select_scene",
            "dsk_add_scene",
            "dsk_remove_scene",
            "dsk_set_tie",
            "dsk_set_transition",
            "dsk_add_exclude_scene",
            "dsk_remove_exclude_scene",
        ];
        if !known.contains(&kind) {
            return None;
        }
        let Some(vi) = self.view_index(d.get_string("view_name")) else {
            // `get_downstream_keyers` ne répond rien pour une vue inconnue.
            if kind != "get_downstream_keyers" {
                fail(&mut r, "'view_name' not found");
            }
            return Some(r);
        };
        if kind == "get_downstream_keyers" {
            let mut a = DataArray::new();
            for k in &self.views[vi].keyers {
                a.push(k.to_data(&self.hk));
            }
            let (ck, ak) = keys(&self.views[vi].name);
            r.set_int(&ck, self.views[vi].channel);
            r.set_array(&ak, a);
            return Some(r);
        }
        let dsk = d.get_string("dsk_name").to_owned();
        let scene = d.get_string("scene").to_owned();
        let need_scene =
            matches!(kind, "dsk_add_scene" | "dsk_remove_scene" | "dsk_add_exclude_scene" | "dsk_remove_exclude_scene");
        if need_scene && scene.is_empty() {
            fail(&mut r, "'scene' not set");
            return Some(r);
        }
        if kind == "dsk_set_tie" && !d.has_user_value("tie") {
            fail(&mut r, "'tie' not set");
            return Some(r);
        }
        if dsk.is_empty() {
            fail(&mut r, "'dsk_name' not set");
            return Some(r);
        }
        let ki = self.keyer_index(vi, &dsk);
        match kind {
            "get_downstream_keyer" => match ki {
                Some(ki) => {
                    r.set_bool("success", true);
                    r.apply(&self.views[vi].keyers[ki].to_data(&self.hk));
                }
                None => fail(&mut r, "No downstream keyer with that name found"),
            },
            "add_downstream_keyer" => {
                if ki.is_some() {
                    fail(&mut r, "'dsk_name' exists");
                } else {
                    self.add_keyer(vi, &dsk);
                    r.set_bool("success", true);
                }
            }
            "remove_downstream_keyer" => match ki {
                Some(ki) => {
                    self.remove_keyer(vi, ki, env);
                    r.set_bool("success", true);
                }
                // Sans `success`, comme le module.
                None => r.set_string("error", "No downstream keyer with that name found"),
            },
            "dsk_get_scene" => {
                let s = ki
                    .and_then(|ki| {
                        let k = &self.views[vi].keyers[ki];
                        k.selected.and_then(|i| k.scenes.get(i)).map(|e| e.name.clone())
                    })
                    .unwrap_or_default();
                r.set_string("scene", &s);
                r.set_bool("success", true);
            }
            "dsk_select_scene" => {
                let ok = ki.is_some_and(|ki| self.switch_to(vi, ki, &scene, env));
                r.set_bool("success", ok);
            }
            "dsk_add_scene" => {
                let ok = ki.is_some_and(|ki| {
                    let view = self.views[vi].name.clone();
                    let k = &mut self.views[vi].keyers[ki];
                    if k.find(&scene).is_some() {
                        return true;
                    }
                    let Some(uuid) = env.scene_uuid(&view, &scene) else { return false };
                    k.insert(&scene, Some(uuid), d.get_int("insertBeforeRow"));
                    k.ensure_pairs(&self.hk, &self.queue, env);
                    k.sync_flags();
                    true
                });
                r.set_bool("success", ok);
            }
            "dsk_remove_scene" => {
                let ok = ki.is_some_and(|ki| {
                    let k = &mut self.views[vi].keyers[ki];
                    let Some(i) = k.scenes.iter().position(|e| e.name == scene) else { return false };
                    let was = k.selected == Some(i);
                    k.remove_entry(i, &self.hk);
                    if was {
                        self.selection_changed(vi, ki, env);
                    }
                    true
                });
                r.set_bool("success", ok);
            }
            "dsk_set_tie" => {
                if let Some(ki) = ki {
                    self.set_tie(vi, ki, d.get_bool("tie"));
                }
                r.set_bool("success", ki.is_some());
            }
            "dsk_set_transition" => {
                let kind = match d.get_string("transition_type") {
                    "show" | "Show" => Kind::Show,
                    "hide" | "Hide" => Kind::Hide,
                    _ => Kind::Match,
                };
                if let Some(ki) = ki {
                    let t = d.get_string("transition").to_owned();
                    self.set_transition(vi, ki, kind, &t, env);
                    self.set_duration(vi, ki, kind, d.get_int("transition_duration"));
                }
                r.set_bool("success", true);
            }
            "dsk_add_exclude_scene" | "dsk_remove_exclude_scene" => {
                if let Some(ki) = ki {
                    self.set_excluded(vi, ki, &scene, kind == "dsk_add_exclude_scene", env);
                }
                r.set_bool("success", ki.is_some());
            }
            _ => return None,
        }
        Some(r)
    }

    /// Noms des vues (`get_view_name`).
    pub fn view_names(&self) -> Vec<String> {
        self.views.iter().map(|v| v.name.clone()).collect()
    }
}

/// `output_source_properties` : la vue (quand il y a des canevas), le
/// canal, la couleur de secours. `labels` : noms des canaux de chaque vue
/// avec ce qu'ils montrent (`view_changed`).
pub(crate) fn output_properties(views: &[(String, Vec<String>)]) -> obs_properties::Properties {
    use obs_properties::{ComboFormat, ComboType, ListValue, Properties, PropertyContainer};
    let mut p = Properties::new();
    if views.len() > 1
        && let Some(list) = p.add_list("view", "Vue", ComboType::List, ComboFormat::String)
    {
        for (v, _) in views {
            list.list_add_string(v, v);
        }
        let labels: Vec<(String, Vec<String>)> = views.to_vec();
        list.set_modified_callback(move |props: &mut Properties, _: &str, s: &mut Data| {
            let view = s.get_string("view");
            let Some((_, names)) = labels.iter().find(|(v, _)| v == view) else { return false };
            let Some(list) = props.get_mut("channel") else { return false };
            let mut changed = false;
            for (i, n) in names.iter().enumerate() {
                let same =
                    list.list().and_then(|d| d.items.get(i)).is_some_and(|it| it.name.as_deref() == Some(n.as_str()));
                if !same {
                    list.list_item_remove(i);
                    list.list_insert(i, Some(n), ListValue::Int(i as i64));
                    changed = true;
                }
            }
            changed
        });
    }
    if let Some(list) = p.add_list("channel", "Canal", ComboType::List, ComboFormat::Int) {
        for i in 0..MAX_CHANNELS {
            let n = CHANNEL_NAMES.get(i as usize).map_or_else(|| i.to_string(), |s| (*s).to_owned());
            list.list_add_int(&n, i);
        }
    }
    p.add_color("color", "Couleur de secours");
    p
}

/// Noms des canaux d'une vue pour la liste (`view_changed`) : le nom du
/// canal (son numéro hors des sept premiers, et hors du canal 0 d'un
/// canevas), suivi de ce qu'il montre.
pub(crate) fn channel_labels(view: &str, shown: impl Fn(i64) -> Option<String>) -> Vec<String> {
    (0..MAX_CHANNELS)
        .map(|i| {
            let mut s = if i as usize >= CHANNEL_NAMES.len() || (!view.is_empty() && i > 0) {
                i.to_string()
            } else {
                CHANNEL_NAMES[i as usize].to_owned()
            };
            if let Some(n) = shown(i) {
                s.push_str(" - ");
                s.push_str(&n);
            }
            s
        })
        .collect()
}

// ------------------------------------------------------------ application

use crate::App;
use crate::model::Loaded;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;

/// L'application vue par les keyers.
struct AppEnv<'a> {
    l: &'a Loaded,
    table: &'a crate::transition_table::Table,
    video: Option<&'a mut crate::video::Video>,
    scene_hk: &'a [crate::scene_hotkeys::SceneHotkeys],
    program: &'a str,
    preview: &'a str,
    studio: bool,
    now: Instant,
}

/// Scène que montre un canevas de plus (sa scène en cours, sinon la
/// première).
fn canvas_scene(l: &Loaded, view: &str) -> Option<String> {
    let (info, names) = l.canvases.iter().find(|(c, _)| c.name == view)?;
    if names.contains(&info.current_scene) { Some(info.current_scene.clone()) } else { names.first().cloned() }
}

impl Env for AppEnv<'_> {
    fn scene_uuid(&self, view: &str, name: &str) -> Option<String> {
        if view.is_empty() {
            let (s, _) = self.l.scene(name)?;
            return self.l.canvas_of(name).is_none().then(|| s.uuid.clone());
        }
        let (_, names) = self.l.canvases.iter().find(|(c, _)| c.name == view)?;
        if !names.iter().any(|n| n == name) {
            return None;
        }
        self.l.scene(name).map(|(s, _)| s.uuid.clone())
    }
    fn source_name(&self, uuid: &str) -> Option<String> {
        self.l.scenes.iter().find(|(s, _)| s.uuid == uuid).map(|(s, _)| s.name.clone())
    }
    fn transition(&self, name: &str) -> Option<(String, Data)> {
        if name.is_empty() || !crate::scene_transition::names(self.l).iter().any(|n| n == name) {
            return None;
        }
        crate::scene_transition::definition(self.l, name)
    }
    fn table(&self, from: &str, to: &str) -> (String, i32) {
        crate::transition_table::get_transition(self.table, crate::transition_table::MAIN, from, to)
    }
    fn stinger_start(&mut self, key: &str, name: &str, settings: &Data) -> u32 {
        self.video.as_mut().map_or(0, |v| v.keyer_stinger_start(key, name, settings))
    }
    fn stinger_stop(&mut self, key: &str) {
        if let Some(v) = self.video.as_mut() {
            v.keyer_stinger_stop(key);
        }
    }
    fn current_scene(&self, view: &str) -> Option<String> {
        if view.is_empty() {
            return self.l.scene(self.program).map(|(s, _)| s.name.clone());
        }
        canvas_scene(self.l, view)
    }
    fn add_scene(&self, view: &str) -> Option<String> {
        if view.is_empty() {
            let n = if self.studio { self.preview } else { self.program };
            return self.l.scene(n).filter(|_| self.l.canvas_of(n).is_none()).map(|(s, _)| s.name.clone());
        }
        canvas_scene(self.l, view)
    }
    fn scene_ctx(&self, uuid: &str) -> Option<ContextId> {
        self.scene_hk.iter().find(|h| h.uuid == uuid).map(|h| h.ctx)
    }
    fn now(&self) -> Instant {
        self.now
    }
}

/// Ce que le dock demande.
enum UiAct {
    View(usize),
    Tab(usize),
    MoveTab(usize, usize),
    Click(usize),
    DragRow(usize, usize),
    AddScene,
    RemoveScene,
    Up,
    Down,
    Null,
    Tie(bool),
    Ask(bool),
    Remove,
    Transition(Kind, String),
    Duration(Kind, i64),
    Exclude(String, bool),
    HideAfter(i64),
}

/// Onglet ou ligne saisis à la souris.
struct TabDrag(usize);
struct RowDrag(usize);

impl App {
    /// Les keyers avec l'application vue par eux.
    fn with_dsk<R>(&mut self, f: impl FnOnce(&mut Dsk, &mut AppEnv) -> R) -> Option<R> {
        let Ok(l) = &self.loaded else { return None };
        let mut env = AppEnv {
            l,
            table: &self.ttable.stored.table,
            video: self.video.as_mut(),
            scene_hk: &self.scene_hk,
            program: &self.program,
            preview: &self.scene,
            studio: self.studio,
            now: Instant::now(),
        };
        Some(f(&mut self.dsk, &mut env))
    }

    /// Canevas nommés non privés (`obs_enum_canvases`).
    fn dsk_canvases(&self) -> Vec<String> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        l.canvases.iter().filter(|(c, _)| !c.private && !c.name.is_empty()).map(|(c, _)| c.name.clone()).collect()
    }

    /// Ouverture d'une collection : ses keyers.
    pub(crate) fn load_downstream_keyers(&mut self) {
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned());
        let canvases = self.dsk_canvases();
        if self.with_dsk(|d, env| d.load(modules.as_ref(), &canvases, env)).is_none() {
            let mut none = NoEnv;
            self.dsk.clear(&mut none);
        }
        self.dsk_strips = Vec::new();
    }

    /// Chaque image : canevas suivis, keyers avancés, événements envoyés,
    /// collection tenue à jour, canaux donnés au moteur vidéo.
    pub(crate) fn downstream_keyer_tick(&mut self) {
        let canvases = self.dsk_canvases();
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned());
        let program = self.program.clone();
        self.with_dsk(|d, env| {
            d.sync_views(&canvases, modules.as_ref(), env);
            d.tick(Some(&program), env);
        });
        for ev in std::mem::take(&mut self.dsk.events) {
            let data = serde_json::from_str::<serde_json::Value>(&ev.to_json()).unwrap_or_default();
            let v = serde_json::json!({"vendorName": VENDOR, "eventType": "dsk_scene_changed", "eventData": data});
            if let Some(s) = &self.ws {
                s.broadcast(crate::ws_server::sub::VENDORS, "VendorEvent", Some(v));
            }
        }
        if let Some(d) = self.dsk.take_changes()
            && let Some(doc) = self.doc.as_mut()
        {
            doc.set_modules(&d);
        }
        let slots: Vec<((String, i64), Slot)> =
            self.dsk.channels.iter().filter(|(_, s)| s.occupied()).map(|(k, s)| (k.clone(), s.clone())).collect();
        let stingers = self.with_dsk(|d, env| d.stingers(env)).unwrap_or_default();
        // Scènes des canaux du canevas principal : le mixeur les montre.
        let mut shown: Vec<String> = slots
            .iter()
            .filter(|((v, _), _)| v.is_empty())
            .flat_map(|(_, s)| s.a.iter().chain(s.next.iter().filter_map(|n| n.b.as_ref())).cloned())
            .collect();
        shown.sort();
        shown.dedup();
        if let Some(v) = self.video.as_mut() {
            v.set_keyers(slots, stingers);
        }
        if shown != self.dsk_strips {
            self.dsk_strips = shown;
            self.rebuild_strips();
        }
    }

    /// Noms des scènes que les keyers du canevas principal montrent.
    pub(crate) fn keyer_scene_names(&self) -> Vec<String> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        self.dsk_strips
            .iter()
            .filter_map(|u| l.scenes.iter().find(|(s, _)| s.uuid == *u))
            .map(|(s, _)| s.name.clone())
            .collect()
    }

    /// Raccourci d'un keyer.
    pub(crate) fn dsk_hotkey(&mut self, keyer: u64, op: Op) {
        self.with_dsk(|d, env| d.hotkey(keyer, op, env));
    }

    /// Requête du vendeur « downstream-keyer ».
    pub(crate) fn dsk_vendor(&mut self, kind: &str, data: &Data) -> Option<Data> {
        self.with_dsk(|d, env| d.vendor(kind, data, env)).flatten()
    }

    /// `output_source_properties` avec ce que montre chaque canal.
    pub(crate) fn output_source_properties(&self) -> obs_properties::Properties {
        let Ok(l) = &self.loaded else { return output_properties(&[]) };
        let name_of = |u: &str| l.scenes.iter().find(|(s, _)| s.uuid == u).map(|(s, _)| s.name.clone());
        let program = self
            .video
            .as_ref()
            .and_then(|v| v.program_target().map(|p| p.map(str::to_owned)))
            .map_or_else(|| l.scene(&self.program).map(|(s, _)| s.name.clone()), |p| p.and_then(|u| name_of(&u)));
        let views: Vec<(String, Vec<String>)> = self
            .dsk
            .view_names()
            .into_iter()
            .map(|v| {
                let labels = channel_labels(&v, |i| {
                    if i == 0 {
                        return if v.is_empty() { program.clone() } else { canvas_scene(l, &v) };
                    }
                    if v.is_empty() && i <= 6 {
                        let key = crate::model::GLOBAL_AUDIO[i as usize - 1];
                        return l.globals.iter().find(|(k, _)| k == key).map(|(_, s)| s.name.clone());
                    }
                    self.dsk.channels.get(&(v.clone(), i)).and_then(Slot::active).and_then(name_of)
                });
                (v, labels)
            })
            .collect();
        output_properties(&views)
    }

    /// Le dock « Downstream Keyer » : la vue (canevas), les onglets des
    /// keyers et leur roue, la liste des scènes et sa barre.
    pub(crate) fn keyer_dock(&mut self, ui: &mut egui::Ui) {
        if self.dsk.views.is_empty() {
            ui.label(RichText::new("Aucune collection ouverte").color(ICON()));
            return;
        }
        let vi = self.dsk_view.min(self.dsk.views.len() - 1);
        let names: Vec<String> = match &self.loaded {
            Ok(l) => crate::scene_transition::names(l),
            Err(_) => Vec::new(),
        };
        let all_scenes: Vec<String> = match &self.loaded {
            Ok(l) => l.order.clone(),
            Err(_) => Vec::new(),
        };
        let editable = self.can_edit();
        let mut act: Option<UiAct> = None;
        let view = &self.dsk.views[vi];
        if self.dsk.views.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for (i, v) in self.dsk.views.iter().enumerate() {
                    let label = if v.name.is_empty() { "Principal" } else { v.name.as_str() };
                    if ui.selectable_label(i == vi, label).clicked() {
                        act = Some(UiAct::View(i));
                    }
                }
            });
            ui.separator();
        }
        let tab = view.tab.min(view.keyers.len().saturating_sub(1));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, k) in view.keyers.iter().enumerate() {
                let r = ui.add(egui::Button::selectable(i == tab, k.tab.as_str()).sense(egui::Sense::click_and_drag()));
                if r.clicked() {
                    act = Some(UiAct::Tab(i));
                }
                if editable {
                    r.dnd_set_drag_payload(TabDrag(i));
                }
                if let Some(p) = r.dnd_release_payload::<TabDrag>() {
                    act = Some(UiAct::MoveTab(p.0, i));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let gear = crate::widgets::icon_button(ui, icon::GEAR, ICON(), "Réglages du keyer");
                let k = &view.keyers[tab];
                egui::Popup::menu(&gear).show(|ui| {
                    ui.set_min_width(220.0);
                    ui.add_enabled_ui(editable, |ui| {
                        if ui.button("Ajouter").clicked() {
                            act = Some(UiAct::Ask(false));
                        }
                        if ui.button("Renommer").clicked() {
                            act = Some(UiAct::Ask(true));
                        }
                        if ui.button("Supprimer").clicked() {
                            act = Some(UiAct::Remove);
                        }
                        ui.separator();
                        for (kind, label) in [
                            (Kind::Match, "Transition"),
                            (Kind::Show, "Transition d'affichage"),
                            (Kind::Hide, "Transition de masquage"),
                        ] {
                            let tr = &k.tr[kind as usize];
                            ui.menu_button(label, |ui| {
                                if ui.radio(tr.name.is_empty(), "Aucune").clicked() {
                                    act = Some(UiAct::Transition(kind, String::new()));
                                }
                                ui.separator();
                                for n in &names {
                                    if ui.radio(tr.name == *n, n).clicked() {
                                        act = Some(UiAct::Transition(kind, n.clone()));
                                    }
                                }
                                ui.separator();
                                let mut ms = tr.ms;
                                let r = ui.add(egui::DragValue::new(&mut ms).range(50..=20000).speed(50).suffix(" ms"));
                                if r.changed() {
                                    act = Some(UiAct::Duration(kind, ms));
                                }
                            });
                        }
                        ui.menu_button("Exclure des scènes", |ui| {
                            for n in &all_scenes {
                                let mut on = k.exclude.contains(n);
                                if ui.checkbox(&mut on, n).changed() {
                                    act = Some(UiAct::Exclude(n.clone(), on));
                                }
                            }
                        });
                        ui.menu_button("Masquer après", |ui| {
                            let mut ms = k.hide_after;
                            let r =
                                ui.add(egui::DragValue::new(&mut ms).range(0..=1_000_000).speed(1000).suffix(" ms"));
                            if r.changed() {
                                act = Some(UiAct::HideAfter(ms));
                            }
                        });
                    });
                });
            });
        });
        let k = &view.keyers[tab];
        let list_h = (ui.available_height() - 36.0).max(60.0);
        egui::ScrollArea::vertical().id_salt(("dsk-scenes", vi, tab)).max_height(list_h).auto_shrink(false).show(
            ui,
            |ui| {
                for (i, e) in k.scenes.iter().enumerate() {
                    let r = crate::widgets::row(ui, k.selected == Some(i), 0.0, icon::FILM_SLATE, &e.name, &[], false);
                    if r.clicked() && editable {
                        act = Some(UiAct::Click(i));
                    }
                    if editable {
                        r.dnd_set_drag_payload(RowDrag(i));
                    }
                    if let Some(p) = r.dnd_release_payload::<RowDrag>() {
                        act = Some(UiAct::DragRow(p.0, i));
                    }
                }
            },
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_enabled_ui(editable, |ui| {
                if crate::widgets::icon_button(ui, icon::PLUS, ICON(), "Ajouter").clicked() {
                    act = Some(UiAct::AddScene);
                }
                if crate::widgets::icon_button(ui, icon::MINUS, ICON(), "Supprimer").clicked() {
                    act = Some(UiAct::RemoveScene);
                }
                ui.separator();
                if crate::widgets::icon_button(ui, icon::ARROW_UP, ICON(), "Monter").clicked() {
                    act = Some(UiAct::Up);
                }
                if crate::widgets::icon_button(ui, icon::ARROW_DOWN, ICON(), "Descendre").clicked() {
                    act = Some(UiAct::Down);
                }
                ui.separator();
                if crate::widgets::icon_button(ui, icon::PAUSE, ICON(), "Aucune").clicked() {
                    act = Some(UiAct::Null);
                }
                ui.separator();
                let (glyph, color) = if k.tie { (icon::LOCK, PRIMARY()) } else { (icon::LOCK_OPEN, ICON()) };
                if crate::widgets::icon_button(ui, glyph, color, "Lier").clicked() {
                    act = Some(UiAct::Tie(!k.tie));
                }
            });
        });
        let ask_tab = k.tab.clone();
        if let Some(a) = act {
            self.dsk_ui_act(vi, tab, a, ask_tab);
        }
        self.dsk_ask_window(ui.ctx(), vi, tab);
    }

    fn dsk_ui_act(&mut self, vi: usize, ki: usize, a: UiAct, tab_name: String) {
        match a {
            UiAct::View(i) => self.dsk_view = i,
            UiAct::Tab(i) => self.dsk.views[vi].tab = i,
            UiAct::MoveTab(from, to) => self.dsk.move_keyer(vi, from, to),
            UiAct::Ask(rename) => {
                self.dsk.ask = Some((rename, if rename { tab_name } else { DEFAULT_NAME.to_owned() }));
            }
            UiAct::Up => self.dsk.move_scene(vi, ki, -1),
            UiAct::Down => self.dsk.move_scene(vi, ki, 1),
            UiAct::DragRow(from, to) => self.dsk.drag_scene(vi, ki, from, to),
            UiAct::Tie(on) => self.dsk.set_tie(vi, ki, on),
            UiAct::HideAfter(ms) => self.dsk.set_hide_after(vi, ki, ms),
            UiAct::Duration(kind, ms) => self.dsk.set_duration(vi, ki, kind, ms),
            a => {
                self.with_dsk(|d, env| match a {
                    UiAct::Click(i) => d.click(vi, ki, i, env),
                    UiAct::AddScene => d.add_current(vi, ki, env),
                    UiAct::RemoveScene => d.remove_current(vi, ki, env),
                    UiAct::Null => d.null(vi, ki, env),
                    UiAct::Remove => d.remove_keyer(vi, ki, env),
                    UiAct::Transition(kind, n) => d.set_transition(vi, ki, kind, &n, env),
                    UiAct::Exclude(n, on) => d.set_excluded(vi, ki, &n, on, env),
                    _ => {}
                });
            }
        }
    }

    /// `NameDialog::AskForName` : « Nom du Downstream Keyer ? ».
    fn dsk_ask_window(&mut self, ctx: &egui::Context, vi: usize, ki: usize) {
        let Some((rename, mut name)) = self.dsk.ask.take() else { return };
        let mut done: Option<bool> = None;
        crate::fenetre::Window::new("Nom du Downstream Keyer ?")
            .id(egui::Id::unique("dsk-nom"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let r = ui.text_edit_singleline(&mut name);
                r.request_focus();
                ui.horizontal(|ui| {
                    if ui.add_enabled(!name.is_empty(), egui::Button::new("OK")).clicked()
                        || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !name.is_empty())
                    {
                        done = Some(true);
                    }
                    if ui.button("Annuler").clicked() {
                        done = Some(false);
                    }
                });
            });
        match done {
            Some(true) if rename => self.dsk.views[vi].keyers[ki].tab = name,
            Some(true) => self.dsk.add_keyer(vi, &name),
            Some(false) => {}
            None => self.dsk.ask = Some((rename, name)),
        }
    }
}

/// Sans collection : rien à lire.
struct NoEnv;

impl Env for NoEnv {
    fn scene_uuid(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn source_name(&self, _: &str) -> Option<String> {
        None
    }
    fn transition(&self, _: &str) -> Option<(String, Data)> {
        None
    }
    fn table(&self, _: &str, _: &str) -> (String, i32) {
        (String::new(), 0)
    }
    fn stinger_start(&mut self, _: &str, _: &str, _: &Data) -> u32 {
        0
    }
    fn stinger_stop(&mut self, _: &str) {}
    fn current_scene(&self, _: &str) -> Option<String> {
        None
    }
    fn add_scene(&self, _: &str) -> Option<String> {
        None
    }
    fn scene_ctx(&self, _: &str) -> Option<ContextId> {
        None
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
}

#[cfg(test)]
mod tests;
