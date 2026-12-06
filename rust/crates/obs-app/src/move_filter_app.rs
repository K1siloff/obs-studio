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

    fn src(&self, uuid: &str) -> Option<Source> {
        if self.changed { self.doc.source_by_uuid(uuid) } else { self.l.source(uuid).cloned() }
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

    fn source_named(&self, name: &str) -> Option<Source> {
        if name.is_empty() {
            return None;
        }
        if self.changed {
            self.sources().into_iter().find(|s| s.name == name)
        } else {
            self.l.sources.iter().find(|s| s.name == name).cloned()
        }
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
            .flat_map(|s| s.filters.iter().filter(|f| mf::is_ported(&f.id)).map(|f| (s.uuid.clone(), f.clone())))
            .collect();
        if list.is_empty() && self.move_filters.list.is_empty() {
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
        if self.move_filters.list.is_empty() {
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
    }
}
