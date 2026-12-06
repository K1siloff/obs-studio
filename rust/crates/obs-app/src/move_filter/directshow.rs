//! « Move Video Capture Device » de Move (`move-directshow-filter.cpp`) :
//! fait glisser les réglages matériels d'un périphérique de capture vidéo
//! DirectShow (contrôle de la caméra : panoramique, zoom, mise au point… ;
//! propriétés vidéo : luminosité, contraste, gain…), un seul (vers une
//! valeur, une valeur tirée au hasard ou ajoutée) ou plusieurs à la fois.
//! Le filtre laisse passer l'image.
//!
//! Le module fait glisser les valeurs dans un fil à lui tant que le
//! mouvement dure, d'après le temps écoulé que fait avancer chaque image,
//! puis pose la valeur finale : ici, chaque image pose la valeur du moment
//! (et le départ la première), la fin la valeur finale.

use super::*;
use obs_platform::dshow_control::{Iface, Range};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const DIRECTSHOW_ID: &str = "move_directshow_filter";
pub const DIRECTSHOW_NAME: &str = "Move Video Capture Device";

/// `move_filter_defaults`, celles du module pour ce filtre.
pub fn directshow_defaults(s: &mut Data) {
    base_defaults(s);
}

/// `PROP_MAX`
const PROP_MAX: i32 = 100;
const TYPE_SINGLE: i64 = 0;
const TYPE_SETTINGS: i64 = 1;
const TYPE_RANDOM: i64 = 2;
const TYPE_ADD: i64 = 3;

/// Les interfaces d'un périphérique (`IAMCameraControl`,
/// `IAMVideoProcAmp`), vues du filtre.
pub trait Camera: Send + Sync {
    fn has(&self, iface: Iface) -> bool;
    /// `Get` : valeur et drapeaux quand l'appel rend `S_OK`.
    fn get(&self, iface: Iface, prop: i32) -> Option<(i32, i32)>;
    /// `GetRange`
    fn range(&self, iface: Iface, prop: i32) -> Option<Range>;
    fn set(&self, iface: Iface, prop: i32, value: i32, flags: i32);
}

impl Camera for obs_platform::dshow_control::DeviceControl {
    fn has(&self, iface: Iface) -> bool {
        obs_platform::dshow_control::DeviceControl::has(self, iface)
    }
    fn get(&self, iface: Iface, prop: i32) -> Option<(i32, i32)> {
        obs_platform::dshow_control::DeviceControl::get(self, iface, prop)
    }
    fn range(&self, iface: Iface, prop: i32) -> Option<Range> {
        obs_platform::dshow_control::DeviceControl::range(self, iface, prop)
    }
    fn set(&self, iface: Iface, prop: i32, value: i32, flags: i32) {
        obs_platform::dshow_control::DeviceControl::set(self, iface, prop, value, flags);
    }
}

/// Interfaces partagées entre le filtre et ses propriétés.
pub type SharedCamera = Arc<dyn Camera>;

/// Préfixe des réglages de chaque interface.
fn prefix(iface: Iface) -> &'static str {
    match iface {
        Iface::Camera => "camera_control_",
        Iface::ProcAmp => "video_proc_amp_",
    }
}

/// `sscanf(name, "camera_control_%i", &i)` : le préfixe, puis un entier
/// signé en décimal, en octal (« 0 ») ou en hexadécimal (« 0x »).
fn scan_prop(name: &str, iface: Iface) -> Option<i32> {
    let rest = name.strip_prefix(prefix(iface))?.trim_start();
    let (neg, rest) = match rest.as_bytes().first() {
        Some(b'-') => (true, &rest[1..]),
        Some(b'+') => (false, &rest[1..]),
        _ => (false, rest),
    };
    let (radix, digits) = if let Some(h) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        if h.chars().next().is_some_and(|c| c.is_ascii_hexdigit()) { (16, h) } else { (10, &rest[..1]) }
    } else if rest.starts_with('0') {
        (8, rest)
    } else {
        (10, rest)
    };
    let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let v = i64::from_str_radix(&digits[..end], radix).unwrap_or(i64::MAX);
    Some((if neg { v.wrapping_neg() } else { v }) as i32)
}

/// `(long)(long long)f` sur x86-64 : hors des entiers 64 bits (infini,
/// NaN), `cvttss2si` rend `INT64_MIN`, soit 0 une fois tronqué.
fn to_long(f: f32) -> i32 {
    // Les infinis et NaN tombent hors de la plage.
    let v = if (-9.223_372e18..9.223_372e18).contains(&f) { f as i64 } else { i64::MIN };
    v as i32
}

/// Glissement entre deux valeurs (`(1 - t) × from + t × to`).
fn lerp(from: i32, to: i32, t: f32) -> i32 {
    to_long((1.0 - t) * from as f32 + t * to as f32)
}

/// `struct move_directshow_info`
#[derive(Clone, Default)]
pub struct MoveDirectshow {
    pub device: Option<String>,
    pub single_setting_name: Option<String>,
    camera: Option<Arc<dyn Camera>>,
    move_value_type: i64,
    int_to: i32,
    int_value: i32,
    int_from: i32,
    int_min: i32,
    int_max: i32,
    /// Réglages glissés de chaque interface : départ et arrivée.
    props: [BTreeMap<i32, (i32, i32)>; 2],
    /// Le fil du module fait glisser les valeurs (`start_event` reçu).
    driving: bool,
}

impl std::fmt::Debug for MoveDirectshow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MoveDirectshow")
            .field("device", &self.device)
            .field("single_setting_name", &self.single_setting_name)
            .field("move_value_type", &self.move_value_type)
            .field("props", &self.props)
            .field("driving", &self.driving)
            .finish_non_exhaustive()
    }
}

const IFACES: [Iface; 2] = [Iface::Camera, Iface::ProcAmp];

impl MoveDirectshow {
    /// `LoadProperties` : les réglages cochés que le périphérique sait lire ;
    /// `overwrite` : leur départ repris de la valeur actuelle.
    fn load_properties(&mut self, s: &Data, overwrite: bool) {
        let Some(cam) = self.camera.clone() else {
            return;
        };
        for (k, iface) in IFACES.into_iter().enumerate() {
            if !cam.has(iface) {
                continue;
            }
            for i in 0..PROP_MAX {
                let id = format!("{}{i}", prefix(iface));
                let map = &mut self.props[k];
                if !s.get_bool(&format!("{id}_enabled")) {
                    map.remove(&i);
                    continue;
                }
                match cam.get(iface, i) {
                    Some((val, _)) => {
                        let to = s.get_int(&id) as i32;
                        match map.get_mut(&i) {
                            None => {
                                map.insert(i, (val, to));
                            }
                            Some(p) => {
                                if overwrite {
                                    p.0 = val;
                                }
                                p.1 = to;
                            }
                        }
                    }
                    None => {
                        map.remove(&i);
                    }
                }
            }
        }
    }

    /// `move_directshow_to_time`
    fn to_time(&self, t: f32) {
        let Some(cam) = self.camera.as_ref() else { return };
        if self.move_value_type == TYPE_SETTINGS {
            for (k, iface) in IFACES.into_iter().enumerate() {
                if !cam.has(iface) {
                    continue;
                }
                for (&i, &(from, to)) in &self.props[k] {
                    let v = lerp(from, to, t);
                    if let Some((val, flags)) = cam.get(iface, i)
                        && val != v
                    {
                        cam.set(iface, i, v, flags);
                    }
                }
            }
        } else if let Some(name) = &self.single_setting_name {
            let v = lerp(self.int_from, self.int_to, t);
            let target = IFACES
                .into_iter()
                .find_map(|iface| if cam.has(iface) { scan_prop(name, iface).map(|i| (iface, i)) } else { None });
            if let Some((iface, i)) = target
                && let Some((val, flags)) = cam.get(iface, i)
                && val != v
            {
                cam.set(iface, i, v, flags);
            }
        }
    }
}

impl MoveFilters {
    fn ds(&mut self, i: usize) -> Option<&mut MoveDirectshow> {
        match &mut self.list[i].kind {
            Kind::DirectShow(d) => Some(d),
            _ => None,
        }
    }

    /// `move_directshow_update`
    pub(super) fn ds_update(&mut self, w: &mut dyn World, i: usize) {
        let s = self.eff(i);
        self.base_update(w, i, &s);
        let device = s.get_string("device");
        let reload = self.ds(i).is_some_and(|d| d.device.as_deref() != Some(device));
        let camera = reload.then(|| w.open_camera(device));
        let Some(d) = self.ds(i) else { return };
        if let Some(camera) = camera {
            d.device = Some(device.to_owned());
            d.camera = camera;
        }
        d.move_value_type = s.get_int("move_value_type");
        if d.move_value_type == TYPE_SETTINGS {
            d.load_properties(&s, false);
        } else {
            d.int_value = s.get_int("setting_int") as i32;
            d.int_min = s.get_int("setting_int_min") as i32;
            d.int_max = s.get_int("setting_int_max") as i32;
            d.single_setting_name = Some(s.get_string("setting_name").to_owned());
        }
    }

    /// `move_directshow_start`
    pub(super) fn ds_start(&mut self, w: &mut dyn World, i: usize) {
        if !self.start_internal(w, i) {
            return;
        }
        if self.list[i].base.reverse {
            return;
        }
        let s = self.eff(i);
        let Some(d) = self.ds(i) else { return };
        if d.move_value_type == TYPE_SETTINGS {
            d.load_properties(&s, true);
        } else if let Some(name) = d.single_setting_name.clone() {
            if let Some(cam) = d.camera.clone() {
                let target = IFACES
                    .into_iter()
                    .find_map(|iface| if cam.has(iface) { scan_prop(&name, iface).map(|p| (iface, p)) } else { None });
                if let Some((iface, p)) = target
                    && let Some((val, _)) = cam.get(iface, p)
                {
                    d.int_from = val;
                    if d.move_value_type == TYPE_ADD {
                        d.int_to = d.int_from.wrapping_add(d.int_value);
                        if let Some(r) = cam.range(iface, p) {
                            if d.int_to < r.min {
                                d.int_to = r.min;
                            }
                            if d.int_to > r.max {
                                d.int_to = r.max;
                            }
                        }
                    }
                }
            }
            if d.move_value_type == TYPE_RANDOM {
                d.int_to = value_fmt::rand_between(i64::from(d.int_min), i64::from(d.int_max)) as i32;
            } else if d.move_value_type != TYPE_ADD {
                d.int_to = d.int_value;
            }
        }
        d.driving = true;
        // Le fil se réveille aussitôt : premier pas au temps du départ.
        self.ds_drive(i);
    }

    /// Un pas du fil du module (`move_directshow_thread`) : tant que le
    /// filtre bouge, la valeur du moment ; ensuite la valeur finale.
    fn ds_drive(&mut self, i: usize) {
        let b = self.list[i].base.clone();
        let Some(d) = self.ds(i) else { return };
        if !d.driving {
            return;
        }
        if b.moving {
            let delay = if b.reverse { b.end_delay } else { b.start_delay };
            let mut t = (b.running_duration * 1000.0 - delay as f32) / b.duration as f32;
            if t >= 1.0 {
                t = 1.0;
            }
            if b.reverse {
                t = 1.0 - t;
            }
            d.to_time(get_eased(t, b.easing, b.easing_function));
        } else {
            d.to_time(1.0);
            d.driving = false;
        }
    }

    /// `move_directshow_tick`, puis un pas du fil du module (le mouvement
    /// suivant a pu repartir ; sinon la valeur finale).
    pub(super) fn ds_tick(&mut self, w: &mut dyn World, i: usize, seconds: f32) {
        let t = self.base_tick(w, i, seconds);
        if t.is_some() && !self.list[i].base.moving {
            self.ended(w, i);
        }
        self.ds_drive(i);
    }

    /// « Lire la valeur » (`move_directshow_get_value`) : chaque réglage
    /// lisible écrit dans les réglages du filtre, la valeur (et, pour le
    /// hasard, les bornes) du réglage choisi aussi.
    pub(super) fn ds_get_value(&mut self, w: &mut dyn World, i: usize) {
        let Some(d) = self.ds(i) else { return };
        let (cam, single, mvt) = (d.camera.clone(), d.single_setting_name.clone(), d.move_value_type);
        let mut s = self.list[i].settings.clone();
        if let Some(cam) = cam {
            for iface in IFACES {
                if !cam.has(iface) {
                    continue;
                }
                for p in 0..PROP_MAX {
                    let Some((val, _)) = cam.get(iface, p) else { continue };
                    let id = format!("{}{p}", prefix(iface));
                    if single.as_deref() == Some(id.as_str()) {
                        s.set_int("setting_int", i64::from(val));
                        if mvt == TYPE_RANDOM
                            && let Some(r) = cam.range(iface, p)
                        {
                            s.set_int("setting_int_min", i64::from(r.min));
                            s.set_int("setting_int_max", i64::from(r.max));
                        }
                    }
                    s.set_int(&id, i64::from(val));
                }
            }
        }
        self.list[i].settings = s.clone();
        let (parent, uuid) = (self.list[i].parent.clone(), self.list[i].uuid.clone());
        w.set_filter_settings(&parent, &uuid, &s);
        self.ds_update(w, i);
    }

    /// Le périphérique et les interfaces ouvertes par le filtre `uuid`.
    pub fn directshow_camera(&self, uuid: &str) -> Option<(Option<String>, Option<SharedCamera>)> {
        self.list.iter().find(|f| f.uuid == uuid).and_then(|f| match &f.kind {
            Kind::DirectShow(d) => Some((d.device.clone(), d.camera.clone())),
            _ => None,
        })
    }
}

// ------------------------------------------------------- propriétés

/// Ouvre les interfaces d'un périphérique (`LoadDevice`).
pub type OpenCamera = Arc<dyn Fn(&str) -> Option<Arc<dyn Camera>> + Send + Sync>;

/// Ce que montrent les propriétés de « Move Video Capture Device ».
#[derive(Clone)]
pub struct DirectshowCtx {
    /// Noms et identifiants des périphériques.
    pub devices: Vec<(String, String)>,
    /// Filtres de Move de la source du filtre.
    pub moves: Vec<String>,
    /// Ce que le filtre retient (`device`, `move_value_type`, interfaces) ;
    /// modifié par les rappels des listes, comme dans le module.
    pub state: Arc<Mutex<DsState>>,
    pub open: OpenCamera,
}

impl std::fmt::Debug for DirectshowCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectshowCtx")
            .field("devices", &self.devices.len())
            .field("moves", &self.moves)
            .finish_non_exhaustive()
    }
}

impl Default for DirectshowCtx {
    fn default() -> Self {
        Self { devices: Vec::new(), moves: Vec::new(), state: Arc::default(), open: Arc::new(|_| None) }
    }
}

/// L'état du filtre que lisent et changent les rappels.
#[derive(Clone, Default)]
pub struct DsState {
    pub device: Option<String>,
    pub move_value_type: i64,
    pub camera: Option<Arc<dyn Camera>>,
}

fn camera_name(i: i32) -> String {
    match i {
        0 => "Panoramique".into(),
        1 => "Inclinaison".into(),
        2 => "Rotation".into(),
        3 => "Zoom".into(),
        4 => "Exposition".into(),
        5 => "Iris".into(),
        6 => "Mise au point".into(),
        _ => format!("Propriété {i}"),
    }
}

fn proc_amp_name(i: i32) -> String {
    match i {
        0 => "Luminosité".into(),
        1 => "Contraste".into(),
        2 => "Teinte".into(),
        3 => "Saturation".into(),
        4 => "Netteté".into(),
        5 => "Gamma".into(),
        6 => "Couleur activée".into(),
        7 => "Balance des blancs".into(),
        8 => "Compensation du contre-jour".into(),
        9 => "Gain".into(),
        _ => format!("Propriété {i}"),
    }
}

const CAMCONTROL: &str = "Contrôle de la caméra";
const PROCAMP: &str = "Propriétés vidéo";

/// Montre ou cache `name` ; vrai s'il a changé.
fn show(props: &mut Properties, name: &str, on: bool) -> bool {
    match props.get_mut(name) {
        Some(p) if p.visible() != on => {
            p.set_visible(on);
            true
        }
        _ => false,
    }
}

/// `device_modified` : listes et groupes refaits d'après le périphérique et
/// le type de mouvement.
fn device_modified(props: &mut Properties, s: &Data, ctx: &DirectshowCtx) -> bool {
    let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
    let device = s.get_string("device");
    let setting_name = s.get_string("setting_name");
    let mut changed = false;
    let move_type = s.get_int("move_value_type");
    if move_type != st.move_value_type {
        changed = true;
        st.move_value_type = move_type;
    }
    let single = move_type != TYPE_SETTINGS;
    if !single {
        for k in ["setting_name", "setting_int", "setting_int_min", "setting_int_max"] {
            changed |= show(props, k, false);
        }
    } else {
        changed |= show(props, "setting_name", true);
        let random = move_type == TYPE_RANDOM;
        changed |= show(props, "setting_int", !random);
        changed |= show(props, "setting_int_min", random);
        changed |= show(props, "setting_int_max", random);
        changed |= show(props, "camcontrol_group", false);
        changed |= show(props, "procamp_group", false);
    }
    if st.device.as_deref() != Some(device) {
        st.device = Some(device.to_owned());
        st.camera = if device.is_empty() { None } else { (ctx.open)(device) };
        changed = true;
    }
    if device.is_empty() {
        if single && let Some(p) = props.get_mut("setting_name") {
            p.list_clear();
        }
        changed |= show(props, "camcontrol_group", false);
        changed |= show(props, "procamp_group", false);
        return changed;
    }
    if !changed {
        return false;
    }
    if single && let Some(p) = props.get_mut("setting_name") {
        p.list_clear();
    }
    for (group, desc) in [("camcontrol_group", CAMCONTROL), ("procamp_group", PROCAMP)] {
        match props.group_mut(group) {
            Some(mut g) => {
                let names: Vec<String> = g.content().iter().map(|p| p.name().to_owned()).collect();
                for n in names {
                    g.content().remove(&n);
                }
            }
            None => {
                props.add_group(group, desc, GroupType::Normal, Properties::new());
            }
        }
    }
    if let Some(cam) = st.camera.clone() {
        for iface in IFACES {
            if !cam.has(iface) {
                continue;
            }
            let (group, title) = match iface {
                Iface::Camera => ("camcontrol_group", CAMCONTROL),
                Iface::ProcAmp => ("procamp_group", PROCAMP),
            };
            for i in 0..PROP_MAX {
                let Some(r) = cam.range(iface, i) else { continue };
                let name = match iface {
                    Iface::Camera => camera_name(i),
                    Iface::ProcAmp => proc_amp_name(i),
                };
                let id = format!("{}{i}", prefix(iface));
                if single {
                    if let Some(p) = props.get_mut("setting_name") {
                        p.list_add_string(&format!("{title} {name}"), &id);
                    }
                    if setting_name == id {
                        if let Some(p) = props.get_mut("setting_int") {
                            if move_type == TYPE_ADD {
                                let span = r.max.wrapping_sub(r.min);
                                p.int_set_limits(span.wrapping_neg(), span, r.delta);
                            } else {
                                p.int_set_limits(r.min, r.max, r.delta);
                            }
                        }
                        for k in ["setting_int_min", "setting_int_max"] {
                            if let Some(p) = props.get_mut(k) {
                                p.int_set_limits(r.min, r.max, r.delta);
                            }
                        }
                    }
                } else {
                    let mut pg = Properties::new();
                    pg.add_int_slider(&id, &name, r.min, r.max, r.delta);
                    if let Some(mut g) = props.group_mut(group) {
                        g.add_group(&format!("{id}_enabled"), &name, GroupType::Checkable, pg);
                    }
                }
            }
        }
    }
    show(props, "camcontrol_group", !single);
    show(props, "procamp_group", !single);
    true
}

/// `move_directshow_properties`
pub fn directshow_properties(ctx: Option<Arc<DirectshowCtx>>) -> Properties {
    let ctx = ctx.unwrap_or_default();
    let mut ppts = Properties::new();
    if let Some(p) = ppts.add_list("device", "Périphérique", ComboType::List, ComboFormat::String) {
        for (name, id) in &ctx.devices {
            p.list_add_string(name, id);
        }
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| device_modified(props, s, &c));
    }
    if let Some(p) = ppts.add_list("move_value_type", "Type de mouvement", ComboType::List, ComboFormat::Int) {
        for (n, v) in [
            ("Un réglage", TYPE_SINGLE),
            ("Plusieurs réglages", TYPE_SETTINGS),
            ("Aléatoire", TYPE_RANDOM),
            ("Ajouter", TYPE_ADD),
        ] {
            p.list_add_int(n, v);
        }
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| device_modified(props, s, &c));
    }
    if let Some(p) = ppts.add_list("setting_name", "Réglage", ComboType::List, ComboFormat::String) {
        let c = ctx.clone();
        p.set_modified_callback(move |props, _, s| device_modified(props, s, &c));
    }
    for (k, label) in
        [("setting_int", "Valeur"), ("setting_int_min", "Valeur minimale"), ("setting_int_max", "Valeur maximale")]
    {
        if let Some(p) = ppts.add_int_slider(k, label, 0, 0, 1) {
            p.set_visible(false);
        }
    }
    ppts.add_group("camcontrol_group", CAMCONTROL, GroupType::Normal, Properties::new());
    ppts.add_group("procamp_group", PROCAMP, GroupType::Normal, Properties::new());
    ppts.add_button("value_get", "Lire la valeur", |_, _| true);
    filter_properties(&mut ppts, &ctx.moves);
    ppts
}

#[cfg(test)]
mod tests;
