//! Filtre « Dynamic Delay » d'Exeldro (obs-dynamic-delay 0.1.4,
//! `dynamic-delay.c`) : la cible est gardée image par image pendant
//! « Durée » secondes ; des raccourcis sur la source font avancer la
//! lecture plus lentement, plus vite, à l'envers ou la mettent en pause
//! (vitesse amenée en douceur par les fonctions d'`easing.c`), ou sautent
//! au début ou à la fin du tampon ; l'image montrée est celle d'il y a
//! « décalage » secondes. Une source de texte peut afficher la vitesse, la
//! vitesse visée et le décalage. Le rendu est dans `video_filters.rs`.

use crate::App;
use crate::move_transition::ease;
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, Properties, PropertyContainer, TextType};
use obs_video::TexId;
use std::collections::VecDeque;
use std::time::Instant;

pub const ID: &str = "dynamic_delay_filter";
/// `DynamicDelay`
pub const NAME: &str = "Dynamic Delay";

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/dynamic-delay.1035/\">Dynamic Delay</a> (0.1.4) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

pub const LINEAR: i64 = 0;
pub const QUADRATIC: i64 = 1;
pub const CUBIC: i64 = 2;
pub const QUARTIC: i64 = 3;
pub const QUINTIC: i64 = 4;
pub const SINE: i64 = 5;
pub const CIRCULAR: i64 = 6;
pub const EXPONENTIAL: i64 = 7;
pub const ELASTIC: i64 = 8;
pub const BOUNCE: i64 = 9;
pub const BACK: i64 = 10;

/// `dynamic_delay_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_double("duration", 10.0);
    s.set_default_double("easing_duration", 1.0);
    s.set_default_int("easing", CUBIC);
    s.set_default_double("slow_forward", 50.0);
    s.set_default_double("fast_forward", 200.0);
    s.set_default_double("slow_backward", -50.0);
    s.set_default_double("fast_backward", -200.0);
    s.set_default_string("text_format", "Speed: %SPEED%%\nTarget speed: %TARGET%\nTime diff: %TIME% seconds");
}

/// `dynamic_delay_properties` (libellés mis en français).
pub fn properties() -> Properties {
    let mut p = Properties::new();
    if let Some(x) = p.add_float("duration", "Durée", 0.0, 10000.0, 1.0) {
        x.float_set_suffix(Some("s"));
    }
    if let Some(l) = p.add_list("easing", "Accélération", ComboType::List, ComboFormat::Int) {
        for (name, v) in [
            ("Linéaire", LINEAR),
            ("Quadratique", QUADRATIC),
            ("Cubique", CUBIC),
            ("Quartique", QUARTIC),
            ("Quintique", QUINTIC),
            ("Sinus", SINE),
            ("Circulaire", CIRCULAR),
            ("Exponentielle", EXPONENTIAL),
            ("Élastique", ELASTIC),
            ("Rebond", BOUNCE),
            ("Recul", BACK),
        ] {
            l.list_add_int(name, v);
        }
    }
    if let Some(x) = p.add_float("easing_duration", "Durée de l'accélération", 0.0, 10.0, 1.0) {
        x.float_set_suffix(Some("s"));
    }
    for (k, label, min, max) in [
        ("slow_forward", "Avant lent", 0.1, 99.9),
        ("fast_forward", "Avant rapide", 100.1, 1000.0),
        ("slow_backward", "Arrière lent", -99.9, -0.1),
        ("fast_backward", "Arrière rapide", -1000.0, -100.1),
    ] {
        if let Some(x) = p.add_float_slider(k, label, min, max, 1.0) {
            x.float_set_suffix(Some("%"));
        }
    }
    if let Some(t) = p.add_text("text_source", "Source de texte", TextType::Default) {
        // `dynamic_delay_text_source_modified`
        t.set_modified_callback(|props, _, s| {
            let on = !s.get_string("text_source").is_empty();
            if let Some(f) = props.get_mut("text_format") {
                f.set_visible(on);
            }
            true
        });
    }
    p.add_text("text_format", "Format du texte", TextType::Multiline);
    p.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    p
}

/// Réglages lus comme `dynamic_delay_update`.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub duration: f64,
    pub easing: u32,
    pub easing_duration: f32,
    pub slow_forward: f64,
    pub fast_forward: f64,
    pub slow_backward: f64,
    pub fast_backward: f64,
    pub text_source: String,
    pub text_format: String,
}

impl Params {
    pub fn read(settings: &Data) -> Self {
        let mut s = settings.clone();
        defaults(&mut s);
        Self {
            duration: s.get_double("duration"),
            easing: s.get_int("easing") as u32,
            easing_duration: s.get_double("easing_duration") as f32,
            slow_forward: s.get_double("slow_forward") / 100.0,
            fast_forward: s.get_double("fast_forward") / 100.0,
            slow_backward: s.get_double("slow_backward") / 100.0,
            fast_backward: s.get_double("fast_backward") / 100.0,
            text_source: s.get_string("text_source").to_owned(),
            text_format: s.get_string("text_format").to_owned(),
        }
    }
}

/// Raccourcis inscrits sur la source (`dynamic_delay_load_hotkeys`).
pub static HOTKEYS: [(&str, &str); 9] = [
    ("skip_begin", "Sauter au début"),
    ("skip_end", "Sauter à la fin"),
    ("forward", "Avant"),
    ("slow_forward", "Avant lent"),
    ("fast_forward", "Avant rapide"),
    ("backward", "Arrière"),
    ("slow_backward", "Arrière lent"),
    ("fast_backward", "Arrière rapide"),
    ("pause", "Pause"),
];

/// Heure de l'image vidéo (`obs_get_video_frame_time`), en nanosecondes
/// depuis le lancement.
pub fn video_time() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// État du filtre (`struct dynamic_delay_info`).
#[derive(Debug)]
pub struct State {
    pub speed: f64,
    pub start_speed: f64,
    pub target_speed: f64,
    pub time_diff: f64,
    /// `easing_started` (0 : pas commencé).
    pub easing_started: u64,
    pub max_duration: f64,
    /// Images gardées : texture et heure, de la plus ancienne à la plus
    /// récente.
    pub frames: VecDeque<(TexId, u64)>,
    pub size: (u32, u32),
    /// Heure de la dernière image gardée (celle de l'image vidéo).
    pub last_ts: u64,
    /// Échéance de la prochaine image vidéo.
    pub next: Option<Instant>,
    /// `enabled` vu au dernier tick.
    pub enabled: bool,
}

impl Default for State {
    /// `dynamic_delay_create` : vitesses à 1.
    fn default() -> Self {
        Self {
            speed: 1.0,
            start_speed: 1.0,
            target_speed: 1.0,
            time_diff: 0.0,
            easing_started: 0,
            max_duration: 0.0,
            frames: VecDeque::new(),
            size: (0, 0),
            last_ts: 0,
            next: None,
            enabled: false,
        }
    }
}

impl State {
    pub fn textures(&self) -> Vec<TexId> {
        self.frames.iter().map(|f| f.0).collect()
    }

    /// Un raccourci (`dynamic_delay_*_hotkey`), `index` dans [`HOTKEYS`].
    pub fn hotkey(&mut self, p: &Params, index: usize) {
        let target = match index {
            0 => {
                if self.start_speed < 1.0 || self.speed < 1.0 {
                    self.start_speed = 1.0;
                    self.target_speed = 1.0;
                    self.easing_started = 0;
                }
                self.time_diff = self.max_duration;
                return;
            }
            1 => {
                if self.start_speed > 1.0 || self.speed > 1.0 {
                    self.start_speed = 1.0;
                    self.target_speed = 1.0;
                    self.easing_started = 0;
                }
                self.time_diff = 0.0;
                return;
            }
            2 => 1.0,
            3 => p.slow_forward,
            4 => p.fast_forward,
            5 => -1.0,
            6 => p.slow_backward,
            7 => p.fast_backward,
            _ => 0.0,
        };
        self.start_speed = self.speed;
        self.target_speed = target;
        self.easing_started = 0;
    }

    /// `dynamic_delay_tick` du filtre activé : vitesse amenée vers la
    /// visée, retour à 1 près des bords du tampon, décalage intégré.
    pub fn tick(&mut self, p: &Params, t: f32, ts: u64) {
        if self.speed != self.target_speed {
            if self.easing_started == 0 {
                self.easing_started = ts;
            }
            let duration = ts.wrapping_sub(self.easing_started) as f64 / 1_000_000_000.0;
            if duration > f64::from(p.easing_duration) || p.easing_duration <= 0.0 {
                self.speed = self.target_speed;
            } else {
                let mut t2 = (duration / f64::from(p.easing_duration)) as f32;
                t2 = match i64::from(p.easing) {
                    QUADRATIC => ease::quadratic_in_out(t2),
                    CUBIC => ease::cubic_in_out(t2),
                    QUARTIC => ease::quartic_in_out(t2),
                    QUINTIC => ease::quintic_in_out(t2),
                    SINE => ease::sine_in_out(t2),
                    CIRCULAR => ease::circular_in_out(t2),
                    EXPONENTIAL => ease::exponential_in_out(t2),
                    ELASTIC => ease::elastic_in_out(t2),
                    BOUNCE => ease::bounce_in_out(t2),
                    BACK => ease::back_in_out(t2),
                    _ => t2,
                };
                self.speed = self.start_speed + (self.target_speed - self.start_speed) * f64::from(t2);
            }
        } else if self.easing_started != 0 {
            self.easing_started = 0;
        }
        let half = f64::from(p.easing_duration) / 2.0;
        if self.speed > 1.0 && self.target_speed > 1.0 && self.time_diff < half
            || self.speed < 1.0 && self.target_speed < 1.0 && self.max_duration - self.time_diff < half
        {
            self.start_speed = self.speed;
            self.target_speed = 1.0;
            self.easing_started = 0;
        }
        let mut time_diff = self.time_diff + (1.0 - self.speed) * f64::from(t);
        if time_diff < 0.0 {
            time_diff = 0.0;
        }
        if time_diff > self.max_duration {
            time_diff = self.max_duration;
        }
        self.time_diff = time_diff;
    }

    /// Début de `dynamic_delay_video_render` : textures retirées du début
    /// du tampon (trop vieilles), et celle à réutiliser pour l'image `ts`.
    pub fn take_slot(&mut self, ts: u64) -> (Option<TexId>, Vec<TexId>) {
        let max_ns = (self.max_duration * 1_000_000_000.0) as u64;
        let mut freed = Vec::new();
        let Some(&(front, front_ts)) = self.frames.front() else { return (None, freed) };
        if ts > front_ts && ts - front_ts < max_ns {
            return (None, freed);
        }
        self.frames.pop_front();
        let mut reuse = front;
        if let Some(&(next, next_ts)) = self.frames.front()
            && ts.abs_diff(next_ts) >= max_ns
        {
            freed.push(reuse);
            self.frames.pop_front();
            reuse = next;
        }
        (Some(reuse), freed)
    }

    /// `draw_frame` : la plus ancienne image plus jeune que le décalage
    /// (la dernière si aucune ; la plus récente sans décalage).
    pub fn pick(&self, ts: u64) -> Option<TexId> {
        if self.time_diff <= 0.0 {
            return self.frames.back().map(|f| f.0);
        }
        let limit = (self.time_diff * 1_000_000_000.0) as u64;
        let mut frame = None;
        for &(id, fts) in &self.frames {
            frame = Some(id);
            if ts.wrapping_sub(fts) < limit {
                break;
            }
        }
        frame
    }
}

/// `dynamic_delay_text` : `%SPEED%`, `%TARGET%` (en pourcentage, une
/// décimale) et `%TIME%` (secondes) remplacés dans le format.
pub fn text(format: &str, speed: f64, target: f64, time_diff: f64) -> String {
    use crate::move_filter::value_fmt::printf_double;
    let mut sf = format.as_bytes().to_vec();
    let mut pos = 0;
    while pos < sf.len() {
        let rest = &sf[pos..];
        let (len, value) = if rest.starts_with(b"%SPEED%") {
            (7, printf_double("%.1f", speed * 100.0) + "%")
        } else if rest.starts_with(b"%TARGET%") {
            (8, printf_double("%.1f", target * 100.0) + "%")
        } else if rest.starts_with(b"%TIME%") {
            (6, printf_double("%.1f", time_diff))
        } else {
            pos += 1;
            continue;
        };
        sf.splice(pos..pos + len, value.bytes());
        pos += value.len();
    }
    String::from_utf8_lossy(&sf).into_owned()
}

impl App {
    /// Chaque image : `dynamic_delay_update` et `dynamic_delay_tick` de
    /// chaque filtre (même source cachée), texte écrit dans la source de
    /// texte, tampons des filtres retirés libérés.
    pub(crate) fn dynamic_delay_tick(&mut self, dt: f32) {
        let Ok(l) = &self.loaded else { return };
        let list: Vec<(String, bool, Params)> = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .flat_map(|s| s.filters.iter().filter(|f| f.id == ID))
            .map(|f| (f.uuid.clone(), f.enabled, Params::read(&f.settings)))
            .collect();
        let Some(v) = self.video.as_mut() else { return };
        let keep: std::collections::HashSet<String> = list.iter().map(|f| f.0.clone()).collect();
        v.dynamic_delay_sync(&keep);
        let ts = video_time();
        let mut texts = Vec::new();
        for (uuid, enabled, p) in &list {
            if let Some((speed, target, time_diff)) = v.dynamic_delay_step(uuid, *enabled, p, dt, ts)
                && !p.text_source.is_empty()
            {
                texts.push((p.text_source.clone(), text(&p.text_format, speed, target, time_diff)));
            }
        }
        if texts.is_empty() {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        let mut changed = false;
        for (name, t) in texts {
            // `obs_get_source_by_name`
            let uuid = self.loaded.as_ref().ok().and_then(|l| {
                l.sources
                    .iter()
                    .chain(l.globals.iter().map(|(_, g)| g))
                    .find(|s| s.name == name)
                    .map(|s| s.uuid.clone())
            });
            let Some(uuid) = uuid else { continue };
            changed |= doc.edit_source_quiet(&uuid, |s| {
                if s.settings.get_string("text") != t {
                    s.settings.set_string("text", &t);
                }
            });
        }
        if changed {
            self.refresh();
        }
    }

    /// Raccourci simple d'un filtre (`FilterKind::Singles`) : `index` dans
    /// la liste de son type.
    pub(crate) fn filter_single_hotkey(&mut self, filter: &str, index: usize) {
        let Ok(l) = &self.loaded else { return };
        let Some(f) = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .flat_map(|s| s.filters.iter())
            .find(|f| f.uuid == filter)
        else {
            return;
        };
        match f.id.as_str() {
            crate::dir_watch_media::ID => {
                if let Some(op) = crate::dir_watch_media::OPS.get(index) {
                    self.dir_watch.pending.push((filter.to_owned(), *op));
                }
            }
            ID => {
                let p = Params::read(&f.settings);
                if let Some(v) = self.video.as_mut() {
                    v.dynamic_delay_hotkey(filter, &p, index);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(s: &str) -> Params {
        Params::read(&Data::from_json(s).unwrap())
    }

    /// Ralenti puis retour à 1 au bord du tampon ; pause ; sauts.
    #[test]
    fn vitesse_et_decalage() {
        let p = params(r#"{"duration": 4.0, "easing": 0, "easing_duration": 0.0}"#);
        let mut s = State { max_duration: p.duration, ..Default::default() };
        // Ralenti à 50 % sans accélération : 0,5 s de retard par seconde.
        s.hotkey(&p, 3);
        assert_eq!((s.start_speed, s.target_speed), (1.0, 0.5));
        let mut ts = 1_000_000_000u64;
        for _ in 0..10 {
            s.tick(&p, 0.1, ts);
            ts += 100_000_000;
        }
        assert_eq!(s.speed, 0.5);
        // `t` est un `float` : 0,1 promu en double.
        assert!((s.time_diff - 0.5).abs() < 1e-6, "{}", s.time_diff);
        // Pause : le retard augmente d'une seconde par seconde, borné.
        s.hotkey(&p, 8);
        for _ in 0..50 {
            s.tick(&p, 0.1, ts);
            ts += 100_000_000;
        }
        assert_eq!(s.time_diff, 4.0);
        // Saut à la fin : direct ; au début : le tampon entier.
        s.hotkey(&p, 1);
        assert_eq!(s.time_diff, 0.0);
        s.hotkey(&p, 0);
        assert_eq!((s.time_diff, s.target_speed), (4.0, 1.0));
        // Accélération cubique sur 1 s : à mi-course, la moitié du chemin.
        let p = params(r#"{"duration": 4.0}"#);
        let mut s = State { max_duration: 4.0, time_diff: 3.0, ..Default::default() };
        s.hotkey(&p, 4);
        s.tick(&p, 0.0, 10);
        s.tick(&p, 0.0, 10 + 500_000_000);
        assert!((s.speed - 1.5).abs() < 1e-6, "{}", s.speed);
        // Près du début du tampon (retard sous la moitié de l'accélération),
        // l'accéléré revient à 1.
        let mut s = State { max_duration: 4.0, time_diff: 0.2, speed: 2.0, target_speed: 2.0, ..Default::default() };
        s.tick(&p, 0.0, 10);
        assert_eq!((s.start_speed, s.target_speed), (2.0, 1.0));
    }

    /// Tampon : images trop vieilles retirées, image d'il y a « décalage ».
    #[test]
    fn tampon_et_image_montree() {
        let ms = 1_000_000u64;
        let mut s = State { max_duration: 1.0, ..Default::default() };
        // Tampon vide : une nouvelle texture.
        assert_eq!(s.take_slot(0), (None, vec![]));
        s.frames = [(1, 0), (2, 400 * ms), (3, 800 * ms)].into();
        // À 0,5 s : la plus ancienne a moins d'une seconde, gardée.
        assert_eq!(s.take_slot(500 * ms), (None, vec![]));
        // À 1 s : la plus ancienne a pile une seconde, réutilisée.
        assert_eq!(s.take_slot(1000 * ms), (Some(1), vec![]));
        s.frames.push_back((1, 1000 * ms));
        // À 2,5 s : la plus ancienne réutilisée, la suivante trop vieille
        // aussi : la première libérée, la seconde réutilisée.
        assert_eq!(s.take_slot(2500 * ms), (Some(3), vec![2]));
        assert_eq!(s.frames, [(1, 1000 * ms)]);
        s.frames.push_back((3, 2500 * ms));
        assert_eq!(s.pick(2500 * ms), Some(3), "sans décalage : la plus récente");
        s.time_diff = 1.2;
        assert_eq!(s.pick(2500 * ms), Some(3), "aucune plus jeune que 1,2 s avant elle");
        s.time_diff = 2.0;
        assert_eq!(s.pick(2500 * ms), Some(1));
        s.time_diff = 0.0001;
        assert_eq!(s.pick(2500 * ms), Some(3));
    }

    /// Texte : remplacements du module, double `%` gardé.
    #[test]
    fn texte_et_reglages() {
        let p = params("{}");
        assert_eq!(text(&p.text_format, 0.5, 1.0, 2.25), "Speed: 50.0%%\nTarget speed: 100.0%\nTime diff: 2.2 seconds");
        assert_eq!((p.duration, p.easing, p.slow_forward, p.fast_backward), (10.0, 2, 0.5, -2.0));
        let props = properties();
        for k in ["duration", "easing", "easing_duration", "slow_forward", "fast_forward", "text_source", "text_format"]
        {
            assert!(props.get(k).is_some(), "{k}");
        }
    }
}
