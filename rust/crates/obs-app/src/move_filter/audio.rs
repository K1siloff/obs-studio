//! « Audio Move » de Move (`audio-move.c`) : un vumètre posé sur la source
//! du filtre (`obs_volmeter` à courbe logarithmique) donne, à chaque paquet
//! de son, une valeur lissée ; à chaque image, elle déplace un élément
//! (position, rotation, échelle, cadre, rognage), règle un nombre d'une
//! source ou d'un filtre, ou, passé un seuil, montre ou cache un élément,
//! active ou désactive un filtre. Le filtre laisse passer le son.

use super::action::find_item;
use super::*;
use obs_audio::filters::Listener;
use obs_audio::{FaderType, PeakMeterType, Volmeter};
use obs_data::NumberType;
use obs_properties::PropertyKind;
use std::sync::Mutex;

/// Écriture d'un réglage.
type Write = Box<dyn FnOnce(&mut Data)>;

pub const AUDIO_MOVE_ID: &str = "audio_move_filter";
pub const AUDIO_MOVE_NAME: &str = "Audio Move";

pub const METER_MAGNITUDE: i64 = 0;
pub const METER_PEAK_SAMPLE: i64 = 1;
pub const METER_PEAK_TRUE: i64 = 2;
pub const METER_INPUT_PEAK_SAMPLE: i64 = 3;
pub const METER_INPUT_PEAK_TRUE: i64 = 4;

pub const AUDIO_ACTION_TRANSFORM: i64 = 0;
pub const AUDIO_ACTION_SETTING: i64 = 1;
pub const AUDIO_ACTION_SOURCE_VISIBILITY: i64 = 2;
pub const AUDIO_ACTION_FILTER_ENABLE: i64 = 3;

pub const THRESHOLD_NONE: i64 = 0;
pub const THRESHOLD_ENABLE_OVER: i64 = 1;
pub const THRESHOLD_ENABLE_UNDER: i64 = 2;
pub const THRESHOLD_DISABLE_OVER: i64 = 3;
pub const THRESHOLD_DISABLE_UNDER: i64 = 4;
pub const THRESHOLD_ENABLE_OVER_DISABLE_UNDER: i64 = 5;
pub const THRESHOLD_ENABLE_UNDER_DISABLE_OVER: i64 = 6;

pub const TRANSFORM_POS_X: i64 = 1;
pub const TRANSFORM_POS_Y: i64 = 2;
pub const TRANSFORM_ROT: i64 = 3;
pub const TRANSFORM_SCALE_X: i64 = 4;
pub const TRANSFORM_SCALE_Y: i64 = 5;
pub const TRANSFORM_BOUNDS_X: i64 = 6;
pub const TRANSFORM_BOUNDS_Y: i64 = 7;
pub const TRANSFORM_CROP_LEFT: i64 = 8;
pub const TRANSFORM_CROP_TOP: i64 = 9;
pub const TRANSFORM_CROP_RIGHT: i64 = 10;
pub const TRANSFORM_CROP_BOTTOM: i64 = 11;
pub const TRANSFORM_CROP_HORIZONTAL: i64 = 12;
pub const TRANSFORM_CROP_VERTICAL: i64 = 13;
pub const TRANSFORM_SCALE: i64 = 14;

/// `audio_move_defaults`
pub fn audio_move_defaults(s: &mut Data) {
    s.set_default_double("factor", 1000.0);
}

/// Vumètre du filtre et valeur lissée (`audio_move_volmeter_updated`).
#[derive(Debug)]
pub struct Tap {
    volmeter: Volmeter,
    meter_type: i64,
    easing: f64,
    pub value: f64,
}

impl Tap {
    fn new() -> Self {
        // `obs_volmeter_create(OBS_FADER_LOG)` : crête par échantillon.
        Self { volmeter: Volmeter::new(FaderType::Log), meter_type: 0, easing: 0.0, value: 0.0 }
    }

    /// Un paquet de la source (`volmeter_source_data_received` puis le
    /// rappel du filtre) : le premier canal, remis en multiplicateur.
    pub fn packet(&mut self, planes: &[&[f32]], frames: usize, muted: bool) {
        let l = self.volmeter.process(planes, frames as u32, muted);
        let db = match self.meter_type {
            METER_MAGNITUDE => l.magnitude[0],
            METER_INPUT_PEAK_SAMPLE | METER_INPUT_PEAK_TRUE => l.input_peak[0],
            METER_PEAK_SAMPLE | METER_PEAK_TRUE => l.peak[0],
            _ => 0.0,
        };
        let v = obs_audio::db_to_mul(db);
        self.value = self.easing * self.value + (1.0 - self.easing) * f64::from(v);
    }
}

/// Un filtre « Audio Move » de la collection.
pub struct AudioMove {
    pub uuid: String,
    pub parent: String,
    pub name: String,
    pub settings: Data,
    pub enabled: bool,
    pub tap: Arc<Mutex<Tap>>,
    /// Rappel de capture de la source parente, gardé tant que le filtre vit.
    _listener: Arc<Listener>,
    action: i64,
    transform: i64,
    base_value: f64,
    factor: f64,
    threshold_action: i64,
    threshold: f64,
    setting_name: String,
    /// Élément visé : scène ou groupe, numéro.
    item: Option<(String, i64)>,
    /// Source visée et l'un de ses filtres.
    target: Option<(String, Option<String>)>,
}

impl std::fmt::Debug for AudioMove {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioMove")
            .field("uuid", &self.uuid)
            .field("name", &self.name)
            .field("enabled", &self.enabled)
            .field("action", &self.action)
            .field("item", &self.item)
            .field("target", &self.target)
            .field("value", &lock(&self.tap).value)
            .finish_non_exhaustive()
    }
}

fn lock(t: &Mutex<Tap>) -> std::sync::MutexGuard<'_, Tap> {
    t.lock().unwrap_or_else(|e| e.into_inner())
}

impl AudioMove {
    /// `audio_move_create` : vumètre, rappel sur la source, puis `update`.
    pub fn new(w: &dyn World, parent: &str, f: &Source) -> Self {
        let tap = Arc::new(Mutex::new(Tap::new()));
        let t = tap.clone();
        let listener: Arc<Listener> = Arc::new(move |planes: &[&[f32]], frames: usize, muted: bool| {
            lock(&t).packet(planes, frames, muted);
        });
        obs_audio::filters::listen(parent, &listener);
        let mut m = Self {
            uuid: f.uuid.clone(),
            parent: parent.to_owned(),
            name: f.name.clone(),
            settings: f.settings.clone(),
            enabled: f.enabled,
            tap,
            _listener: listener,
            action: 0,
            transform: 0,
            base_value: 0.0,
            factor: 0.0,
            threshold_action: 0,
            threshold: 0.0,
            setting_name: String::new(),
            item: None,
            target: None,
        };
        m.update(w);
        m
    }

    /// Le rappel de capture (tests).
    #[cfg(test)]
    pub fn listener(&self) -> &Arc<Listener> {
        &self._listener
    }

    /// `audio_move_update`
    pub fn update(&mut self, w: &dyn World) {
        let mut s = self.settings.clone();
        audio_move_defaults(&mut s);
        {
            let mut t = lock(&self.tap);
            // `obs_volmeter_attach_source` : le volume de la source.
            if let Some(p) = w.source(&self.parent) {
                t.volmeter.set_volume(p.volume);
            }
            let meter_type = s.get_int("meter_type");
            if meter_type != t.meter_type {
                t.meter_type = meter_type;
                match meter_type {
                    METER_INPUT_PEAK_SAMPLE | METER_PEAK_SAMPLE => {
                        t.volmeter.set_peak_meter_type(PeakMeterType::Sample)
                    }
                    METER_INPUT_PEAK_TRUE | METER_PEAK_TRUE => t.volmeter.set_peak_meter_type(PeakMeterType::True),
                    _ => {}
                }
            }
            t.easing = s.get_double("easing") / 100.0;
        }
        self.action = s.get_int("value_action");
        self.transform = s.get_int("transform");
        self.base_value = s.get_double("base_value");
        self.factor = s.get_double("factor");
        // `obs_scene_find_source_recursive` dans la scène ou le groupe.
        self.item = w
            .source_named(s.get_string("scene"))
            .and_then(|sc| find_item(w, &sc.uuid, s.get_string("sceneitem")))
            .map(|(sc, id, _)| (sc, id));
        self.target = None;
        let source = s.get_string("source");
        let filter = s.get_string("filter");
        let named = |src: &Source| w.filters(&src.uuid).into_iter().find(|(_, n, _)| n == filter).map(|(u, ..)| u);
        if self.action == AUDIO_ACTION_FILTER_ENABLE {
            if let Some(src) = w.source_named(source)
                && let Some(f) = named(&src)
            {
                self.target = Some((src.uuid, Some(f)));
            }
        } else if self.action == AUDIO_ACTION_SETTING
            && let Some(src) = w.source_named(source)
        {
            let f = if filter.is_empty() { None } else { named(&src) };
            self.target = Some((src.uuid, f));
        }
        self.threshold_action = s.get_int("threshold_action");
        self.threshold = s.get_double("threshold") / 100.0;
        self.setting_name = s.get_string("setting").to_owned();
    }

    /// L'élément visé existe encore (sinon `item_remove` l'a oublié).
    fn item_alive(&mut self, w: &dyn World) -> Option<(String, i64, bool)> {
        let (scene, id) = self.item.clone()?;
        let (_, items) = w.scene(&scene)?;
        match items.iter().find(|(it, _)| it.id == id) {
            Some((it, _)) => Some((scene, id, it.visible)),
            None => {
                self.item = None;
                None
            }
        }
    }

    /// La cible existe encore (sinon « remove » ou « destroy » l'a oubliée).
    fn target_alive(&mut self, w: &dyn World) -> Option<(String, Option<String>)> {
        let (src, f) = self.target.clone()?;
        let alive = w.source(&src).is_some() && f.as_ref().is_none_or(|f| w.filters(&src).iter().any(|(u, ..)| u == f));
        if !alive {
            self.target = None;
            return None;
        }
        Some((src, f))
    }

    /// Valeur visée : facteur × niveau + base, le niveau ne descendant pas
    /// sous le seuil.
    fn value(&self, level: f64) -> f64 {
        if level < self.threshold {
            self.factor * self.threshold + self.base_value
        } else {
            self.factor * level + self.base_value
        }
    }

    /// Ce que le seuil fait d'un interrupteur ; `None` : rien.
    fn switch(&self, level: f64, on: bool) -> Option<bool> {
        let over = level >= self.threshold;
        let t = self.threshold_action;
        let enable_over = matches!(t, THRESHOLD_ENABLE_OVER | THRESHOLD_ENABLE_OVER_DISABLE_UNDER) && over;
        let enable_under = matches!(t, THRESHOLD_ENABLE_UNDER | THRESHOLD_ENABLE_UNDER_DISABLE_OVER) && !over;
        let disable_over = matches!(t, THRESHOLD_DISABLE_OVER | THRESHOLD_ENABLE_UNDER_DISABLE_OVER) && over;
        let disable_under = matches!(t, THRESHOLD_DISABLE_UNDER | THRESHOLD_ENABLE_OVER_DISABLE_UNDER) && !over;
        if (enable_over || enable_under) && !on {
            Some(true)
        } else if (disable_over || disable_under) && on {
            Some(false)
        } else {
            None
        }
    }

    /// `audio_move_tick`
    pub fn tick(&mut self, w: &mut dyn World) {
        if !self.enabled {
            return;
        }
        // Le volume suit la source (signal « volume » du vumètre).
        if let Some(p) = w.source(&self.parent) {
            lock(&self.tap).volmeter.set_volume(p.volume);
        }
        let level = lock(&self.tap).value;
        match self.action {
            AUDIO_ACTION_TRANSFORM | AUDIO_ACTION_SOURCE_VISIBILITY => {
                if self.item_alive(w).is_none() {
                    self.update(w);
                }
                let Some((scene, id, visible)) = self.item_alive(w) else { return };
                if self.action == AUDIO_ACTION_SOURCE_VISIBILITY {
                    // `obs_sceneitem_set_visible` ne change rien sans écart.
                    if let Some(v) = self.switch(level, visible)
                        && v != visible
                    {
                        w.set_visible(&scene, id, v);
                    }
                    return;
                }
                let Some((canvas, _)) = w.scene(&scene) else { return };
                let (t, val) = (self.transform, self.value(level));
                w.edit_item(&scene, id, &mut |it| set_transform(it, canvas, t, val));
            }
            AUDIO_ACTION_FILTER_ENABLE => {
                if self.target_alive(w).is_none() {
                    self.update(w);
                }
                let Some((src, Some(f))) = self.target_alive(w) else { return };
                let on = w.filter_enabled(&src, &f);
                if let Some(v) = self.switch(level, on) {
                    w.set_filter_enabled(&src, &f, v);
                }
            }
            AUDIO_ACTION_SETTING if !self.setting_name.is_empty() => {
                if self.target_alive(w).is_none() {
                    self.update(w);
                }
                let Some((src, f)) = self.target_alive(w) else { return };
                let Some(target) = w.value_target(&src, f.as_deref(), false) else { return };
                let s = target.settings;
                let (key, val) = (self.setting_name.clone(), self.value(level));
                let write: Option<Write> = match s.item(&key).map(|_| s.number_type(&key)) {
                    Some(NumberType::Int) => (s.get_int(&key) != val as i64).then(|| {
                        let k = key.clone();
                        Box::new(move |d: &mut Data| d.set_int(&k, val as i64)) as Write
                    }),
                    Some(NumberType::Double) => (s.get_double(&key) != val).then(|| {
                        let k = key.clone();
                        Box::new(move |d: &mut Data| d.set_double(&k, val)) as Write
                    }),
                    Some(NumberType::Invalid) => None,
                    None => (s.get_double(&key) != val).then(|| {
                        let k = key.clone();
                        Box::new(move |d: &mut Data| d.set_double(&k, val)) as Write
                    }),
                };
                if let Some(f2) = write {
                    let mut f2 = Some(f2);
                    w.edit_value_target(&src, f.as_deref(), &mut |d| {
                        if let Some(g) = f2.take() {
                            g(d);
                        }
                    });
                }
            }
            _ => {}
        }
    }
}

/// Le réglage de transformation choisi, comme les `obs_sceneitem_set_*`
/// de libobs (coordonnées relatives, rognage jamais négatif).
fn set_transform(it: &mut SceneItem, canvas: Canvas, t: i64, val: f64) {
    let v = val as f32;
    let crop = (val as i32).max(0) as u32;
    match t {
        TRANSFORM_POS_X | TRANSFORM_POS_Y => {
            let mut p = it.absolute_pos(canvas);
            if t == TRANSFORM_POS_X {
                p.x = v;
            } else {
                p.y = v;
            }
            it.pos = obs_scene::item::pos_from_absolute(p, canvas);
        }
        TRANSFORM_ROT => it.rot = v,
        TRANSFORM_SCALE | TRANSFORM_SCALE_X | TRANSFORM_SCALE_Y => {
            let mut s = it.canvas_scale(canvas);
            match t {
                TRANSFORM_SCALE => s = Vec2::new(v, v),
                TRANSFORM_SCALE_X => s.x = v,
                _ => s.y = v,
            }
            it.scale = relative_scale(it, canvas, s);
        }
        TRANSFORM_BOUNDS_X | TRANSFORM_BOUNDS_Y => {
            let mut b = it.absolute_bounds(canvas);
            if t == TRANSFORM_BOUNDS_X {
                b.x = v;
            } else {
                b.y = v;
            }
            it.bounds = obs_scene::item::size_from_absolute(b, canvas);
        }
        TRANSFORM_CROP_LEFT => it.crop.left = crop,
        TRANSFORM_CROP_TOP => it.crop.top = crop,
        TRANSFORM_CROP_RIGHT => it.crop.right = crop,
        TRANSFORM_CROP_BOTTOM => it.crop.bottom = crop,
        TRANSFORM_CROP_HORIZONTAL => {
            it.crop.left = crop;
            it.crop.right = crop;
        }
        TRANSFORM_CROP_VERTICAL => {
            it.crop.top = crop;
            it.crop.bottom = crop;
        }
        _ => {}
    }
}

impl MoveFilters {
    /// Les filtres « Audio Move » de la collection (`create`, `update` quand
    /// les réglages changent, `destroy`).
    pub(super) fn audio_sync(&mut self, w: &mut dyn World, filters: &[(String, Source)]) {
        self.audio.retain(|a| filters.iter().any(|(p, f)| *p == a.parent && f.uuid == a.uuid));
        for (parent, f) in filters.iter().filter(|(_, f)| f.id == AUDIO_MOVE_ID) {
            match self.audio.iter_mut().find(|a| a.uuid == f.uuid) {
                Some(a) => {
                    a.enabled = f.enabled;
                    a.name = f.name.clone();
                    if a.settings != f.settings {
                        a.settings = f.settings.clone();
                        a.update(w);
                    }
                }
                None => self.audio.push(AudioMove::new(w, parent, f)),
            }
        }
    }
}

// ------------------------------------------------------- propriétés

/// Ce que les propriétés d'« Audio Move » lisent de la collection.
#[derive(Clone, Debug, Default)]
pub struct AudioMoveCtx {
    /// `obs_enum_canvases`
    pub canvases: Vec<String>,
    /// Scènes puis groupes, rangés par nom.
    pub scenes: Vec<String>,
    /// Sources puis scènes, rangées par nom.
    pub sources: Vec<String>,
    /// Scènes du canevas choisi ; `None` : pas de canevas de ce nom.
    pub canvas_scenes: Option<Vec<String>>,
    /// Sources des éléments de la scène ou du groupe choisi.
    pub items: Vec<String>,
    /// Filtres de la source choisie, sans les « Audio Move ».
    pub filters: Vec<String>,
    /// Propriétés du filtre choisi, sinon de la source.
    pub props: Option<Properties>,
}

fn strings(props: &mut Properties, name: &str, items: &[String]) {
    if let Some(p) = props.get_mut(name) {
        p.list_clear();
        for n in items.iter().filter(|n| !n.is_empty()) {
            p.list_add_string(n, n);
        }
    }
}

fn vis(props: &mut Properties, name: &str, on: bool) {
    if let Some(p) = props.get_mut(name) {
        p.set_visible(on);
    }
}

/// `load_properties` : réglages entiers et réels visibles, groupes ouverts.
fn load_properties(ps: &Properties, list: &mut Vec<(String, String)>) {
    for p in ps.iter() {
        if !p.visible() {
            continue;
        }
        match p.kind() {
            PropertyKind::Group(g) => load_properties(&g.content, list),
            PropertyKind::Float(_) | PropertyKind::Int(_) => {
                list.push((p.description().unwrap_or_default().to_owned(), p.name().to_owned()));
            }
            _ => {}
        }
    }
}

/// `audio_move_action_changed`
fn action_changed(props: &mut Properties, s: &Data, ctx: &AudioMoveCtx) -> bool {
    let action = s.get_int("value_action");
    let placed = action == AUDIO_ACTION_TRANSFORM || action == AUDIO_ACTION_SOURCE_VISIBILITY;
    if placed {
        strings(props, "canvas", &ctx.canvases);
        strings(props, "scene", &ctx.scenes);
    }
    for n in ["canvas", "scene", "sceneitem"] {
        vis(props, n, placed);
    }
    let sourced = action == AUDIO_ACTION_SETTING || action == AUDIO_ACTION_FILTER_ENABLE;
    if sourced {
        strings(props, "source", &ctx.sources);
    }
    vis(props, "source", sourced);
    vis(props, "filter", sourced);
    let valued = action == AUDIO_ACTION_SETTING || action == AUDIO_ACTION_TRANSFORM;
    vis(props, "base_value", valued);
    vis(props, "factor", valued);
    let switched = action == AUDIO_ACTION_SOURCE_VISIBILITY || action == AUDIO_ACTION_FILTER_ENABLE;
    vis(props, "threshold_action", switched);
    vis(props, "transform", action == AUDIO_ACTION_TRANSFORM);
    vis(props, "setting", action == AUDIO_ACTION_SETTING);
    true
}

/// `audio_move_source_changed` : filtres de la source, puis ses réglages
/// numériques (ou ceux du filtre choisi).
fn source_changed(props: &mut Properties, ctx: &AudioMoveCtx) -> bool {
    strings(props, "filter", &ctx.filters);
    let mut settings = Vec::new();
    if let Some(ps) = &ctx.props {
        load_properties(ps, &mut settings);
    }
    if let Some(p) = props.get_mut("setting") {
        p.list_clear();
        for (d, n) in &settings {
            p.list_add_string(d, n);
        }
    }
    true
}

/// `audio_move_properties`
pub fn audio_move_properties(ctx: Option<Arc<AudioMoveCtx>>) -> Properties {
    let ctx = ctx.unwrap_or_default();
    let mut ppts = Properties::new();
    if let Some(p) = ppts.add_list("meter_type", "Type de mesure", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Moyenne (magnitude)", METER_MAGNITUDE),
            ("Crête (échantillon)", METER_PEAK_SAMPLE),
            ("Crête réelle", METER_PEAK_TRUE),
            ("Crête d'entrée (échantillon)", METER_INPUT_PEAK_SAMPLE),
            ("Crête d'entrée réelle", METER_INPUT_PEAK_TRUE),
        ] {
            p.list_add_int(n, v);
        }
    }
    ppts.add_float_slider("easing", "Lissage", 0.0, 99.99, 0.01);
    if let Some(p) = ppts.add_list("value_action", "Action", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Transformation", AUDIO_ACTION_TRANSFORM),
            ("Réglage", AUDIO_ACTION_SETTING),
            ("Visibilité de la source", AUDIO_ACTION_SOURCE_VISIBILITY),
            ("Activation du filtre", AUDIO_ACTION_FILTER_ENABLE),
        ] {
            p.list_add_int(n, v);
        }
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| action_changed(props, s, &c));
    }
    if let Some(p) = ppts.add_list("canvas", "Canevas", ComboType::Editable, ComboFormat::String) {
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, _| {
            strings(props, "scene", c.canvas_scenes.as_deref().unwrap_or_default());
            true
        });
    }
    if let Some(p) = ppts.add_list("scene", "Scène", ComboType::Editable, ComboFormat::String) {
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, _| {
            strings(props, "sceneitem", &c.items);
            true
        });
    }
    ppts.add_list("sceneitem", "Source", ComboType::Editable, ComboFormat::String);
    for (n, label) in [("source", "Source"), ("filter", "Filtre")] {
        if let Some(p) = ppts.add_list(n, label, ComboType::Editable, ComboFormat::String) {
            let c = ctx.clone();
            p.set_modified_callback(move |props, _, _| source_changed(props, &c));
        }
    }
    if let Some(p) = ppts.add_list("transform", "Transformation", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Position X", TRANSFORM_POS_X),
            ("Position Y", TRANSFORM_POS_Y),
            ("Rotation", TRANSFORM_ROT),
            ("Échelle", TRANSFORM_SCALE),
            ("Échelle X", TRANSFORM_SCALE_X),
            ("Échelle Y", TRANSFORM_SCALE_Y),
            ("Cadre X", TRANSFORM_BOUNDS_X),
            ("Cadre Y", TRANSFORM_BOUNDS_Y),
            ("Rognage gauche", TRANSFORM_CROP_LEFT),
            ("Rognage haut", TRANSFORM_CROP_TOP),
            ("Rognage droite", TRANSFORM_CROP_RIGHT),
            ("Rognage bas", TRANSFORM_CROP_BOTTOM),
            ("Rognage horizontal", TRANSFORM_CROP_HORIZONTAL),
            ("Rognage vertical", TRANSFORM_CROP_VERTICAL),
        ] {
            p.list_add_int(n, v);
        }
    }
    ppts.add_list("setting", "Réglage", ComboType::List, ComboFormat::String);
    ppts.add_float("base_value", "Valeur de base", -f64::MAX, f64::MAX, 0.01);
    ppts.add_float("factor", "Facteur", -f64::MAX, f64::MAX, 0.01);
    if let Some(p) = ppts.add_list("threshold_action", "Action au seuil", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Aucune", THRESHOLD_NONE),
            ("Activer au-dessus", THRESHOLD_ENABLE_OVER),
            ("Activer en dessous", THRESHOLD_ENABLE_UNDER),
            ("Désactiver au-dessus", THRESHOLD_DISABLE_OVER),
            ("Désactiver en dessous", THRESHOLD_DISABLE_UNDER),
            ("Activer au-dessus, désactiver en dessous", THRESHOLD_ENABLE_OVER_DISABLE_UNDER),
            ("Activer en dessous, désactiver au-dessus", THRESHOLD_ENABLE_UNDER_DISABLE_OVER),
        ] {
            p.list_add_int(n, v);
        }
    }
    ppts.add_float_slider("threshold", "Seuil", 0.0, 100.0, 0.01);
    ppts.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    ppts
}

#[cfg(test)]
mod tests;
