//! Les filtres de Move dans l'application : la collection vue par
//! [`World`], les événements de chaque image (activation et affichage des
//! sources, médias, transitions Move), les raccourcis et les boutons des
//! propriétés.

use crate::App;
use crate::doc::Doc;
use crate::model::Loaded;
use crate::move_filter::{self as mf, Event, MediaCmd, MediaState, Order, ValueTarget, World};
use crate::video::Video;
use obs_data::Data;
use obs_scene::{Canvas, Scene, SceneItem, Source};
use std::collections::HashSet;

#[cfg(test)]
thread_local! {
    /// Caméra rendue aux filtres « Move Video Capture Device » pendant un
    /// essai, à la place du vrai périphérique.
    pub(crate) static TEST_CAMERA: std::cell::RefCell<Option<std::sync::Arc<dyn mf::Camera>>> =
        const { std::cell::RefCell::new(None) };
}

/// La collection et le moteur vidéo vus des filtres. Les lectures passent
/// par la vue chargée tant que rien n'a été écrit, puis par la collection.
pub(crate) struct AppWorld<'a> {
    pub doc: &'a mut Doc,
    pub l: &'a Loaded,
    pub video: Option<&'a mut Video>,
    pub changed: bool,
}

/// Source `src` (`filter` : `None`) ou l'un de ses filtres, vue par « Move
/// Value » : réglages avec leurs valeurs par défaut, propriétés si
/// `props`.
pub(crate) fn value_target(src: &Source, filter: Option<&Source>, base: (u32, u32), props: bool) -> ValueTarget {
    const AUDIO: u32 = 1 << 1;
    match filter {
        None => {
            let built = props.then(|| crate::props::build(&src.versioned_id, &src.settings, base)).flatten();
            let (props, settings) = match built {
                Some((p, eff)) => (Some(p), eff),
                None => (None, crate::props::effective(&src.versioned_id, &src.settings, base)),
            };
            let input = !matches!(src.id.as_str(), "scene" | "group");
            let flags = crate::ws_requests::output_flags(&src.versioned_id);
            ValueTarget {
                id: src.id.clone(),
                settings,
                props,
                audio_input: input && flags & AUDIO != 0,
                volume: src.volume,
                balance: src.balance,
            }
        }
        Some(f) => {
            let ty = crate::doc::filter_type(f);
            let ctx = crate::props_filters::Ctx { base, ..Default::default() };
            let built = props.then(|| crate::props_filters::build(ty, &f.settings, &ctx)).flatten();
            let (props, settings) = match built {
                Some((p, eff)) => (Some(p), eff),
                None => {
                    let mut s = f.settings.clone();
                    crate::props_filters::defaults(ty, &mut s);
                    (None, s)
                }
            };
            ValueTarget { id: f.id.clone(), settings, props, audio_input: false, volume: f.volume, balance: f.balance }
        }
    }
}

/// Ce que montrent les propriétés du filtre « Move Value » `f` posé sur
/// `src` : ses filtres, et la cible d'après le nom choisi (le filtre de ce
/// nom, sinon la source).
pub(crate) fn value_ctx(src: &Source, f: &Source, base: (u32, u32)) -> mf::ValueCtx {
    let name = f.settings.get_string("filter");
    let target = match src.filters.iter().find(|x| x.name == name) {
        Some(x) if x.uuid == f.uuid => None,
        found => Some(value_target(src, found, base, true)),
    };
    mf::ValueCtx { filters: src.filters.iter().map(|x| x.name.clone()).collect(), target }
}

impl AppWorld<'_> {
    fn base_size(&self) -> (u32, u32) {
        let c = if self.changed { self.doc.base() } else { self.l.base };
        (c.width, c.height)
    }

    fn sources(&self) -> Vec<Source> {
        let mut v = self.doc.coll.sources();
        v.extend(self.doc.coll.groups());
        v
    }

    /// Source, scène, groupe ou périphérique audio global.
    fn src(&self, uuid: &str) -> Option<Source> {
        if self.changed {
            self.doc.source_by_uuid(uuid)
        } else {
            self.l.source(uuid).or_else(|| self.l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == uuid)).cloned()
        }
    }

    fn scene_name(&self, uuid: &str) -> Option<String> {
        self.src(uuid).map(|s| s.name)
    }

    fn scene_of(&self, uuid: &str) -> Option<(Canvas, Scene, Vec<Source>)> {
        if self.changed {
            let base = self.doc.base();
            let (_, sc) = self.doc.coll.scenes_at(base).into_iter().find(|(s, _)| s.uuid == uuid)?;
            Some((sc.canvas(base), sc, self.sources()))
        } else {
            let (_, sc) = self.l.scenes.iter().find(|(s, _)| s.uuid == uuid)?;
            Some((sc.canvas(self.l.base), sc.clone(), Vec::new()))
        }
    }
}

impl World for AppWorld<'_> {
    fn transition_duration(&self) -> u64 {
        self.doc.coll.transition_duration().max(0) as u64
    }

    fn filter_enabled(&self, parent: &str, filter: &str) -> bool {
        let find = |s: &Source| s.filters.iter().find(|f| f.uuid == filter).map(|f| f.enabled);
        let on = if self.changed {
            self.doc.source_by_uuid(parent).and_then(|s| find(&s))
        } else {
            self.l.source(parent).and_then(find)
        };
        on.unwrap_or(false)
    }

    /// `obs_source_set_enabled` d'un filtre : sans étape d'annulation.
    fn set_filter_enabled(&mut self, parent: &str, filter: &str, on: bool) {
        self.changed |= self.doc.edit_source_quiet(parent, |s| {
            if let Some(f) = s.filters.iter_mut().find(|f| f.uuid == filter) {
                f.enabled = on;
            }
        });
    }

    fn set_filter_settings(&mut self, parent: &str, filter: &str, settings: &Data) {
        self.changed |= self.doc.edit_filter_quiet(parent, filter, |d| *d = settings.clone());
    }

    fn filters(&self, source: &str) -> Vec<(String, String, String)> {
        let list = |s: &Source| s.filters.iter().map(|f| (f.uuid.clone(), f.name.clone(), f.id.clone())).collect();
        if self.changed { self.doc.source_by_uuid(source).map(|s| list(&s)) } else { self.l.source(source).map(list) }
            .unwrap_or_default()
    }

    fn scene(&self, scene: &str) -> Option<(Canvas, Vec<(SceneItem, Source)>)> {
        let (canvas, sc, all) = self.scene_of(scene)?;
        let find = |u: &str| -> Option<Source> {
            if self.changed { all.iter().find(|s| s.uuid == u).cloned() } else { self.l.source(u).cloned() }
        };
        let items = sc.items.iter().filter_map(|it| Some((it.clone(), find(&it.source_uuid)?))).collect();
        Some((canvas, items))
    }

    fn edit_item(&mut self, scene: &str, id: i64, f: &mut dyn FnMut(&mut SceneItem)) {
        let Some(name) = self.scene_name(scene) else { return };
        self.changed |= self.doc.edit_item_quiet(&name, id, |it| f(it));
    }

    fn set_visible(&mut self, scene: &str, id: i64, visible: bool) {
        let Some(name) = self.scene_name(scene) else { return };
        self.changed |= self.doc.set_visible_quiet(&name, id, visible);
    }

    /// `obs_sceneitem_set_order` (`OBS_ORDER_MOVE_UP` / `_DOWN`) et
    /// `obs_sceneitem_set_order_position`.
    fn set_order(&mut self, scene: &str, id: i64, order: Order) {
        let Some(name) = self.scene_name(scene) else { return };
        self.changed |= self.doc.edit_scene_quiet(&name, |s| {
            let Some(i) = s.items.iter().position(|x| x.id == id) else { return };
            let it = s.items.remove(i);
            let n = s.items.len();
            let j = match order {
                Order::Up => (i + 1).min(n),
                Order::Down => i.saturating_sub(1),
                // Rang 0 : tout en bas ; sinon après le `pos`-ième élément
                // restant, au moins le premier (la boucle de libobs).
                Order::Position(0) => 0,
                Order::Position(p) => (p.max(1) as usize).min(n),
            };
            s.items.insert(j, it);
        });
    }

    fn source(&self, uuid: &str) -> Option<Source> {
        self.src(uuid)
    }

    /// Sources, scènes, groupes et périphériques audio globaux.
    fn source_named(&self, name: &str) -> Option<Source> {
        if name.is_empty() {
            return None;
        }
        let found = if self.changed {
            self.sources().into_iter().find(|s| s.name == name)
        } else {
            self.l.sources.iter().find(|s| s.name == name).cloned()
        };
        found.or_else(|| {
            let global = self.l.globals.iter().map(|(_, g)| g).find(|g| g.name == name)?;
            if self.changed { self.doc.source_by_uuid(&global.uuid) } else { Some(global.clone()) }
        })
    }

    fn set_muted(&mut self, uuid: &str, muted: bool) {
        self.changed |= self.doc.edit_source_quiet(uuid, |s| s.muted = muted);
    }

    fn set_volume(&mut self, uuid: &str, volume: f32) {
        self.changed |= self.doc.edit_source_quiet(uuid, |s| s.volume = volume);
    }

    fn media_state(&self, uuid: &str) -> MediaState {
        self.video.as_ref().and_then(|v| v.media_state(uuid)).unwrap_or_default()
    }

    fn media_duration(&self, uuid: &str) -> i64 {
        self.video.as_ref().map_or(0, |v| v.media_times(uuid).1)
    }

    fn media(&mut self, uuid: &str, cmd: MediaCmd) {
        use crate::media::MediaAction as A;
        let Some(v) = self.video.as_mut() else { return };
        match cmd {
            MediaCmd::PlayPause(p) => v.media_action(uuid, A::PlayPause(p)),
            MediaCmd::Restart => v.media_action(uuid, A::Restart),
            MediaCmd::Stop => v.media_action(uuid, A::Stop),
            MediaCmd::Next => v.media_action(uuid, A::Next),
            MediaCmd::Previous => v.media_action(uuid, A::Previous),
            MediaCmd::SetTime(ms) => v.media_set_time(uuid, ms),
        }
    }

    fn value_target(&self, parent: &str, filter: Option<&str>, props: bool) -> Option<ValueTarget> {
        let src = self.src(parent)?;
        let f = match filter {
            Some(u) => Some(src.filters.iter().find(|x| x.uuid == u)?),
            None => None,
        };
        Some(value_target(&src, f, self.base_size(), props))
    }

    fn edit_value_target(&mut self, parent: &str, filter: Option<&str>, f: &mut dyn FnMut(&mut Data)) {
        self.changed |= match filter {
            Some(u) => self.doc.edit_filter_quiet(parent, u, |d| f(d)),
            None => self.doc.edit_source_quiet(parent, |s| f(&mut s.settings)),
        };
    }

    fn set_balance(&mut self, uuid: &str, balance: f32) {
        self.changed |= self.doc.edit_source_quiet(uuid, |s| s.balance = balance);
    }

    fn mixers(&self, uuid: &str) -> u32 {
        self.src(uuid).filter(has_audio).map_or(0, |s| s.mixers)
    }

    fn open_camera(&mut self, device: &str) -> Option<std::sync::Arc<dyn mf::Camera>> {
        if device.is_empty() {
            return None;
        }
        #[cfg(test)]
        if let Some(c) = TEST_CAMERA.with(|c| c.borrow().clone()) {
            return Some(c);
        }
        Some(std::sync::Arc::new(obs_platform::dshow_control::DeviceControl::open(device)))
    }

    fn source_size(&self, uuid: &str) -> (u32, u32) {
        if self.src(uuid).is_some_and(|s| matches!(s.id.as_str(), "scene" | "group")) {
            return self.base_size();
        }
        self.video.as_ref().and_then(|v| v.sizes().get(uuid).copied()).unwrap_or((0, 0))
    }

    fn set_mixers(&mut self, uuid: &str, mixers: u32) {
        if self.src(uuid).is_some_and(|s| has_audio(&s)) {
            self.changed |= self.doc.edit_source_quiet(uuid, |s| s.mixers = mixers);
        }
    }
}

/// `OBS_SOURCE_AUDIO` du type de la source.
fn has_audio(s: &Source) -> bool {
    const AUDIO: u32 = 1 << 1;
    crate::ws_requests::output_flags(&s.versioned_id) & AUDIO != 0
}

/// Ce qui attend le prochain passage des filtres.
#[derive(Default)]
pub(crate) struct Pending {
    pub events: Vec<Event>,
    /// Boutons des propriétés : filtre, bouton.
    pub clicks: Vec<(String, String)>,
    /// Raccourcis : filtre, « Maintenir », appuyé.
    pub keys: Vec<(String, bool, bool)>,
    /// Sources actives et montrées à l'image précédente.
    seen: Option<(HashSet<String>, HashSet<String>)>,
}

impl App {
    /// Les filtres agissent sur la collection ; elle est relue s'ils l'ont
    /// changée.
    fn with_moves(&mut self, f: impl FnOnce(&mut mf::MoveFilters, &mut dyn World)) {
        let changed = {
            let (Ok(l), Some(doc)) = (&self.loaded, self.doc.as_mut()) else { return };
            let mut w = AppWorld { doc, l, video: self.video.as_mut(), changed: false };
            f(&mut self.move_filters, &mut w);
            w.changed
        };
        if changed {
            self.refresh();
        }
    }

    /// Filtres de Move de la collection (après chaque relecture).
    pub(crate) fn move_filters_sync(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let list: Vec<(String, Source)> = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .flat_map(|s| {
                s.filters
                    .iter()
                    .filter(|f| mf::is_ported(&f.id) || f.id == mf::AUDIO_MOVE_ID)
                    .map(|f| (s.uuid.clone(), f.clone()))
            })
            .collect();
        if list.is_empty() && self.move_filters.list.is_empty() && self.move_filters.audio.is_empty() {
            return;
        }
        self.with_moves(|m, w| m.sync(w, &list));
    }

    /// Raccourcis des filtres de Move de chaque scène, groupe et source.
    pub(crate) fn move_filters_hotkeys(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let list = |uuid: &str| -> Vec<(String, String)> {
            l.source(uuid)
                .or_else(|| l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == uuid))
                .map(|s| {
                    s.filters
                        .iter()
                        .filter(|f| mf::is_ported(&f.id))
                        .map(|f| (f.uuid.clone(), f.name.clone()))
                        .collect()
                })
                .unwrap_or_default()
        };
        for h in &mut self.scene_hk {
            h.sync_moves(&list(&h.uuid));
        }
        for h in &mut self.source_hk {
            h.sync_moves(&list(&h.uuid));
        }
    }

    /// Chaque image : sources activées ou montrées, médias, transitions
    /// Move, raccourcis et boutons, puis chaque filtre avance.
    pub(crate) fn move_filters_tick(&mut self, dt: f32) {
        let (active, showing) = self.active_sets();
        let (active, showing): (HashSet<String>, HashSet<String>) =
            (active.into_iter().collect(), showing.into_iter().collect());
        let mut events = std::mem::take(&mut self.move_pending.events);
        if let Some(v) = self.video.as_mut() {
            events.extend(v.take_move_events());
        }
        let (pa, ps) = self.move_pending.seen.take().unwrap_or_default();
        for u in active.difference(&pa) {
            events.extend([Event::Activate(u.clone()), Event::SourceActivate(u.clone())]);
        }
        for u in pa.difference(&active) {
            events.extend([Event::Deactivate(u.clone()), Event::SourceDeactivate(u.clone())]);
        }
        for u in showing.difference(&ps) {
            events.extend([Event::Show(u.clone()), Event::SourceShow(u.clone())]);
        }
        for u in ps.difference(&showing) {
            events.extend([Event::Hide(u.clone()), Event::SourceHide(u.clone())]);
        }
        self.move_pending.seen = Some((active, showing));
        let clicks = std::mem::take(&mut self.move_pending.clicks);
        let keys = std::mem::take(&mut self.move_pending.keys);
        if self.move_filters.list.is_empty() && self.move_filters.audio.is_empty() {
            return;
        }
        self.with_moves(|m, w| {
            for e in &events {
                m.event(w, e);
            }
            for (f, k) in &clicks {
                m.click(w, f, k);
            }
            for (f, hold, pressed) in &keys {
                if *hold {
                    m.hold_hotkey(w, f, *pressed);
                } else if *pressed {
                    m.start_hotkey(w, f);
                }
            }
            m.tick(w, dt);
        });
        self.run_move_actions();
    }
}

// ------------------------------------------------------- Move Action

impl App {
    /// Raccourcis enregistrés par chaque scène, groupe et source : uuid,
    /// identifiants.
    fn hotkey_owners(&self) -> Vec<(String, Vec<obs_hotkey::HotkeyId>)> {
        let mut v: Vec<(String, Vec<obs_hotkey::HotkeyId>)> =
            self.scene_hk.iter().map(|h| (h.uuid.clone(), h.ids())).collect();
        v.extend(self.audio_ctl.iter().filter_map(|c| Some((c.uuid.clone(), c.hotkeys.as_ref()?.ids.clone()))));
        v.extend(self.source_hk.iter().map(|h| (h.uuid.clone(), h.ids.clone())));
        v
    }

    /// Source, scène, groupe ou périphérique global de ce nom.
    fn named_source(&self, name: &str) -> Option<Source> {
        let l = self.loaded.as_ref().ok()?;
        if name.is_empty() {
            return None;
        }
        l.sources.iter().chain(l.globals.iter().map(|(_, g)| g)).find(|s| s.name == name).cloned()
    }

    /// `move_action_load_hotkey` : le premier raccourci de ce nom, dans
    /// l'ordre d'enregistrement, enregistré par la source `source` (ou par
    /// l'interface).
    fn move_hotkey(&self, source: Option<&str>, name: &str) -> Option<obs_hotkey::HotkeyId> {
        use obs_hotkey::RegistererType as R;
        let owners = self.hotkey_owners();
        let want = source.map(|n| self.named_source(n).map(|s| s.uuid));
        self.hotkeys.hotkeys().into_iter().find_map(|info| {
            if info.name != name {
                return None;
            }
            match (&want, info.registerer_type) {
                (None, R::Frontend) => Some(info.id),
                (Some(Some(uuid)), R::Source) => {
                    owners.iter().any(|(u, ids)| u == uuid && ids.contains(&info.id)).then_some(info.id)
                }
                _ => None,
            }
        })
    }

    /// `obs_property_button_clicked` d'un bouton de la source ou de l'un
    /// de ses filtres.
    fn move_button(&mut self, source: &str, filter: Option<&str>, name: &str) {
        let target = filter.unwrap_or(source).to_owned();
        let Some(doc) = self.doc.as_ref() else { return };
        let id = match filter {
            Some(f) => {
                doc.source_by_uuid(source).and_then(|s| s.filters.into_iter().find(|x| x.uuid == f)).map(|f| f.id)
            }
            None => doc.source_by_uuid(source).map(|s| s.id),
        };
        let Some(id) = id else { return };
        if mf::is_ported(&id) {
            self.move_pending.clicks.push((target, name.to_owned()));
        } else if id == crate::vst_filter::ID {
            if let Some(err) = crate::vst_filter::click(&target, name) {
                self.notify(err);
            }
        } else if self.script_source_props(&target).is_some() {
            self.script_source_edited(&target, &[(name.to_owned(), true)]);
        } else if filter.is_none()
            && let Some((k, e)) = self.property_button(source, name)
            && let Some(doc) = self.doc.as_mut()
            && doc.edit_source_quiet(source, |s| crate::props::apply(&mut s.settings, &k, e))
        {
            self.refresh();
        }
    }

    /// `obs_frontend_*` (`move_action_execute`, `MOVE_ACTION_FRONTEND`).
    fn move_frontend(&mut self, n: i64) {
        match n {
            1 => self.start_streaming(),
            2 => {
                if self.streaming_active() {
                    self.stop_streaming(false);
                }
            }
            3 => self.start_recording(),
            4 => self.stop_recording(),
            5 => self.set_record_paused(true),
            6 => self.set_record_paused(false),
            7 => self.start_vcam(),
            8 => {
                if self.vcam_active() {
                    self.stop_vcam();
                }
            }
            9 => self.start_replay(),
            10 => self.stop_replay(),
            11 => {
                if self.replay_active() {
                    self.save_replay();
                }
            }
            12 | 13 => {
                let on = n == 12;
                if on != self.studio {
                    self.set_studio(on);
                }
            }
            14 => self.screenshot(),
            _ => {}
        }
    }

    fn move_external(&mut self, e: mf::External) {
        use crate::ws_server::{Request, Session, exec, sub};
        let json = |d: Option<Data>| -> serde_json::Value {
            d.and_then(|d| serde_json::from_str(&d.to_json()).ok()).unwrap_or(serde_json::Value::Null)
        };
        match e {
            mf::External::Frontend(n) => self.move_frontend(n),
            mf::External::Hotkey { source, name, pressed } => {
                if let Some(id) = self.move_hotkey(source.as_deref(), &name) {
                    self.hotkeys.trigger_routed_callback(id, pressed);
                }
            }
            mf::External::Button { source, filter, name } => self.move_button(&source, filter.as_deref(), &name),
            // `obs_websocket_call_request` : la requête passe par le
            // gestionnaire d'obs-websocket, sans session.
            mf::External::Request { name, data } => {
                let req = Request::new(&name, json(data), exec::NONE);
                let _ = self.ws_handle(&req, &Session::local());
            }
            // `obs_websocket_vendor_emit_event` : « VendorEvent » du
            // vendeur « move », sans nom d'événement rien n'est envoyé.
            mf::External::Event { name, data } => {
                if name.is_empty() {
                    return;
                }
                let data = serde_json::json!({"vendorName": "move", "eventType": name, "eventData": json(data)});
                if let Some(s) = &self.ws {
                    s.broadcast(sub::VENDORS, "VendorEvent", Some(data));
                }
            }
        }
    }

    /// Actions de « Move Action » posées pendant le passage des filtres,
    /// jouées dans l'ordre (`obs_queue_task(OBS_TASK_UI, …)`).
    pub(crate) fn run_move_actions(&mut self) {
        for q in self.move_filters.take_actions() {
            let (filter, action, end) = match q {
                mf::Queued::Execute { filter, action } => (filter, action, false),
                mf::Queued::HotkeyEnd { filter, action } => (filter, action, true),
            };
            // `*move_action->reverse` : lu au moment de l'action.
            let reverse = self.move_filters.reverse_of(&filter);
            let ext = if end {
                mf::hotkey_end(&action, reverse)
            } else {
                let mut out = None;
                self.with_moves(|_, w| out = mf::execute_action(w, &action, reverse));
                out
            };
            if let Some(e) = ext {
                self.move_external(e);
            }
        }
    }

    /// Ce que montrent les propriétés du filtre « Move Action » `f` : listes
    /// de la collection et, pour chaque action, ce que ses réglages
    /// désignent.
    /// Ce que montrent les listes d'un filtre « Audio Move » : celles de
    /// « Move Action », puis le canevas, la scène, la source et le filtre
    /// choisis.
    pub(crate) fn audio_move_ctx(&self, f: &Source) -> mf::AudioMoveCtx {
        let a = self.action_ctx(f);
        let Ok(l) = &self.loaded else { return mf::AudioMoveCtx::default() };
        let s = &f.settings;
        let elsewhere = |n: &str| l.canvases.iter().any(|(_, names)| names.iter().any(|x| x == n));
        let canvas = s.get_string("canvas");
        // Canevas vide : le principal (`obs_get_main_canvas`).
        let canvas_scenes = if canvas.is_empty() || canvas == "Main" {
            Some(
                l.scenes
                    .iter()
                    .filter(|(x, _)| x.is_scene() && !elsewhere(&x.name))
                    .map(|(x, _)| x.name.clone())
                    .collect(),
            )
        } else {
            l.canvases.iter().find(|(c, _)| c.name == canvas).map(|(_, n)| n.clone())
        };
        let items = l
            .scenes
            .iter()
            .find(|(x, _)| x.name == s.get_string("scene"))
            .map(|(_, sc)| sc.items.iter().filter_map(|it| l.source(&it.source_uuid).map(|x| x.name.clone())).collect())
            .unwrap_or_default();
        let src = self.named_source(s.get_string("source"));
        let filters = src
            .as_ref()
            .map(|x| x.filters.iter().filter(|f| f.id != mf::AUDIO_MOVE_ID).map(|f| f.name.clone()).collect())
            .unwrap_or_default();
        let base = (l.base.width, l.base.height);
        let filter = s.get_string("filter");
        let props = src.as_ref().and_then(|x| {
            if filter.is_empty() {
                value_target(x, None, base, true).props
            } else {
                let named = x.filters.iter().find(|f| f.name == filter)?;
                value_target(x, Some(named), base, true).props
            }
        });
        mf::AudioMoveCtx {
            canvases: a.canvases,
            scenes: a.scenes,
            sources: a.sources,
            canvas_scenes,
            items,
            filters,
            props,
        }
    }

    /// Ce que montrent les propriétés d'un filtre « Move Video Capture
    /// Device » posé sur `parent` : les périphériques, les mouvements de la
    /// source, l'état retenu par le filtre.
    pub(crate) fn directshow_ctx(&self, parent: &str, f: &Source) -> mf::DirectshowCtx {
        let moves = match &self.loaded {
            Ok(l) => mf::props_lists(l, parent, "").0,
            Err(_) => Vec::new(),
        };
        let (device, camera) = self.move_filters.directshow_camera(&f.uuid).unwrap_or_default();
        let open: mf::OpenCamera = std::sync::Arc::new(|device: &str| {
            #[cfg(test)]
            if let Some(c) = TEST_CAMERA.with(|c| c.borrow().clone()) {
                return Some(c);
            }
            Some(std::sync::Arc::new(obs_platform::dshow_control::DeviceControl::open(device))
                as std::sync::Arc<dyn mf::Camera>)
        });
        mf::DirectshowCtx {
            devices: obs_platform::dshow_control::video_devices(),
            moves,
            state: std::sync::Arc::new(std::sync::Mutex::new(mf::DsState {
                device,
                move_value_type: f.settings.get_int("move_value_type"),
                camera,
            })),
            open,
        }
    }

    pub(crate) fn action_ctx(&self, f: &Source) -> mf::ActionCtx {
        use crate::move_filter::{ACTION_FRONTEND_HOTKEY, ACTION_SETTING, ACTION_SOURCE_HOTKEY};
        let Ok(l) = &self.loaded else { return mf::ActionCtx::default() };
        let base = (l.base.width, l.base.height);
        let elsewhere = |n: &str| l.canvases.iter().any(|(_, names)| names.iter().any(|x| x == n));
        // `obs_enum_scenes` : les scènes du canevas principal.
        let main: Vec<String> =
            l.scenes.iter().filter(|(s, _)| s.is_scene() && !elsewhere(&s.name)).map(|(s, _)| s.name.clone()).collect();
        let groups = l.sources.iter().filter(|s| s.id == "group").map(|s| s.name.clone());
        let mut scenes: Vec<String> = main.iter().cloned().chain(groups).collect();
        scenes.sort();
        // `obs_enum_sources` (entrées, groupes, périphériques globaux) puis
        // `obs_enum_scenes`, rangés par nom.
        let mut sources: Vec<String> = l
            .sources
            .iter()
            .filter(|s| !s.is_scene())
            .chain(l.globals.iter().map(|(_, g)| g))
            .map(|s| s.name.clone())
            .chain(main.iter().cloned())
            .collect();
        sources.sort();
        let mut canvases = vec!["Main".to_owned()];
        canvases.extend(l.canvases.iter().filter(|(c, _)| !c.private).map(|(c, _)| c.name.clone()));
        let owners = self.hotkey_owners();
        let infos = self.hotkeys.hotkeys();
        let s = &f.settings;
        let side = |p: &str| -> mf::ActionSide {
            let k = |n: &str| format!("{p}{n}");
            let action = s.get_int(&k("action"));
            let canvas = s.get_string(&k("canvas"));
            let canvas_scenes = if canvas == "Main" {
                Some(main.clone())
            } else {
                l.canvases.iter().find(|(c, _)| c.name == canvas && !canvas.is_empty()).map(|(_, n)| n.clone())
            };
            let items = l
                .scenes
                .iter()
                .find(|(x, _)| x.name == s.get_string(&k("scene")))
                .map(|(_, sc)| {
                    sc.items.iter().filter_map(|it| l.source(&it.source_uuid).map(|x| x.name.clone())).collect()
                })
                .unwrap_or_default();
            let src = self.named_source(s.get_string(&k("source")));
            let filters = src.as_ref().map(|x| x.filters.iter().map(|f| f.name.clone()).collect()).unwrap_or_default();
            let props = src.as_ref().filter(|_| action == ACTION_SETTING).and_then(|x| {
                let named = x.filters.iter().find(|f| f.name == s.get_string(&k("filter")));
                value_target(x, named, base, true).props
            });
            let hotkeys = match &src {
                Some(x) if action == ACTION_SOURCE_HOTKEY => {
                    let mine: Vec<obs_hotkey::HotkeyId> =
                        owners.iter().filter(|(u, _)| *u == x.uuid).flat_map(|(_, ids)| ids.iter().copied()).collect();
                    infos
                        .iter()
                        .filter(|i| mine.contains(&i.id))
                        .map(|i| (i.description.to_string(), i.name.to_string()))
                        .collect()
                }
                _ => Vec::new(),
            };
            mf::ActionSide { canvas_scenes, items, source: src.is_some(), filters, props, hotkeys }
        };
        let any_global = ["action", "end_action"].iter().any(|k| s.get_int(k) == ACTION_FRONTEND_HOTKEY);
        let global_hotkeys = if any_global {
            infos
                .iter()
                .filter(|i| i.registerer_type == obs_hotkey::RegistererType::Frontend)
                .map(|i| (i.description.to_string(), i.name.to_string()))
                .collect()
        } else {
            Vec::new()
        };
        mf::ActionCtx { canvases, scenes, sources, global_hotkeys, start: side(""), end: side("end_") }
    }
}
