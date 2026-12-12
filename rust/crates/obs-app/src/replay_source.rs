//! « Replay Source » d'Exeldro (obs-replay-source 1.8.2, `replay.c`,
//! `replay-filter.c`, `replay-filter-async.c`, `replay-filter-audio.c`,
//! `replay-source.c`) : des filtres posés sur une source vidéo et une
//! source audio gardent leurs dernières images et leur son en mémoire ; la
//! source « Replay Source » les reprend (raccourci, son, bouton) et les
//! rejoue au ralenti ou en accéléré, à l'endroit ou à l'envers, découpés,
//! image par image, une relecture après l'autre ; elle peut écrire une
//! source de texte, rogner une barre de progression, changer de scène et
//! enregistrer la relecture dans un fichier.
//!
//! Ce module tient les tampons des filtres ([`Capture`]) et la lecture
//! ([`Player`]) ; l'application les relie à la collection
//! (`replay_source_tick`), le rendu capture les images et montre la
//! relecture (`video.rs`, `video_filters.rs`).

use crate::App;
use crate::media::MediaEvent;
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, PathType, Properties, PropertyContainer, TextType};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

pub const ID: &str = "replay_source";
/// `ReplaySource`
pub const NAME: &str = "Replay Source";
/// `REPLAY_FILTER_ID` : capture de l'image rendue de la cible.
pub const FILTER_ID: &str = "replay_filter";
/// `REPLAY_FILTER_ASYNC_ID` : capture des images d'une source asynchrone.
pub const FILTER_ASYNC_ID: &str = "replay_filter_async";
/// `REPLAY_FILTER_AUDIO_ID` : capture du son seul.
pub const FILTER_AUDIO_ID: &str = "replay_filter_audio";
/// `ReplayFilter`, `ReplayFilterAsync`, `ReplayFilterAudio`
pub const FILTER_NAME: &str = "Replay Filter";
pub const FILTER_ASYNC_NAME: &str = "Replay Filter Async";
pub const FILTER_AUDIO_NAME: &str = "Replay Filter Audio";

pub const VISIBILITY_ACTION_RESTART: i64 = 0;
pub const VISIBILITY_ACTION_PAUSE: i64 = 1;
pub const VISIBILITY_ACTION_CONTINUE: i64 = 2;
pub const VISIBILITY_ACTION_NONE: i64 = 3;

pub const END_ACTION_HIDE: i64 = 0;
pub const END_ACTION_PAUSE: i64 = 1;
pub const END_ACTION_LOOP: i64 = 2;
pub const END_ACTION_REVERSE: i64 = 3;
pub const END_ACTION_HIDE_ALL: i64 = 4;
pub const END_ACTION_PAUSE_ALL: i64 = 5;
pub const END_ACTION_LOOP_ALL: i64 = 6;
pub const END_ACTION_REVERSE_ALL: i64 = 7;

const SETTING_SPEED_MIN: f32 = 0.01;
const SETTING_SPEED_MAX: f32 = 400.0;
const MSEC_TO_NSEC: u64 = 1_000_000;
/// `MAX_TS_VAR`
const MAX_TS_VAR: u64 = 2_000_000_000;

/// Les identifiants des trois filtres.
pub fn is_filter(id: &str) -> bool {
    matches!(id, FILTER_ID | FILTER_ASYNC_ID | FILTER_AUDIO_ID)
}

// ------------------------------------------------------------ images et son

/// Image gardée (`struct obs_source_frame`).
#[derive(Clone)]
pub(crate) enum Img {
    /// Image rendue de la cible (`replay_filter`), relue du GPU : RGBA
    /// 8 bits, alpha prémultiplié.
    Rgba { width: u32, height: u32, data: Arc<Vec<u8>> },
    /// Image d'une source média (`replay_filter_async`), alpha droit.
    Media { frame: Arc<crate::media::VideoFrame>, linear_alpha: bool },
    /// Image d'un périphérique de capture (`replay_filter_async`).
    Dshow(Arc<crate::dshow_source::Frame>),
}

impl Img {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Self::Rgba { width, height, .. } => (*width, *height),
            Self::Media { frame, .. } => (frame.width, frame.height),
            Self::Dshow(f) => (f.width, f.height),
        }
    }

    /// Même image (les copies partagent leurs pixels).
    pub fn same(&self, other: &Img) -> bool {
        match (self, other) {
            (Self::Rgba { data: a, .. }, Self::Rgba { data: b, .. }) => Arc::ptr_eq(a, b),
            (Self::Media { frame: a, .. }, Self::Media { frame: b, .. }) => Arc::ptr_eq(a, b),
            (Self::Dshow(a), Self::Dshow(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Image et son horodatage (ns).
#[derive(Clone)]
pub(crate) struct Frame {
    pub ts: u64,
    pub img: Img,
}

/// Paquet de son gardé (`struct obs_audio_data`).
#[derive(Clone, Debug)]
pub(crate) struct Packet {
    pub ts: u64,
    pub planes: Arc<Vec<Vec<f32>>>,
    pub frames: usize,
}

/// `uint64_diff`
fn uint64_diff(a: u64, b: u64) -> u64 {
    a.abs_diff(b)
}

/// `db_to_mul`
fn db_to_mul(db: f32) -> f32 {
    if db.is_finite() { 10f32.powf(db / 20.0) } else { 0.0 }
}

/// Tampons d'un filtre (`struct replay_filter`).
#[derive(Default)]
pub(crate) struct Capture {
    pub video: VecDeque<Frame>,
    pub audio: VecDeque<Packet>,
    /// `oai` : fréquence et canaux du son gardé.
    pub rate: u32,
    pub channels: usize,
    /// Durée gardée (ns).
    pub duration: u64,
    /// `timing_adjust` (entier signé du C, en arithmétique modulaire).
    timing_adjust: u64,
    /// Seuil du déclenchement au son, en amplitude.
    pub threshold: f32,
    /// `trigger_threshold` posé : la relecture se charge au son.
    pub sound_trigger: bool,
    /// Le seuil a été franchi (`trigger_threshold` appelé), pris par la
    /// source au tick suivant.
    pub triggered: bool,
    /// `internal_frames` (filtre asynchrone).
    pub internal_frames: bool,
}

impl Capture {
    /// `replay_filter_update` : durée en ms ; plus courte, les images
    /// gardées partent (le son reste, comme le module).
    pub fn set_duration(&mut self, ms: i64) {
        let new = (ms as u64).wrapping_mul(MSEC_TO_NSEC);
        if new < self.duration {
            self.video.clear();
        }
        self.duration = new;
    }

    /// Réglages d'un filtre selon son type (`replay_filter_update` des
    /// trois modules) : le filtre vidéo rendu ne lit pas le seuil (zéro).
    pub fn update(&mut self, id: &str, s: &Data) {
        self.set_duration(s.get_int("duration"));
        if id != FILTER_ID {
            self.threshold = db_to_mul(s.get_double("threshold") as f32);
        }
        if id == FILTER_ASYNC_ID {
            self.internal_frames = s.get_bool("internal_frames");
        }
    }

    /// `replay_filter_raw_video` : image rendue de la cible ; les plus
    /// vieilles que la durée partent.
    pub fn push_rendered(&mut self, ts: u64, img: Img) {
        self.video.push_back(Frame { ts, img });
        let mut cur = self.video.front().map_or(0, |f| ts.wrapping_sub(f.ts));
        while cur > 0 && cur > self.duration {
            self.video.pop_front();
            cur = self.video.front().map_or(0, |f| ts.wrapping_sub(f.ts));
        }
    }

    /// Recalage d'un horodatage sur l'horloge (`timing_adjust`).
    fn adjust(&mut self, ts: u64, os_time: u64) -> u64 {
        let mut adjusted = ts.wrapping_add(self.timing_adjust);
        if self.timing_adjust != 0 && uint64_diff(os_time, ts) < MAX_TS_VAR {
            adjusted = ts;
            self.timing_adjust = 0;
        } else if uint64_diff(os_time, adjusted) > MAX_TS_VAR {
            self.timing_adjust = os_time.wrapping_sub(ts);
            adjusted = os_time;
        }
        adjusted
    }

    /// `replay_filter_video` : une image plus récente que la dernière
    /// gardée est copiée (recalée sur l'horloge), puis les trop vieilles
    /// partent.
    pub fn push_async(&mut self, ts: u64, img: Img, os_time: u64) {
        let mut last = self.video.back().map_or(0, |f| f.ts);
        if ts.wrapping_add(self.timing_adjust) > last {
            let adjusted = self.adjust(ts, os_time);
            self.video.push_back(Frame { ts: adjusted, img });
            last = adjusted;
        }
        if last == 0 {
            return;
        }
        let mut cur = self.video.front().map_or(0, |f| last.wrapping_sub(f.ts));
        while cur > 0 && cur > self.duration {
            self.video.pop_front();
            cur = self.video.front().map_or(0, |f| last.wrapping_sub(f.ts));
        }
    }

    /// `replay_filter_audio` : le paquet est copié et recalé ; au-dessus du
    /// seuil, la relecture au son est demandée ; le son plus vieux que la
    /// durée et `MAX_TS_VAR` part.
    pub fn push_audio(&mut self, planes: &[&[f32]], frames: usize, rate: u32, ts: u64, os_time: u64) {
        let mut trigger = !self.sound_trigger;
        let mut copy = Vec::with_capacity(planes.len());
        for p in planes {
            let p = &p[..frames.min(p.len())];
            if !trigger && p.iter().any(|x| x.abs() > self.threshold) {
                trigger = true;
            }
            copy.push(p.to_vec());
        }
        if self.sound_trigger && trigger {
            self.triggered = true;
        }
        self.rate = rate;
        self.channels = planes.len();
        let adjusted = self.adjust(ts, os_time);
        self.audio.push_back(Packet { ts: adjusted, planes: Arc::new(copy), frames });
        let mut cur = self.audio.front().map_or(0, |p| adjusted.wrapping_sub(p.ts));
        while self.audio.len() > 1 && cur >= self.duration.wrapping_add(MAX_TS_VAR) {
            self.audio.pop_front();
            cur = self.audio.front().map_or(0, |p| adjusted.wrapping_sub(p.ts));
        }
    }
}

/// Filtre branché sur une source : son type, son état et ses tampons.
#[derive(Clone)]
pub(crate) struct Tap {
    pub filter: String,
    pub id: &'static str,
    pub enabled: bool,
    pub cap: Arc<Mutex<Capture>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tampons des filtres, par filtre.
static CAPTURES: LazyLock<Mutex<HashMap<String, Arc<Mutex<Capture>>>>> = LazyLock::new(Default::default);
/// Filtres des sources, par source.
static TAPS: LazyLock<Mutex<HashMap<String, Vec<Tap>>>> = LazyLock::new(Default::default);

/// Les tampons d'un filtre (créés à la première demande).
pub(crate) fn capture(filter: &str) -> Arc<Mutex<Capture>> {
    lock(&CAPTURES).entry(filter.to_owned()).or_default().clone()
}

/// Les tampons d'un filtre, s'il existe.
pub(crate) fn find_capture(filter: &str) -> Option<Arc<Mutex<Capture>>> {
    lock(&CAPTURES).get(filter).cloned()
}

/// Filtres des sources (rendus par l'application à chaque changement) ;
/// les tampons des filtres disparus sont libérés (`replay_filter_destroy`).
pub(crate) fn set_taps(taps: HashMap<String, Vec<Tap>>) {
    let keep: std::collections::HashSet<String> = taps.values().flatten().map(|t| t.filter.clone()).collect();
    lock(&CAPTURES).retain(|k, _| keep.contains(k));
    *lock(&TAPS) = taps;
}

fn taps_of(source: &str) -> Vec<Tap> {
    let t = lock(&TAPS);
    if t.is_empty() {
        return Vec::new();
    }
    t.get(source).cloned().unwrap_or_default()
}

/// Son filtré d'une source (`filter_audio` des filtres activés).
pub(crate) fn tap_audio(source: &str, planes: &[&[f32]], frames: usize, rate: u32) {
    let taps = taps_of(source);
    if taps.is_empty() {
        return;
    }
    let now = crate::audio::now_ns();
    for t in taps.iter().filter(|t| t.enabled) {
        lock(&t.cap).push_audio(planes, frames, rate, now, now);
    }
}

/// Image d'une source asynchrone vers ses filtres asynchrones activés :
/// `internal` vrai à sa sortie par le lecteur (images internes), faux à
/// son affichage.
pub(crate) fn tap_async(source: &str, ts: u64, img: &Img, internal: bool) {
    let taps = taps_of(source);
    if taps.is_empty() {
        return;
    }
    let now = crate::audio::now_ns();
    for t in taps.iter().filter(|t| t.enabled && t.id == FILTER_ASYNC_ID) {
        let mut c = lock(&t.cap);
        if c.internal_frames == internal {
            c.push_async(ts, img.clone(), now);
        }
    }
}

/// Une source a-t-elle des filtres asynchrones à nourrir ?
pub(crate) fn wants_async(source: &str) -> bool {
    taps_of(source).iter().any(|t| t.enabled && t.id == FILTER_ASYNC_ID)
}

/// Sources média réglées en « alpha linéaire »
/// (`OBS_SOURCE_FRAME_LINEAR_ALPHA` de leurs images).
static LINEAR_ALPHA: LazyLock<Mutex<std::collections::HashSet<String>>> = LazyLock::new(Default::default);

pub(crate) fn set_linear_alpha(source: &str, on: bool) {
    let mut s = lock(&LINEAR_ALPHA);
    if on {
        s.insert(source.to_owned());
    } else {
        s.remove(source);
    }
}

/// Image d'une source média (lecteur ou affichage).
pub(crate) fn tap_media(source: &str, frame: &Arc<crate::media::VideoFrame>, internal: bool) {
    if !wants_async(source) {
        return;
    }
    let linear_alpha = lock(&LINEAR_ALPHA).contains(source);
    let img = Img::Media { frame: frame.clone(), linear_alpha };
    tap_async(source, crate::audio::now_ns(), &img, internal);
}

/// Image d'un périphérique de capture (reçue, horodatée par lui, ou
/// affichée).
pub(crate) fn tap_dshow(source: &str, ts: u64, frame: &Arc<crate::dshow_source::Frame>, internal: bool) {
    if !wants_async(source) {
        return;
    }
    tap_async(source, ts, &Img::Dshow(frame.clone()), internal);
}

// ------------------------------------------------------------ relecture

/// Une relecture (`struct replay`) : images et son partagés avec les
/// copies (relecture courante, enregistrement).
#[derive(Clone, Default)]
pub(crate) struct Replay {
    pub video: Arc<Vec<Frame>>,
    pub audio: Arc<Vec<Packet>>,
    /// `oai`
    pub rate: u32,
    pub channels: usize,
    pub first: u64,
    pub last: u64,
    pub duration: u64,
    pub trim_front: i64,
    pub trim_end: i64,
}

impl Replay {
    fn count(&self) -> u64 {
        self.video.len() as u64
    }

    fn audio_count(&self) -> u64 {
        self.audio.len() as u64
    }

    fn ts(&self, i: u64) -> u64 {
        self.video[i as usize].ts
    }

    /// `(int64_t)((last - first) * 100.0 / speed)`
    fn span(&self, speed: f32) -> i64 {
        ((self.last as i64 - self.first as i64) as f64 * 100.0 / f64::from(speed)) as i64
    }
}

/// `(uint64_t)(x * 100.0 / speed)` d'une découpe (négative comprise, comme
/// la conversion de MSVC).
fn scaled_u64(x: i64, speed: f32) -> u64 {
    (x as f64 * 100.0 / f64::from(speed)) as i64 as u64
}

/// `(int64_t)(d * 100.0 / speed)` d'une durée positive.
fn scaled_i64(d: u64, speed: f32) -> i64 {
    (d as f64 * 100.0 / f64::from(speed)) as i64
}

/// État de l'enregistrement (`enum saving_status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Saving {
    #[default]
    None,
    Starting,
    /// Le fil d'encodage écrit le fichier.
    Writing,
}

/// Raccourcis de la source (`replay_source_create`), dans leur ordre.
pub static HOTKEYS: [(&str, &str); 37] = [
    ("ReplaySource.Replay", "Charger la relecture"),
    ("ReplaySource.Next", "Suivante"),
    ("ReplaySource.Previous", "Précédente"),
    ("ReplaySource.First", "Première"),
    ("ReplaySource.Last", "Dernière"),
    ("ReplaySource.Remove", "Retirer"),
    ("ReplaySource.Clear", "Vider"),
    ("ReplaySource.Save", "Enregistrer la relecture"),
    ("ReplaySource.Restart", "Redémarrer"),
    ("ReplaySource.Pause", "Pause"),
    ("ReplaySource.Faster", "Plus vite (3/2)"),
    ("ReplaySource.Slower", "Plus lent (2/3)"),
    ("ReplaySource.FasterBy5", "Plus vite de 5 %"),
    ("ReplaySource.SlowerBy5", "Plus lent de 5 %"),
    ("ReplaySource.NormalOrFaster", "Normale ou plus vite"),
    ("ReplaySource.NormalOrSlower", "Normale ou plus lent"),
    ("ReplaySource.NormalSpeed", "Vitesse normale"),
    ("ReplaySource.HalfSpeed", "Demi-vitesse"),
    ("ReplaySource.DoubleSpeed", "Double vitesse"),
    ("ReplaySource.TrimFront", "Couper le début"),
    ("ReplaySource.TrimEnd", "Couper la fin"),
    ("ReplaySource.TrimReset", "Annuler les coupes"),
    ("ReplaySource.Reverse", "Inverser"),
    ("ReplaySource.Forward", "En avant"),
    ("ReplaySource.Backward", "En arrière"),
    ("ReplaySource.ForwardOrFaster", "En avant ou plus vite"),
    ("ReplaySource.BackwardOrFaster", "En arrière ou plus vite"),
    ("ReplaySource.Disable", "Désactiver"),
    ("ReplaySource.Enable", "Activer"),
    ("ReplaySource.DisableNextScene", "Désactiver la scène suivante"),
    ("ReplaySource.EnableNextScene", "Activer la scène suivante"),
    ("ReplaySource.NextSceneCurrent", "Scène suivante = scène actuelle"),
    ("ReplaySource.NextScene", "Passer à la scène suivante"),
    ("ReplaySource.PrevFrame", "Reculer d'une image"),
    ("ReplaySource.NextFrame", "Avancer d'une image"),
    ("ReplaySource.PrevNFrames", "Reculer de « N » images"),
    ("ReplaySource.NextNFrames", "Avancer de « N » images"),
];

/// Rangs des raccourcis dans [`HOTKEYS`].
pub mod hk {
    pub const LOAD: usize = 0;
    pub const NEXT: usize = 1;
    pub const PREVIOUS: usize = 2;
    pub const FIRST: usize = 3;
    pub const LAST: usize = 4;
    pub const REMOVE: usize = 5;
    pub const CLEAR: usize = 6;
    pub const SAVE: usize = 7;
    pub const RESTART: usize = 8;
    pub const PAUSE: usize = 9;
    pub const FASTER: usize = 10;
    pub const SLOWER: usize = 11;
    pub const FASTER_5: usize = 12;
    pub const SLOWER_5: usize = 13;
    pub const NORMAL_OR_FASTER: usize = 14;
    pub const NORMAL_OR_SLOWER: usize = 15;
    pub const NORMAL: usize = 16;
    pub const HALF: usize = 17;
    pub const DOUBLE: usize = 18;
    pub const TRIM_FRONT: usize = 19;
    pub const TRIM_END: usize = 20;
    pub const TRIM_RESET: usize = 21;
    pub const REVERSE: usize = 22;
    pub const FORWARD: usize = 23;
    pub const BACKWARD: usize = 24;
    pub const FORWARD_OR_FASTER: usize = 25;
    pub const BACKWARD_OR_FASTER: usize = 26;
    pub const DISABLE: usize = 27;
    pub const ENABLE: usize = 28;
    pub const DISABLE_NEXT_SCENE: usize = 29;
    pub const ENABLE_NEXT_SCENE: usize = 30;
    pub const NEXT_SCENE_CURRENT: usize = 31;
    pub const NEXT_SCENE: usize = 32;
    pub const PREV_FRAME: usize = 33;
    pub const NEXT_FRAME: usize = 34;
    pub const PREV_N_FRAMES: usize = 35;
    pub const NEXT_N_FRAMES: usize = 36;
}

/// `execute_action` des réglages : le raccourci qu'il désigne.
pub fn execute_action(name: &str) -> Option<usize> {
    Some(match name {
        "Load" => hk::LOAD,
        "Next" => hk::NEXT,
        "Previous" => hk::PREVIOUS,
        "First" => hk::FIRST,
        "Last" => hk::LAST,
        "Remove" => hk::REMOVE,
        "Clear" => hk::CLEAR,
        "Save" => hk::SAVE,
        "Restart" => hk::RESTART,
        "Pause" => hk::PAUSE,
        "Faster" => hk::FASTER,
        "Slower" => hk::SLOWER,
        "Faster5Percent" => hk::FASTER_5,
        "Slower5Percent" => hk::SLOWER_5,
        "NormalOrFaster" => hk::NORMAL_OR_FASTER,
        "NormalOrSlower" => hk::NORMAL_OR_SLOWER,
        "NormalSpeed" => hk::NORMAL,
        "HalfSpeed" => hk::HALF,
        "DoubleSpeed" => hk::DOUBLE,
        "TrimFront" => hk::TRIM_FRONT,
        "TrimEnd" => hk::TRIM_END,
        "TrimReset" => hk::TRIM_RESET,
        "Reverse" => hk::REVERSE,
        "Backward" => hk::BACKWARD,
        "Forward" => hk::FORWARD,
        "ForwardOrFaster" => hk::FORWARD_OR_FASTER,
        "BackwardOrFaster" => hk::BACKWARD_OR_FASTER,
        "DisableNextScene" => hk::DISABLE_NEXT_SCENE,
        "EnableNextScene" => hk::ENABLE_NEXT_SCENE,
        "Disable" => hk::DISABLE,
        "Enable" => hk::ENABLE,
        "SetNextSceneToCurrent" => hk::NEXT_SCENE_CURRENT,
        "SwitchToNextScene" => hk::NEXT_SCENE,
        "NextFrame" => hk::NEXT_FRAME,
        "PrevFrame" => hk::PREV_FRAME,
        "NextNFrames" => hk::NEXT_N_FRAMES,
        "PrevNFrames" => hk::PREV_N_FRAMES,
        _ => return None,
    })
}

/// La lecture (`struct replay_source`, sans ses liens à la collection).
pub(crate) struct Player {
    pub source_name: String,
    pub source_audio_name: String,
    pub speed_percent: f32,
    pub backward: bool,
    backward_start: bool,
    visibility_action: i64,
    end_action: i64,
    pub next_scene_name: String,
    pub next_scene_disabled: bool,
    pub load_switch_scene_name: String,
    pub start_timestamp: u64,
    previous_frame_timestamp: u64,
    pub pause_timestamp: u64,
    start_delay: i64,
    pub retrieve_delay: i64,
    frame_step_count: i64,
    pub retrieve_timestamp: u64,
    threshold_timestamp: u64,
    pub disabled: bool,
    pub play: bool,
    pub restart: bool,
    pub active: bool,
    pub end: bool,
    stepped: bool,
    pub saving: Saving,
    pub replay_position: i32,
    replay_max: i32,
    pub replays: VecDeque<Replay>,
    pub current: Replay,
    pub video_frame_position: u64,
    audio_frame_position: u64,
    pub sound_trigger: bool,
    pub progress_source_name: String,
    pub text_source_name: String,
    pub text_format: String,
    pub directory: String,
    pub file_format: String,
    pub lossless: bool,
    /// Les filtres sont posés (`filter_loaded`).
    pub filter_loaded: bool,
    // Ce que la lecture demande à l'application.
    /// Image montrée (`obs_source_output_video`) et son numéro.
    pub shown: Option<Frame>,
    pub shown_serial: u64,
    /// Signaux média (`media_play`, `media_ended`…).
    pub events: Vec<MediaEvent>,
    /// Son à jouer : plans et fréquence (`obs_source_output_audio`).
    pub audio_out: Vec<(Arc<Vec<Vec<f32>>>, u32)>,
    /// Scène à afficher (`obs_frontend_set_current_scene`).
    pub switch_scene: Option<String>,
    /// Rognage de la source de progression : horodatage de l'image.
    pub progress: Option<u64>,
    /// Le texte est à réécrire (`replay_update_text`).
    pub text_dirty: bool,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            source_name: String::new(),
            source_audio_name: String::new(),
            speed_percent: 100.0,
            backward: false,
            backward_start: false,
            visibility_action: VISIBILITY_ACTION_CONTINUE,
            end_action: END_ACTION_LOOP,
            next_scene_name: String::new(),
            next_scene_disabled: false,
            load_switch_scene_name: String::new(),
            start_timestamp: 0,
            previous_frame_timestamp: 0,
            pause_timestamp: 0,
            start_delay: 0,
            retrieve_delay: 0,
            frame_step_count: 5,
            retrieve_timestamp: 0,
            threshold_timestamp: 0,
            disabled: false,
            play: false,
            restart: false,
            active: false,
            end: false,
            stepped: false,
            saving: Saving::None,
            replay_position: 0,
            replay_max: 1,
            replays: VecDeque::new(),
            current: Replay::default(),
            video_frame_position: 0,
            audio_frame_position: 0,
            sound_trigger: false,
            progress_source_name: String::new(),
            text_source_name: String::new(),
            text_format: String::new(),
            directory: String::new(),
            file_format: String::new(),
            lossless: false,
            filter_loaded: false,
            shown: None,
            shown_serial: 0,
            events: Vec::new(),
            audio_out: Vec::new(),
            switch_scene: None,
            progress: None,
            text_dirty: false,
        }
    }
}

/// `replay_source_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_int("duration", 5000);
    s.set_default_int("replays", 1);
    s.set_default_int("speed_percent", 100);
    s.set_default_int("visibility_action", VISIBILITY_ACTION_CONTINUE);
    s.set_default_int("start_delay", 0);
    s.set_default_int("frame_step_count", 5);
    s.set_default_int("end_action", END_ACTION_LOOP);
    s.set_default_bool("backward", false);
    s.set_default_string("file_format", "%CCYY-%MM-%DD %hh.%mm.%ss");
    s.set_default_bool("lossless", false);
}

impl Player {
    fn count(&self) -> usize {
        self.replays.len()
    }

    /// `obs_source_output_video` d'une image (ou rien).
    fn output(&mut self, f: Option<Frame>) {
        self.shown = f;
        self.shown_serial += 1;
    }

    /// `replay_update_position`
    pub fn update_position(&mut self, now: u64) {
        self.text_dirty = true;
        let replay_count = self.count() as i32;
        if replay_count == 0 {
            self.current.video = Arc::default();
            self.current.audio = Arc::default();
            self.replay_position = 0;
            self.output(None);
            log::info!("[replay_source] No replay active");
            return;
        }
        if self.replay_position >= replay_count {
            self.replay_position = replay_count - 1;
        } else if self.replay_position < 0 {
            self.replay_position = 0;
        }
        self.current = self.replays[self.replay_position as usize].clone();
        self.video_frame_position = 0;
        self.audio_frame_position = 0;
        self.start_timestamp = now;
        self.backward = self.backward_start;
        if !self.backward && self.current.trim_front != 0 {
            self.start_timestamp =
                self.start_timestamp.wrapping_sub(scaled_u64(self.current.trim_front, self.speed_percent));
        } else if self.backward && self.current.trim_end != 0 {
            self.start_timestamp =
                self.start_timestamp.wrapping_sub(scaled_u64(self.current.trim_end, self.speed_percent));
        }
        self.pause_timestamp = 0;
        if self.backward && self.current.count() > 0 {
            self.video_frame_position = self.current.count() - 1;
        }
        if self.active || self.visibility_action == VISIBILITY_ACTION_CONTINUE {
            if !self.play && !self.stepped {
                self.play = true;
                self.events.push(MediaEvent::Play);
            }
        } else {
            if self.play {
                self.play = false;
                self.events.push(MediaEvent::Pause);
            }
            self.pause_timestamp = now;
        }
    }

    /// `replay_purge_replays`
    fn purge(&mut self, now: u64) {
        if self.count() as i32 > self.replay_max {
            let to_delete = self.count() as i32 - self.replay_max;
            if to_delete > self.replay_position {
                self.replay_position = to_delete;
                self.update_position(now);
            }
            while self.count() as i32 > self.replay_max {
                self.replays.pop_front();
                self.replay_position -= 1;
            }
        }
    }

    /// `replay_reverse`
    fn reverse(&mut self, now: u64) {
        self.backward = !self.backward;
        if self.end {
            self.end = false;
            if self.backward && self.current.count() > 0 {
                self.video_frame_position = self.current.count() - 1;
            } else {
                self.video_frame_position = 0;
            }
        }
        let duration = self.current.span(self.speed_percent);
        let mut play_duration = now.wrapping_sub(self.start_timestamp) as i64;
        if play_duration > duration {
            play_duration = duration;
        }
        self.start_timestamp = now.wrapping_sub(duration as u64).wrapping_add(play_duration as u64);
    }

    /// `replay_reverse_hotkey`
    fn reverse_hotkey(&mut self, now: u64) {
        if self.pause_timestamp != 0 && !self.stepped {
            self.start_timestamp = self.start_timestamp.wrapping_add(now.wrapping_sub(self.pause_timestamp));
            self.pause_timestamp = 0;
        }
        self.reverse(now);
        if !self.play && !self.stepped {
            self.play = true;
            self.events.push(MediaEvent::Play);
        }
    }

    /// Reprise après une pause (`start_timestamp` décalé de la pause).
    fn unpause(&mut self, now: u64) {
        if self.pause_timestamp != 0 {
            self.start_timestamp = self.start_timestamp.wrapping_add(now.wrapping_sub(self.pause_timestamp));
            self.pause_timestamp = 0;
        }
    }

    /// Le sens change sans sauter dans la relecture.
    fn flip_keep_place(&mut self, now: u64) {
        let duration = self.current.span(self.speed_percent);
        let mut play_duration = now.wrapping_sub(self.start_timestamp) as i64;
        if play_duration > duration {
            play_duration = duration;
        }
        self.start_timestamp = now.wrapping_sub(duration as u64).wrapping_add(play_duration as u64);
    }

    /// `replay_forward_hotkey`
    fn forward_hotkey(&mut self, now: u64) {
        self.unpause(now);
        if !self.play {
            self.play = true;
            self.events.push(MediaEvent::Play);
        }
        if self.end {
            self.end = false;
            self.video_frame_position = 0;
            self.start_timestamp = now;
            self.backward = false;
        } else if self.backward {
            self.backward = false;
            self.flip_keep_place(now);
        }
    }

    /// `replay_backward_hotkey`
    fn backward_hotkey(&mut self, now: u64) {
        self.unpause(now);
        if !self.play {
            self.play = true;
            self.events.push(MediaEvent::Play);
        }
        if self.end || self.video_frame_position == 0 {
            self.end = false;
            if self.current.count() > 0 {
                self.video_frame_position = self.current.count() - 1;
            }
            self.start_timestamp = now;
            self.backward = true;
        } else if !self.backward {
            self.backward = true;
            self.flip_keep_place(now);
        }
    }

    /// `replay_source_active`
    pub fn activate(&mut self, now: u64) {
        if self.visibility_action == VISIBILITY_ACTION_PAUSE || self.visibility_action == VISIBILITY_ACTION_CONTINUE {
            if !self.play && !self.end {
                self.play = true;
                self.unpause(now);
                self.events.push(MediaEvent::Play);
            }
        } else if self.visibility_action == VISIBILITY_ACTION_RESTART {
            self.play = true;
            self.restart = true;
            self.events.push(MediaEvent::Restart);
        }
        self.active = true;
    }

    /// `replay_source_deactive`
    pub fn deactivate(&mut self, now: u64) {
        if self.visibility_action == VISIBILITY_ACTION_PAUSE {
            if self.play {
                self.play = false;
                self.pause_timestamp = now;
                self.events.push(MediaEvent::Pause);
            }
        } else if self.visibility_action == VISIBILITY_ACTION_RESTART {
            if self.play {
                self.play = false;
                self.events.push(MediaEvent::Pause);
            }
            self.restart = true;
        }
        self.active = false;
    }

    /// `replay_restart`
    pub fn media_restart(&mut self) {
        self.restart = true;
        self.play = true;
        self.events.push(MediaEvent::Restart);
    }

    /// `replay_stop`
    pub fn media_stop(&mut self) {
        self.play = false;
        self.restart = true;
        self.events.push(MediaEvent::Ended);
    }

    /// `replay_next`
    pub fn media_next(&mut self, now: u64) {
        let n = self.count() as i32;
        if n == 0 {
            return;
        }
        if self.replay_position + 1 >= n {
            self.replay_position = n - 1;
        } else {
            self.replay_position += 1;
        }
        self.update_position(now);
    }

    /// `replay_previous`
    pub fn media_previous(&mut self, now: u64) {
        if self.replay_position <= 0 {
            self.replay_position = 0;
        } else {
            self.replay_position -= 1;
        }
        self.update_position(now);
    }

    /// `replay_play_pause`
    pub fn media_play_pause(&mut self, pause: bool, now: u64) {
        if pause {
            if self.play {
                self.play = false;
                self.pause_timestamp = now;
                self.events.push(MediaEvent::Pause);
            } else {
                self.play = true;
                self.unpause(now);
                self.events.push(MediaEvent::Play);
            }
        } else {
            self.unpause(now);
            self.play = true;
            if self.end || (self.video_frame_position == 0 && self.backward) {
                self.end = false;
                if self.backward {
                    if self.current.count() > 0 {
                        self.video_frame_position = self.current.count() - 1;
                    }
                } else {
                    self.video_frame_position = 0;
                }
                self.start_timestamp = now;
            }
            self.events.push(MediaEvent::Play);
        }
    }

    /// `replay_get_duration` (ms).
    pub fn media_duration(&self) -> i64 {
        ((self.current.duration as f32 / self.speed_percent) as f64 * 100.0 / 1_000_000.0) as i64
    }

    /// `replay_get_time` (ms).
    pub fn media_time(&self, now: u64) -> i64 {
        if !self.replays.is_empty() && self.start_timestamp != 0 {
            let time = if self.pause_timestamp > self.start_timestamp {
                self.pause_timestamp - self.start_timestamp
            } else {
                now.wrapping_sub(self.start_timestamp)
            };
            return (time / 1_000_000) as i64;
        }
        0
    }

    /// `replay_set_time` (ms).
    pub fn media_set_time(&mut self, ms: i64, now: u64) {
        let d = (ms as u64).wrapping_mul(1_000_000);
        if self.pause_timestamp > self.start_timestamp {
            self.start_timestamp = self.pause_timestamp.wrapping_sub(d);
        } else {
            self.start_timestamp = now.wrapping_sub(d);
        }
    }

    /// `replay_get_state`
    pub fn media_state(&self) -> crate::media::MediaState {
        if self.play {
            crate::media::MediaState::Playing
        } else if self.end {
            crate::media::MediaState::Ended
        } else {
            crate::media::MediaState::Paused
        }
    }

    /// `replay_trigger_threshold` : vrai si la relecture doit se charger
    /// maintenant (sinon, après le délai de chargement ou pas du tout).
    pub fn trigger_threshold(&mut self, now: u64) -> bool {
        let mut duration = self.current.duration;
        if self.speed_percent < 100.0 {
            duration = (duration as f64 * 100.0 / f64::from(self.speed_percent)) as u64;
        }
        if self.threshold_timestamp != 0
            && self.threshold_timestamp.wrapping_add(self.retrieve_delay as u64).wrapping_add(duration) > now
        {
            return false;
        }
        self.threshold_timestamp = now;
        log::info!("[replay_source] audio triggered");
        self.load(now)
    }

    /// `replay_hotkey` : vrai si la relecture se charge maintenant ; avec
    /// un délai, elle se chargera au tick où il expire.
    pub fn load(&mut self, now: u64) -> bool {
        if self.retrieve_delay > 0 {
            self.retrieve_timestamp = now.wrapping_add(self.retrieve_delay as u64);
            false
        } else {
            true
        }
    }

    /// `replay_retrieve` après la lecture des tampons : la relecture
    /// rejoint la liste (et devient la courante si c'est la première).
    pub fn add_replay(&mut self, mut r: Replay, now: u64) {
        r.duration = r.last.wrapping_sub(r.first);
        if self.start_delay > 0 {
            let delay = if self.speed_percent == 100.0 {
                -self.start_delay
            } else {
                (self.start_delay as f64 * f64::from(self.speed_percent) / -100.0) as i64
            };
            if self.backward_start {
                r.trim_end = delay;
                r.trim_front = 0;
            } else {
                r.trim_front = delay;
                r.trim_end = 0;
            }
        } else if self.start_delay < 0 && -self.start_delay < r.duration as i64 {
            r.trim_front = -self.start_delay;
        }
        log::info!("[replay_source] replay added of {:.2} seconds", r.duration as f64 / 1_000_000_000.0);
        self.replays.push_back(r);
        if self.replays.len() == 1 {
            self.update_position(now);
        }
        self.purge(now);
        if !self.load_switch_scene_name.is_empty() {
            self.switch_scene = Some(self.load_switch_scene_name.clone());
        }
    }

    /// `find_closest_frame`
    fn find_closest_frame(&self, ts: u64, le: bool) -> u64 {
        let count = self.current.count() as i64;
        if ts < self.current.first {
            return 0;
        } else if ts > self.current.last {
            return (count - 1).max(0) as u64;
        }
        let at = |i: i64| self.current.video[i as usize].ts;
        let (mut i, mut mid, mut j) = (0i64, 0i64, count);
        while i < j {
            mid = (i + j) / 2;
            let m = at(mid);
            if m == ts {
                return mid as u64;
            } else if m > ts {
                if mid > 0 && at(mid - 1) < ts {
                    return if le { mid - 1 } else { mid } as u64;
                }
                j = mid;
            } else {
                if mid < count - 1 && at(mid + 1) > ts {
                    return if le { mid } else { mid + 1 } as u64;
                }
                i = mid + 1;
            }
        }
        let r = if i == mid + 1 {
            if le { mid } else { mid + 1 }
        } else if le {
            mid - 1
        } else {
            mid
        };
        r.clamp(0, (count - 1).max(0)) as u64
    }

    /// `replay_restart_at_begin` : l'image de départ, ou `None` quand
    /// l'attente du début est déjà montrée.
    fn restart_at_begin(&mut self, now: u64) -> Option<Frame> {
        self.video_frame_position = 0;
        self.restart = false;
        self.start_timestamp = now;
        self.pause_timestamp = if self.play { 0 } else { now };
        self.audio_frame_position = 0;
        let duration = self.current.span(self.speed_percent);
        if self.backward {
            self.start_timestamp = self.start_timestamp.wrapping_sub(duration as u64);
        }
        let mut frame = self.current.video[0].clone();
        if self.current.trim_front != 0 {
            self.start_timestamp =
                self.start_timestamp.wrapping_sub(scaled_u64(self.current.trim_front, self.speed_percent));
            if self.current.trim_front < 0 {
                self.previous_frame_timestamp = now;
                self.output(Some(Frame { ts: now, img: frame.img }));
                return None;
            }
            let desired = self.current.first.wrapping_add(self.current.trim_front as u64);
            self.video_frame_position = self.find_closest_frame(desired, false);
            frame = self.current.video[self.video_frame_position as usize].clone();
        }
        Some(frame)
    }

    /// `replay_restart_at_end`
    fn restart_at_end(&mut self, now: u64) -> Option<Frame> {
        self.video_frame_position = self.current.count() - 1;
        let mut frame = self.current.video[self.video_frame_position as usize].clone();
        let duration = self.current.span(self.speed_percent);
        self.start_timestamp = now;
        if !self.backward {
            self.start_timestamp = self.start_timestamp.wrapping_sub(duration as u64);
        }
        self.pause_timestamp = if self.play { 0 } else { now };
        self.restart = false;
        if self.current.trim_end != 0 {
            self.start_timestamp =
                self.start_timestamp.wrapping_sub(scaled_u64(self.current.trim_end, self.speed_percent));
            if self.current.trim_end < 0 {
                self.previous_frame_timestamp = now;
                self.output(Some(Frame { ts: now, img: frame.img }));
                return None;
            }
            let desired = self.current.last.wrapping_sub(self.current.trim_end as u64);
            self.video_frame_position = self.find_closest_frame(desired, true);
            frame = self.current.video[self.video_frame_position as usize].clone();
        }
        Some(frame)
    }

    /// `replay_step_frames`
    pub fn step_frames(&mut self, forward: bool, num_frames: u64, now: u64) {
        if self.current.count() == 0 {
            return;
        }
        let mut next_pos = self.video_frame_position;
        self.stepped = true;
        if self.play {
            self.play = false;
            self.pause_timestamp = now;
            self.events.push(MediaEvent::Pause);
        }
        let count = self.current.count();
        if forward {
            if next_pos + num_frames >= count
                || self.current.ts(next_pos + num_frames) > self.current.last.wrapping_sub(self.current.trim_end as u64)
            {
                let (bs, b) = (self.backward_start, self.backward);
                self.backward_start = false;
                self.end_action(now);
                self.backward_start = bs;
                if b != self.backward {
                    self.reverse(now);
                }
                if self.restart {
                    let _ = self.restart_at_begin(now);
                }
                return;
            }
            next_pos += num_frames;
        } else {
            if self.video_frame_position < num_frames
                || self.current.ts(self.video_frame_position - num_frames)
                    < self.current.first.wrapping_add(self.current.trim_front as u64)
            {
                let (bs, b) = (self.backward_start, self.backward);
                self.backward_start = true;
                self.end_action(now);
                self.backward_start = bs;
                if b != self.backward {
                    self.reverse(now);
                }
                if self.restart {
                    let _ = self.restart_at_end(now);
                }
                return;
            }
            next_pos -= num_frames;
        }
        let next_time = self.current.ts(next_pos) as i64;
        let prev_time = self.current.ts(self.video_frame_position) as i64;
        let mut time_diff = ((next_time - prev_time) as f32 * 100.0 / self.speed_percent) as i64;
        if self.backward {
            time_diff = -time_diff;
        }
        self.start_timestamp = self.start_timestamp.wrapping_sub(time_diff as u64);
        self.video_frame_position = next_pos;
    }

    /// `update_speed`
    pub fn update_speed(&mut self, new_speed: f32) {
        let new_speed = new_speed.clamp(SETTING_SPEED_MIN, SETTING_SPEED_MAX);
        if new_speed == self.speed_percent {
            return;
        }
        if self.current.count() > 0 {
            let peek = self.current.ts(self.video_frame_position);
            let duration = if self.backward {
                self.current.last.wrapping_sub(peek)
            } else {
                peek.wrapping_sub(self.current.first)
            };
            let old = (duration as f64 * 100.0 / f64::from(self.speed_percent)) as u64;
            let new = (duration as f64 * 100.0 / f64::from(new_speed)) as u64;
            self.start_timestamp = self.start_timestamp.wrapping_add(old.wrapping_sub(new));
        }
        self.speed_percent = new_speed;
        self.text_dirty = true;
    }

    /// `replay_trim_front_hotkey`
    fn trim_front(&mut self, now: u64) {
        let timestamp = if self.pause_timestamp == 0 { now } else { self.pause_timestamp };
        let mut duration = timestamp.wrapping_sub(self.start_timestamp) as i64;
        if self.speed_percent != 100.0 {
            duration = (duration as f64 * f64::from(self.speed_percent) / 100.0) as i64;
        }
        if self.backward {
            duration = self.current.last.wrapping_sub(self.current.first) as i64 - duration;
        }
        if (duration as u64).wrapping_add(self.current.first)
            < self.current.last.wrapping_sub(self.current.trim_end as u64)
        {
            self.current.trim_front = duration;
            if let Some(r) = self.replays.get_mut(self.replay_position as usize) {
                r.trim_front = duration;
            }
        }
    }

    /// `replay_trim_end_hotkey`
    fn trim_end(&mut self, now: u64) {
        let timestamp = if self.pause_timestamp == 0 { now } else { self.pause_timestamp };
        if timestamp > self.start_timestamp {
            let mut duration = (timestamp - self.start_timestamp) as i64;
            if self.speed_percent != 100.0 {
                duration = (duration as f64 * f64::from(self.speed_percent) / 100.0) as i64;
            }
            if !self.backward {
                duration = self.current.last.wrapping_sub(self.current.first) as i64 - duration;
            }
            if self.current.first.wrapping_add(self.current.trim_front as u64)
                < self.current.last.wrapping_sub(duration as u64)
            {
                self.current.trim_end = duration;
                if let Some(r) = self.replays.get_mut(self.replay_position as usize) {
                    r.trim_end = duration;
                }
            }
        }
    }

    /// `replay_trim_reset_hotkey`
    fn trim_reset(&mut self) {
        self.current.trim_end = 0;
        self.current.trim_front = if self.start_delay > 0 {
            if self.speed_percent == 100.0 {
                -self.start_delay
            } else {
                (self.start_delay as f64 * f64::from(self.speed_percent) / -100.0) as i64
            }
        } else {
            0
        };
        let (front, end) = (self.current.trim_front, self.current.trim_end);
        if let Some(r) = self.replays.get_mut(self.replay_position as usize) {
            r.trim_end = end;
            r.trim_front = front;
        }
    }

    /// `replay_remove_hotkey`
    fn remove(&mut self, now: u64) {
        let n = self.count() as i32;
        if self.replay_position >= n {
            return;
        }
        self.replays.remove(self.replay_position as usize);
        self.update_position(now);
    }

    /// `replay_clear_hotkey`
    fn clear(&mut self) {
        if self.replays.is_empty() {
            return;
        }
        self.current.video = Arc::default();
        self.current.audio = Arc::default();
        self.replay_position = 0;
        self.end = true;
        self.play = false;
        self.events.push(MediaEvent::Ended);
        self.output(None);
        self.replays.clear();
        self.progress = Some(0);
        self.text_dirty = true;
        self.events.push(MediaEvent::Ended);
    }

    /// Les raccourcis qui ne touchent qu'à la lecture ; ceux qui touchent
    /// à la collection (charger, activer, scènes) sont traités par
    /// l'application avant.
    pub fn hotkey(&mut self, index: usize, now: u64) {
        match index {
            hk::NEXT => self.media_next(now),
            hk::PREVIOUS => self.media_previous(now),
            hk::FIRST => {
                self.replay_position = 0;
                self.update_position(now);
            }
            hk::LAST => {
                let n = self.count() as i32;
                if n > 0 {
                    self.replay_position = n - 1;
                    self.update_position(now);
                }
            }
            hk::REMOVE => self.remove(now),
            hk::CLEAR => self.clear(),
            hk::SAVE => {
                log::info!("[replay_source] Save replay pressed");
                if self.saving == Saving::None {
                    self.saving = Saving::Starting;
                }
            }
            hk::RESTART => self.media_restart(),
            hk::PAUSE => self.media_play_pause(true, now),
            hk::FASTER => self.update_speed(self.speed_percent * 3.0 / 2.0),
            hk::SLOWER => self.update_speed(self.speed_percent * 2.0 / 3.0),
            hk::FASTER_5 => self.update_speed(self.speed_percent + 5.0),
            hk::SLOWER_5 => {
                if self.speed_percent > 5.0 {
                    self.update_speed(self.speed_percent - 5.0);
                }
            }
            hk::NORMAL_OR_FASTER => self.normal_or_faster(),
            hk::NORMAL_OR_SLOWER => {
                if self.speed_percent > 100.0 {
                    self.update_speed(100.0);
                } else {
                    self.update_speed(self.speed_percent * 2.0 / 3.0);
                }
            }
            hk::NORMAL => self.update_speed(100.0),
            hk::HALF => self.update_speed(50.0),
            hk::DOUBLE => self.update_speed(200.0),
            hk::TRIM_FRONT => self.trim_front(now),
            hk::TRIM_END => self.trim_end(now),
            hk::TRIM_RESET => self.trim_reset(),
            hk::REVERSE => self.reverse_hotkey(now),
            hk::FORWARD => self.forward_hotkey(now),
            hk::BACKWARD => self.backward_hotkey(now),
            hk::FORWARD_OR_FASTER => {
                if self.backward {
                    self.forward_hotkey(now);
                } else {
                    self.normal_or_faster();
                }
            }
            hk::BACKWARD_OR_FASTER => {
                if !self.backward {
                    self.backward_hotkey(now);
                } else {
                    self.normal_or_faster();
                }
            }
            hk::DISABLE_NEXT_SCENE => self.next_scene_disabled = true,
            hk::ENABLE_NEXT_SCENE => self.next_scene_disabled = false,
            hk::NEXT_FRAME => self.step_frames(true, 1, now),
            hk::PREV_FRAME => self.step_frames(false, 1, now),
            hk::NEXT_N_FRAMES => self.step_frames(true, self.frame_step_count as u64, now),
            hk::PREV_N_FRAMES => self.step_frames(false, self.frame_step_count as u64, now),
            _ => {}
        }
    }

    /// `replay_normal_or_faster_hotkey`
    fn normal_or_faster(&mut self) {
        if self.speed_percent < 100.0 {
            self.update_speed(100.0);
        } else {
            self.update_speed(self.speed_percent * 3.0 / 2.0);
        }
    }

    /// La partie de `replay_source_update` propre à la lecture ; rend
    /// l'ancien nom des sources vidéo et audio s'il a changé.
    pub fn update(&mut self, s: &Data, now: u64) {
        let mut s = s.clone();
        defaults(&mut s);
        self.source_name = s.get_string("source").to_owned();
        self.source_audio_name = s.get_string("source_audio").to_owned();
        self.next_scene_name = s.get_string("next_scene").to_owned();
        self.load_switch_scene_name = s.get_string("load_switch_scene").to_owned();
        self.visibility_action = s.get_int("visibility_action");
        self.end_action = s.get_int("end_action");
        self.start_delay = s.get_int("start_delay").wrapping_mul(1_000_000);
        self.retrieve_delay = s.get_int("retrieve_delay").wrapping_mul(1_000_000);
        self.frame_step_count = s.get_int("frame_step_count");
        self.replay_max = s.get_int("replays") as i32;
        self.purge(now);
        self.speed_percent = s.get_double("speed_percent") as f32;
        if !(SETTING_SPEED_MIN..=SETTING_SPEED_MAX).contains(&self.speed_percent) {
            self.speed_percent = 100.0;
        }
        self.backward_start = s.get_bool("backward");
        if self.backward != self.backward_start {
            self.reverse_hotkey(now);
        }
        self.sound_trigger = s.get_bool("sound_trigger");
        self.file_format = s.get_string("file_format").to_owned();
        self.progress_source_name = s.get_string("progress_source").to_owned();
        self.text_source_name = s.get_string("text_source").to_owned();
        self.text_format = s.get_string("text").to_owned();
        self.lossless = s.get_bool("lossless");
        self.directory = s.get_string("directory").to_owned();
    }

    /// `replay_source_end_action`
    fn end_action(&mut self, now: u64) {
        let n = self.count() as i32;
        if n == 0 {
            self.play = false;
            self.end = true;
            self.events.push(MediaEvent::Ended);
            return;
        }
        let a = self.end_action;
        let mut finish = false;
        if a == END_ACTION_HIDE
            || a == END_ACTION_PAUSE
            || (a == END_ACTION_HIDE_ALL && n == 1)
            || (a == END_ACTION_PAUSE_ALL && n == 1)
        {
            self.play = false;
            self.end = true;
            finish = true;
            self.events.push(MediaEvent::Ended);
        } else if a == END_ACTION_REVERSE || (a == END_ACTION_REVERSE_ALL && n == 1) {
            self.reverse_hotkey(now);
        } else if a == END_ACTION_LOOP || (a == END_ACTION_LOOP_ALL && n == 1) {
            self.restart = true;
        } else {
            if self.backward {
                if self.replay_position <= 0 {
                    self.replay_position = n - 1;
                    finish = true;
                } else {
                    self.replay_position -= 1;
                    self.update_position(now);
                }
            } else if self.replay_position + 1 >= n {
                self.replay_position = 0;
                finish = true;
            } else {
                self.replay_position += 1;
                self.update_position(now);
            }
            if finish {
                if a == END_ACTION_REVERSE_ALL {
                    self.reverse_hotkey(now);
                    finish = false;
                } else if a == END_ACTION_LOOP_ALL {
                    self.update_position(now);
                    finish = false;
                } else {
                    self.play = false;
                    self.end = true;
                    self.events.push(MediaEvent::Ended);
                }
            }
        }
        if finish && !self.next_scene_name.is_empty() && self.active && !self.next_scene_disabled {
            self.switch_scene = Some(self.next_scene_name.clone());
        }
    }

    /// `replay_output_frame`
    fn output_frame(&mut self, frame: &Frame) {
        let t = frame.ts;
        if t < self.current.first || t > self.current.last {
            return;
        }
        let mut ts = if self.backward { self.current.last - t } else { t - self.current.first };
        if self.speed_percent != 100.0 {
            ts = (ts as f64 * 100.0 / f64::from(self.speed_percent)) as u64;
        }
        ts = ts.wrapping_add(self.start_timestamp);
        if self.previous_frame_timestamp <= ts {
            self.previous_frame_timestamp = ts;
            self.output(Some(frame.clone()));
        }
        self.progress = Some(t);
    }

    /// Paquet de son joué à la vitesse de lecture.
    fn output_audio(&mut self, p: &Packet) {
        let rate = if self.speed_percent != 100.0 {
            (f64::from(self.current.rate as f32 * self.speed_percent) / 100.0) as u32
        } else {
            self.current.rate
        };
        self.audio_out.push((p.planes.clone(), rate));
    }

    /// La lecture de `replay_source_tick` (après l'enregistrement) : rend
    /// vrai si le texte est à réécrire.
    pub fn tick(&mut self, now: u64) -> bool {
        let has_video = self.current.count() > 0;
        if !has_video && self.current.audio.is_empty() {
            if self.play {
                self.play = false;
                self.events.push(MediaEvent::Pause);
            }
        } else if self.disabled {
            self.play = false;
            self.end = true;
            self.events.push(MediaEvent::Ended);
        }
        if !self.play {
            if self.end
                && (self.end_action == END_ACTION_HIDE || self.end_action == END_ACTION_HIDE_ALL)
                && self.shown.is_some()
            {
                self.output(None);
            }
            if self.stepped {
                self.stepped = false;
                if let Some(f) = self.current.video.get(self.video_frame_position as usize).cloned() {
                    self.output(Some(Frame { ts: now, img: f.img }));
                }
                return true;
            }
            return false;
        }
        if self.end {
            self.end = false;
            self.events.push(MediaEvent::Started);
        }
        if has_video {
            let count = self.current.count();
            if self.video_frame_position >= count {
                self.video_frame_position = count - 1;
            }
            let mut frame = self.current.video[self.video_frame_position as usize].clone();
            if self.backward {
                if self.restart {
                    match self.restart_at_end(now) {
                        Some(f) => frame = f,
                        None => return true,
                    }
                }
                let video_duration = now as i64 - self.start_timestamp as i64;
                let mut source_duration = scaled_i64(self.current.last.wrapping_sub(frame.ts), self.speed_percent);
                let mut output = frame.clone();
                while self.play && video_duration >= source_duration {
                    output = frame.clone();
                    if frame.ts <= self.current.first.wrapping_add(self.current.trim_front as u64) {
                        self.end_action(now);
                        break;
                    }
                    if self.video_frame_position == 0 {
                        self.end_action(now);
                        break;
                    }
                    self.video_frame_position -= 1;
                    frame = self.current.video[self.video_frame_position as usize].clone();
                    source_duration = scaled_i64(self.current.last.wrapping_sub(frame.ts), self.speed_percent);
                }
                self.output_frame(&output);
                if self.video_frame_position == 0 {
                    self.end_action(now);
                }
            } else {
                if self.restart {
                    match self.restart_at_begin(now) {
                        Some(f) => frame = f,
                        None => return true,
                    }
                }
                if self.start_timestamp > now {
                    return true;
                }
                let video_duration = now as i64 - self.start_timestamp as i64;
                if self.current.audio_count() > 1 {
                    self.play_audio(video_duration);
                }
                let mut source_duration = scaled_i64(frame.ts.wrapping_sub(self.current.first), self.speed_percent);
                let mut output = frame.clone();
                while self.play && video_duration >= source_duration {
                    output = frame.clone();
                    if frame.ts >= self.current.last.wrapping_sub(self.current.trim_end as u64) {
                        self.end_action(now);
                        break;
                    }
                    self.video_frame_position += 1;
                    if self.video_frame_position >= self.current.count() {
                        self.video_frame_position = self.current.count().saturating_sub(1);
                        self.end_action(now);
                        break;
                    }
                    frame = self.current.video[self.video_frame_position as usize].clone();
                    source_duration = scaled_i64(frame.ts.wrapping_sub(self.current.first), self.speed_percent);
                }
                self.output_frame(&output);
                if self.video_frame_position >= self.current.count().wrapping_sub(1) {
                    self.video_frame_position = self.current.count().wrapping_sub(1);
                    self.end_action(now);
                }
            }
        } else if !self.current.audio.is_empty() {
            self.tick_audio_only(now);
        }
        true
    }

    /// Le son qui accompagne les images (à l'endroit seulement, comme le
    /// module).
    fn play_audio(&mut self, video_duration: i64) {
        let r = self.current.clone();
        let mut peek = r.audio[self.audio_frame_position as usize].clone();
        let frame_duration = (r.last.wrapping_sub(r.first) / r.count()) as i64;
        let mut audio_duration = scaled_i64_signed(peek.ts as i64 - r.first as i64, self.speed_percent);
        while self.play && video_duration + frame_duration > audio_duration {
            if peek.ts > r.first.wrapping_sub(frame_duration as u64)
                && peek.ts < r.last.wrapping_add(frame_duration as u64)
            {
                self.output_audio(&peek);
            }
            self.audio_frame_position += 1;
            if self.audio_frame_position >= r.audio_count() {
                self.audio_frame_position = 0;
                break;
            }
            peek = r.audio[self.audio_frame_position as usize].clone();
            audio_duration = scaled_i64_signed(peek.ts as i64 - r.first as i64, self.speed_percent);
        }
    }

    /// Relecture sans image : le son seul.
    fn tick_audio_only(&mut self, now: u64) {
        let r = self.current.clone();
        let mut peek = r.audio[self.audio_frame_position as usize].clone();
        if r.first == peek.ts {
            self.start_timestamp = now;
            self.pause_timestamp = 0;
            self.restart = false;
        } else if self.restart {
            self.audio_frame_position = 0;
            peek = r.audio[0].clone();
            self.restart = false;
            self.start_timestamp = now;
            self.pause_timestamp = 0;
        }
        if self.start_timestamp == now && r.trim_front != 0 {
            if self.speed_percent == 100.0 {
                self.start_timestamp = self.start_timestamp.wrapping_sub(r.trim_front as u64);
            } else {
                self.start_timestamp = self.start_timestamp.wrapping_sub(scaled_u64(r.trim_front, self.speed_percent));
            }
            if r.trim_front < 0 {
                return;
            }
            while peek.ts < r.first.wrapping_add(r.trim_front as u64) {
                self.audio_frame_position += 1;
                if self.audio_frame_position >= r.audio_count() {
                    self.audio_frame_position = 0;
                    break;
                }
                peek = r.audio[self.audio_frame_position as usize].clone();
            }
        }
        if self.start_timestamp > now {
            return;
        }
        let video_duration = now.wrapping_sub(self.start_timestamp) as i64;
        let mut audio_duration = scaled_i64_signed(peek.ts as i64 - r.first as i64, self.speed_percent);
        while self.play && r.audio_count() > 1 && video_duration >= audio_duration {
            if peek.ts >= r.last.wrapping_sub(r.trim_end as u64) {
                if self.end_action != END_ACTION_LOOP {
                    self.play = false;
                    self.end = true;
                    self.events.push(MediaEvent::Ended);
                } else if r.trim_end != 0 {
                    self.restart = true;
                }
                if !self.next_scene_name.is_empty() && self.active {
                    self.switch_scene = Some(self.next_scene_name.clone());
                }
            }
            self.output_audio(&peek);
            self.audio_frame_position += 1;
            if self.audio_frame_position >= r.audio_count() {
                self.audio_frame_position = 0;
                break;
            }
            peek = r.audio[self.audio_frame_position as usize].clone();
            audio_duration = scaled_i64_signed(peek.ts as i64 - r.first as i64, self.speed_percent);
        }
    }

    /// `replay_update_text` : `%SPEED%`, `%PROGRESS%`, `%COUNT%`,
    /// `%INDEX%`, `%DURATION%`, `%TIME%` et `%FPS%` remplacés.
    pub fn text(&self, now: u64) -> String {
        use crate::move_filter::value_fmt::printf_double;
        let fmt = self.text_format.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(fmt.len());
        let mut pos = 0;
        let has = !self.replays.is_empty();
        while pos < fmt.len() {
            let at = |k: &str| fmt[pos..].starts_with(k.as_bytes());
            let rep: Option<(usize, String)> = if at("%SPEED%") {
                let v = self.speed_percent * if self.backward { -1.0 } else { 1.0 };
                Some((7, format!("{}%", printf_double("%.1f", f64::from(v)))))
            } else if at("%PROGRESS%") {
                let n = self.current.count();
                let s = if n > 0 && self.video_frame_position < n {
                    format!("{}%", printf_double("%.1f", self.video_frame_position as f64 * 100.0 / n as f64))
                } else {
                    String::new()
                };
                Some((10, s))
            } else if at("%COUNT%") {
                Some((7, self.replays.len().to_string()))
            } else if at("%INDEX%") {
                Some((7, if has { (self.replay_position + 1).to_string() } else { "0".into() }))
            } else if at("%DURATION%") {
                let s = if has {
                    printf_double("%.2f", self.current.duration as f64 / 1_000_000_000.0)
                } else {
                    String::new()
                };
                Some((10, s))
            } else if at("%TIME%") {
                let s = if has && self.start_timestamp != 0 {
                    let mut time = if self.pause_timestamp > self.start_timestamp {
                        (self.pause_timestamp - self.start_timestamp) as i64
                    } else {
                        now.wrapping_sub(self.start_timestamp) as i64
                    };
                    if self.speed_percent != 100.0 {
                        time = (time as f32 * self.speed_percent / 100.0) as i64;
                    }
                    printf_double("%.2f", time as f64 / 1_000_000_000.0)
                } else {
                    String::new()
                };
                Some((6, s))
            } else if at("%FPS%") {
                let n = self.current.count();
                let s = if n > 0 && self.current.duration > 0 {
                    ((n.wrapping_mul(1_000_000_000) / self.current.duration) as i32).to_string()
                } else {
                    "0".into()
                };
                Some((5, s))
            } else {
                None
            };
            match rep {
                Some((len, s)) => {
                    out.extend_from_slice(s.as_bytes());
                    pos += len;
                }
                None => {
                    out.push(fmt[pos]);
                    pos += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Largeur rognée à droite de la barre de progression
    /// (`replay_update_progress_crop`).
    pub fn progress_crop(&self, t: u64, width: u32) -> u32 {
        if t != 0 && self.current.last != 0 && self.current.duration != 0 {
            (u128::from(self.current.last.wrapping_sub(t)) * u128::from(width) / u128::from(self.current.duration))
                as u32
        } else {
            width
        }
    }
}

/// `(int64_t)(d * 100.0 / speed)` d'une durée signée.
fn scaled_i64_signed(d: i64, speed: f32) -> i64 {
    (d as f64 * 100.0 / f64::from(speed)) as i64
}

/// La relecture prise dans les tampons des filtres (`replay_retrieve`) :
/// images du filtre vidéo, son du filtre audio (ou du filtre vidéo) ; les
/// tampons sont vidés. `None` sans rien à reprendre.
pub(crate) fn retrieve(vf: Option<&Arc<Mutex<Capture>>>, af: Option<&Arc<Mutex<Capture>>>) -> Option<Replay> {
    let af = af.or(vf);
    let vf = vf.filter(|c| !lock(c).video.is_empty());
    let af = af.filter(|c| !lock(c).audio.is_empty());
    if vf.is_none() && af.is_none() {
        return None;
    }
    let mut r = Replay::default();
    if let Some(vf) = vf {
        let mut c = lock(vf);
        let frames: Vec<Frame> = c.video.drain(..).collect();
        r.first = frames.first().map_or(0, |f| f.ts);
        r.last = frames.last().map_or(0, |f| f.ts);
        r.video = Arc::new(frames);
    }
    match af {
        Some(af) => {
            let mut c = lock(af);
            let audio: Vec<Packet> = c.audio.drain(..).collect();
            if vf.is_none() {
                r.first = audio.first().map_or(0, |p| p.ts);
                r.last = audio.last().map_or(0, |p| p.ts);
            }
            r.rate = c.rate;
            r.channels = c.channels;
            r.audio = Arc::new(audio);
        }
        None => {
            r.rate = 48_000;
            r.channels = 2;
        }
    }
    Some(r)
}

// ------------------------------------------------------------ réglages

/// Ce que les propriétés lisent de la collection.
#[derive(Clone, Default)]
pub(crate) struct PropsCtx {
    /// Sources vidéo puis scènes (`EnumVideoSources`).
    pub video: Vec<String>,
    /// Sources audio (`EnumAudioSources`).
    pub audio: Vec<String>,
    /// Scènes (`EnumScenes`).
    pub scenes: Vec<String>,
    /// Sources de texte (`EnumTextSources`).
    pub texts: Vec<String>,
    /// Sources asynchrones, pour « Capturer les images internes ».
    pub asyncs: Vec<String>,
    /// Toutes les sources, pour « Format du texte ».
    pub all: Vec<String>,
}

fn editable(p: &mut Properties, key: &str, label: &str, items: &[String]) -> Option<()> {
    let l = p.add_list(key, label, ComboType::Editable, ComboFormat::String)?;
    l.list_add_string("", "");
    for n in items {
        l.list_add_string(n, n);
    }
    Some(())
}

/// `replay_source_properties`
pub(crate) fn properties(ctx: &PropsCtx) -> Properties {
    let mut p = Properties::new();
    let _ = editable(&mut p, "source", "Source vidéo", &ctx.video);
    let asyncs = ctx.asyncs.clone();
    if let Some(l) = p.get_mut("source") {
        // `replay_video_source_modified`
        l.set_modified_callback(move |props, _, s| {
            let on = asyncs.iter().any(|n| n == s.get_string("source"));
            if let Some(x) = props.get_mut("internal_frames") {
                x.set_visible(on);
            }
            true
        });
    }
    p.add_bool("internal_frames", "Capturer les images internes");
    let _ = editable(&mut p, "source_audio", "Source audio", &ctx.audio);
    if let Some(x) = p.add_int("duration", "Durée", 1, 200_000, 1000) {
        x.int_set_suffix(Some("ms"));
    }
    if let Some(x) = p.add_int("retrieve_delay", "Délai de chargement", 0, 100_000, 1000) {
        x.int_set_suffix(Some("ms"));
    }
    p.add_int("replays", "Relectures au plus", 1, 10, 1);
    if let Some(l) = p.add_list("visibility_action", "À l'affichage", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Redémarrer", VISIBILITY_ACTION_RESTART);
        l.list_add_int("Pause", VISIBILITY_ACTION_PAUSE);
        l.list_add_int("Continuer", VISIBILITY_ACTION_CONTINUE);
        l.list_add_int("Aucune", VISIBILITY_ACTION_NONE);
    }
    if let Some(x) = p.add_int("start_delay", "Délai de départ", -100_000, 100_000, 1000) {
        x.int_set_suffix(Some("ms"));
    }
    p.add_int("frame_step_count", "Pas de « N » images", 1, 1000, 1);
    if let Some(l) = p.add_list("end_action", "À la fin", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Masquer après une", END_ACTION_HIDE);
        l.list_add_int("Masquer après toutes", END_ACTION_HIDE_ALL);
        l.list_add_int("Pause après une", END_ACTION_PAUSE);
        l.list_add_int("Pause après toutes", END_ACTION_PAUSE_ALL);
        l.list_add_int("Boucler sur une", END_ACTION_LOOP);
        l.list_add_int("Boucler sur toutes", END_ACTION_LOOP_ALL);
        l.list_add_int("Inverser après une", END_ACTION_REVERSE);
        l.list_add_int("Inverser après toutes", END_ACTION_REVERSE_ALL);
    }
    let _ = editable(&mut p, "next_scene", "Scène suivante", &ctx.scenes);
    p.add_float_slider(
        "speed_percent",
        "Vitesse en pourcentage",
        f64::from(SETTING_SPEED_MIN),
        f64::from(SETTING_SPEED_MAX),
        1.0,
    );
    p.add_bool("backward", "À l'envers");
    p.add_path("directory", "Dossier", PathType::Directory, None, None);
    p.add_text("file_format", "Format du nom de fichier", TextType::Default);
    p.add_bool("lossless", "Sans perte");
    let _ = editable(&mut p, "progress_source", "Source de progression (rognée)", &ctx.video_sources_only());
    let _ = editable(&mut p, "text_source", "Source de texte", &ctx.texts);
    let all = ctx.all.clone();
    if let Some(l) = p.get_mut("text_source") {
        // `replay_text_source_modified`
        l.set_modified_callback(move |props, _, s| {
            let on = all.iter().any(|n| n == s.get_string("text_source"));
            if let Some(x) = props.get_mut("text") {
                x.set_visible(on);
            }
            true
        });
    }
    p.add_text("text", "Format du texte", TextType::Multiline);
    if let Some(b) = p.add_bool("sound_trigger", "Charger la relecture au son") {
        // `replay_sound_trigger_modified`
        b.set_modified_callback(|props, _, s| {
            let on = s.get_bool("sound_trigger");
            if let Some(x) = props.get_mut("threshold") {
                x.set_visible(on);
            }
            true
        });
    }
    p.add_float_slider("threshold", "Seuil (dB)", -60.0, 0.0, 0.1);
    let _ = editable(&mut p, "load_switch_scene", "Scène au chargement", &ctx.scenes);
    // Le clic est traité par l'application (`replay_button`).
    p.add_button("replay_button", "Charger la relecture", |_, _| false);
    p
}

impl PropsCtx {
    /// Listes lues dans la collection (`obs_enum_sources`,
    /// `obs_enum_scenes`, drapeaux de chaque type).
    pub(crate) fn of(l: &crate::model::Loaded) -> Self {
        const VIDEO: u32 = 1;
        let inputs: Vec<&obs_scene::Source> = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .filter(|s| !s.is_scene() && !s.is_group())
            .collect();
        let flags = |s: &obs_scene::Source| crate::ws_requests::output_flags(&s.versioned_id);
        let names = |f: &dyn Fn(&obs_scene::Source) -> bool| -> Vec<String> {
            inputs.iter().filter(|s| f(s)).map(|s| s.name.clone()).collect()
        };
        let scenes: Vec<String> = l.scenes.iter().filter(|(s, _)| s.is_scene()).map(|(s, _)| s.name.clone()).collect();
        let mut video = names(&|s| flags(s) & VIDEO != 0);
        video.extend(scenes.iter().cloned());
        Self {
            video,
            audio: names(&|s| flags(s) & FLAG_AUDIO != 0),
            texts: names(&|s| matches!(s.id.as_str(), "text_gdiplus" | "text_ft2_source")),
            asyncs: names(&|s| flags(s) & FLAG_ASYNC != 0),
            all: every(l).map(|s| s.name.clone()).collect(),
            scenes,
        }
    }

    /// `obs_enum_sources(EnumVideoSources)` sans les scènes (source de
    /// progression).
    fn video_sources_only(&self) -> Vec<String> {
        self.video.iter().filter(|n| !self.scenes.contains(n)).cloned().collect()
    }
}

/// `replay_filter_properties` des trois filtres.
pub fn filter_properties(id: &str) -> Properties {
    let mut p = Properties::new();
    if let Some(x) = p.add_int("duration", "Durée", 1, 200_000, 1000) {
        x.int_set_suffix(Some("ms"));
    }
    if id == FILTER_ASYNC_ID {
        p.add_bool("internal_frames", "Capturer les images internes");
    }
    if id != FILTER_ID {
        p.add_float_slider("threshold", "Seuil (dB)", -60.0, 0.0, 0.1);
    }
    p
}

/// Réglages d'un filtre (`update_filter_settings`) : durée, relecture au
/// son et seuil repris de la source ; vrai si quelque chose a changé.
pub fn sync_filter_settings(filter: &mut Data, source: &Data) -> bool {
    let mut src = source.clone();
    defaults(&mut src);
    let mut changed = false;
    if filter.get_int("duration") != src.get_int("duration") {
        filter.set_int("duration", src.get_int("duration"));
        changed = true;
    }
    if filter.get_bool("sound_trigger") != src.get_bool("sound_trigger") {
        filter.set_bool("sound_trigger", src.get_bool("sound_trigger"));
        changed = true;
    }
    if filter.get_double("threshold") != src.get_double("threshold") {
        filter.set_double("threshold", src.get_double("threshold"));
        changed = true;
    }
    changed
}

// ------------------------------------------------------------ application

/// Ce que l'application garde des « Replay Source ».
#[derive(Default)]
pub(crate) struct Replays {
    /// Réglages appliqués (`replay_source_update`), par source.
    applied: HashMap<String, Data>,
    /// Sources actives à l'image précédente (`activate` / `deactivate`).
    active: std::collections::HashSet<String>,
    /// Dernière recherche des filtres orphelins (`replay_filter_check`).
    checked: u64,
    /// Il y avait des sources ou des filtres de relecture.
    any: bool,
    /// Enregistrements en cours : source, fichier, fil d'encodage.
    saves: Vec<SaveThread>,
}

/// Un enregistrement en cours : source, fichier, fil d'encodage.
type SaveThread = (String, String, std::thread::JoinHandle<Result<(), String>>);

/// Identifiant d'un filtre de relecture.
fn filter_kind(id: &str) -> Option<&'static str> {
    match id {
        FILTER_ID => Some(FILTER_ID),
        FILTER_ASYNC_ID => Some(FILTER_ASYNC_ID),
        FILTER_AUDIO_ID => Some(FILTER_AUDIO_ID),
        _ => None,
    }
}

/// Un filtre de relecture posé dans la collection.
struct Placed {
    parent: String,
    uuid: String,
    name: String,
    id: &'static str,
    enabled: bool,
    settings: Data,
}

/// Les sources que `obs_get_source_by_name` trouve : sources, audio
/// globales, scènes et groupes.
fn every(l: &crate::model::Loaded) -> impl Iterator<Item = &obs_scene::Source> {
    l.sources.iter().chain(l.globals.iter().map(|(_, g)| g)).chain(l.scenes.iter().map(|(s, _)| s))
}

fn by_name<'a>(l: &'a crate::model::Loaded, name: &str) -> Option<&'a obs_scene::Source> {
    if name.is_empty() {
        return None;
    }
    every(l).find(|s| s.name == name)
}

fn placed(l: &crate::model::Loaded) -> Vec<Placed> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for s in every(l) {
        for f in &s.filters {
            let Some(id) = filter_kind(&f.id) else { continue };
            if seen.insert(f.uuid.clone()) {
                out.push(Placed {
                    parent: s.uuid.clone(),
                    uuid: f.uuid.clone(),
                    name: f.name.clone(),
                    id,
                    enabled: f.enabled,
                    settings: f.settings.clone(),
                });
            }
        }
    }
    out
}

const FLAG_AUDIO: u32 = 1 << 1;
const FLAG_ASYNC: u32 = 1 << 2;

/// Une relecture enregistrée (`replay_save`) : fichier, encodeurs, canevas.
pub(crate) struct SaveJob {
    pub replay: Replay,
    pub path: String,
    pub lossless: bool,
    pub fps: (u32, u32),
    pub color: obs_platform::encode::ColorSpace,
    pub full_range: bool,
    pub pix_fmt: String,
    /// Images de périphérique 10 bits converties sur le GPU, par rang.
    pub converted: HashMap<usize, Arc<Vec<u8>>>,
}

/// Octets RGBA d'une image gardée (alpha ignoré par l'encodeur).
fn frame_rgba<'a>(img: &'a Img, converted: Option<&'a Arc<Vec<u8>>>) -> Option<&'a [u8]> {
    match img {
        Img::Rgba { data, .. } => Some(data.as_slice()),
        Img::Media { frame, .. } => Some(frame.rgba.as_slice()),
        Img::Dshow(f) if f.extended.is_none() => Some(f.rgba.as_slice()),
        Img::Dshow(_) => converted.map(|c| c.as_slice()),
    }
}

/// Encode la relecture : images échantillonnées à la fréquence du
/// canevas de `trim_front` à `last - trim_end` (le rythme de
/// `video_output_lock_frame`), son coupé au même endroit.
pub(crate) fn save_run(bin_dir: &std::path::Path, job: SaveJob) -> Result<(), String> {
    use obs_platform::encode::{AudioSpec, Spec, VideoSpec, Writer};
    let r = &job.replay;
    let first_img = r.video.first().ok_or("relecture sans image")?;
    let (width, height) = first_img.img.size();
    let (codec, options, format) = if job.lossless {
        ("utvideo".to_owned(), Vec::new(), Some("avi".to_owned()))
    } else {
        let mut x = Data::new();
        x.set_int("crf", 23);
        x.set_bool("use_bufsize", true);
        x.set_string("rate_control", "CRF");
        x.set_string("profile", "high");
        x.set_string("preset", "veryfast");
        let (c, o) = crate::outputs::video_encoder("obs_x264", &x, job.fps)?;
        (c, o, None)
    };
    let channels = r.channels.max(1) as u32;
    let audio = if r.audio.is_empty() {
        Vec::new()
    } else {
        vec![AudioSpec {
            codec: if job.lossless { "pcm_s16le".into() } else { crate::outputs::audio_encoder("ffmpeg_aac")?.into() },
            sample_rate: r.rate,
            channels,
            bitrate: if job.lossless { 0 } else { 128 },
            title: String::new(),
            options: Vec::new(),
        }]
    };
    let spec = Spec {
        url: job.path.clone(),
        format,
        muxer: String::new(),
        video: Some(VideoSpec {
            codec,
            width,
            height,
            fps: job.fps,
            options,
            color: job.color,
            full_range: job.full_range,
            pix_fmt: job.pix_fmt.clone(),
        }),
        audio,
    };
    let mut w = Writer::open(bin_dir, &spec)?;
    let start = r.first.wrapping_add(r.trim_front.max(0) as u64);
    let end = r.last.wrapping_sub(r.trim_end.max(0) as u64);
    let (num, den) = (u64::from(job.fps.0.max(1)), u64::from(job.fps.1.max(1)));
    let mut i = 0usize;
    let mut n: u64 = 0;
    loop {
        let t = start.wrapping_add(n * 1_000_000_000 * den / num);
        if t > end || i >= r.video.len() {
            break;
        }
        while i + 1 < r.video.len() && r.video[i + 1].ts <= t {
            i += 1;
        }
        let f = &r.video[i];
        if let Some(px) = frame_rgba(&f.img, job.converted.get(&i)) {
            let (fw, fh) = f.img.size();
            w.video(px, fw, fh, n as i64)?;
        }
        n += 1;
    }
    if !r.audio.is_empty() && n > 0 {
        let rate = i64::from(r.rate.max(1));
        let total = (n as i64) * rate * den as i64 / num as i64;
        let mut cursor: i64 = 0;
        for p in r.audio.iter() {
            let mut pts = (p.ts as i64 - start as i64) * rate / 1_000_000_000;
            let mut skip = 0i64;
            if pts < cursor {
                skip = cursor - pts;
                pts = cursor;
            }
            if pts >= total {
                break;
            }
            let frames = p.frames as i64;
            if skip >= frames {
                continue;
            }
            let take = (frames - skip).min(total - pts) as usize;
            let skip = skip as usize;
            let planes: Vec<&[f32]> =
                p.planes.iter().map(|c| &c[skip.min(c.len())..(skip + take).min(c.len())]).collect();
            w.audio(0, &planes, pts)?;
            cursor = pts + take as i64;
        }
    }
    w.finish()
}

impl App {
    /// Chaque image : `replay_source_update` des sources changées (filtres
    /// posés, retirés, réglés), `execute_action`, `replay_filter_check`,
    /// tampons des filtres reliés au rendu et au son, relecture au son,
    /// puis `replay_source_tick` de chaque source (chargement différé,
    /// enregistrement, lecture, son, texte, progression, scène suivante).
    pub(crate) fn replay_source_tick(&mut self) {
        self.replay_saves_poll();
        let Ok(l) = &self.loaded else { return };
        let players: Vec<(String, String, Data)> = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .filter(|s| s.id == ID)
            .map(|s| (s.uuid.clone(), s.name.clone(), s.settings.clone()))
            .collect();
        let has_filters = every(l).any(|s| s.filters.iter().any(|f| filter_kind(&f.id).is_some()));
        let now = crate::audio::now_ns();
        if players.is_empty() && !has_filters {
            if std::mem::take(&mut self.replay_sources.any) {
                set_taps(HashMap::new());
                self.replay_sources.applied.clear();
                self.replay_sources.active.clear();
                if let Some(v) = self.video.as_mut() {
                    v.replay_sync(&Default::default());
                    v.replay_retain(&Default::default());
                }
            }
            return;
        }
        if !std::mem::replace(&mut self.replay_sources.any, true) {
            self.replay_sources.checked = now;
        }
        let keep: std::collections::HashSet<String> = players.iter().map(|p| p.0.clone()).collect();
        if let Some(v) = self.video.as_mut() {
            v.replay_retain(&keep);
            for (uuid, _, _) in &players {
                v.replays.entry(uuid.clone()).or_default();
            }
        }
        self.replay_sources.applied.retain(|k, _| keep.contains(k));
        self.replay_sources.active.retain(|k| keep.contains(k));

        // `execute_action` : l'action est jouée puis effacée des réglages.
        for (uuid, _, s) in &players {
            let act = s.get_string("execute_action").to_owned();
            if act.is_empty() {
                continue;
            }
            if let Some(doc) = self.doc.as_mut()
                && doc.edit_source_quiet(uuid, |src| src.settings.erase("execute_action"))
            {
                self.refresh();
            }
            if let Some(i) = execute_action(&act) {
                self.replay_source_hotkey(uuid, i);
            }
        }

        // `replay_source_update` aux changements, et à chaque image tant
        // que le filtre n'est pas posé alors que la source existe.
        for (uuid, name, s) in &players {
            let mut s = s.clone();
            s.erase("execute_action");
            let Ok(l) = &self.loaded else { return };
            let retry = self.video.as_ref().and_then(|v| v.replays.get(uuid)).is_some_and(|p| {
                !p.filter_loaded && (by_name(l, &p.source_name).is_some() || by_name(l, &p.source_audio_name).is_some())
            });
            if retry || self.replay_sources.applied.get(uuid) != Some(&s) {
                self.replay_update(uuid, name, &s, now);
            }
        }

        // `replay_filter_check` : un filtre dont aucune source ne porte le
        // nom part.
        if now.wrapping_sub(self.replay_sources.checked) >= 3_000_000_000 {
            self.replay_sources.checked = now;
            let Ok(l) = &self.loaded else { return };
            let orphans: Vec<(String, String)> =
                placed(l).into_iter().filter(|f| by_name(l, &f.name).is_none()).map(|f| (f.parent, f.uuid)).collect();
            let mut changed = false;
            if let Some(doc) = self.doc.as_mut() {
                for (parent, filter) in &orphans {
                    changed |= doc.remove_filters_quiet(parent, |f| f.uuid == *filter);
                }
            }
            if changed {
                self.refresh();
            }
        }

        // Tampons des filtres : réglages, relecture au son, branchement.
        let Ok(l) = &self.loaded else { return };
        let list = placed(l);
        let triggers: std::collections::HashSet<&str> = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .filter(|s| s.id == ID && s.settings.get_bool("sound_trigger"))
            .map(|s| s.name.as_str())
            .collect();
        let mut taps: HashMap<String, Vec<Tap>> = HashMap::new();
        let mut gpu = std::collections::HashSet::new();
        let mut fired: Vec<String> = Vec::new();
        for f in &list {
            let cap = capture(&f.uuid);
            {
                let mut c = lock(&cap);
                c.update(f.id, &f.settings);
                c.sound_trigger = triggers.contains(f.name.as_str());
                if std::mem::take(&mut c.triggered) {
                    fired.push(f.name.clone());
                }
            }
            if f.id == FILTER_ID {
                gpu.insert(f.uuid.clone());
            }
            taps.entry(f.parent.clone()).or_default().push(Tap {
                filter: f.uuid.clone(),
                id: f.id,
                enabled: f.enabled,
                cap,
            });
        }
        set_taps(taps);
        if let Some(v) = self.video.as_mut() {
            v.replay_sync(&gpu);
            let late = v.replay_poll();
            if !late.is_empty() {
                let mut parents: Vec<String> =
                    list.iter().filter(|f| late.contains(&f.uuid)).map(|f| f.parent.clone()).collect();
                parents.dedup();
                v.replay_force(l, &parents);
            }
        }

        // `replay_trigger_threshold` : le son a dépassé le seuil.
        for name in fired {
            let Some((uuid, _, _)) = players.iter().find(|p| p.1 == name) else { continue };
            let go = self
                .video
                .as_mut()
                .and_then(|v| v.replays.get_mut(uuid))
                .is_some_and(|p| p.sound_trigger && p.trigger_threshold(now));
            if go {
                self.replay_retrieve(uuid, now);
            }
        }

        let (active, _) = self.active_sets();
        for (uuid, _, _) in &players {
            let on = active.contains(uuid);
            if on != self.replay_sources.active.contains(uuid) {
                if let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) {
                    if on {
                        p.activate(now);
                    } else {
                        p.deactivate(now);
                    }
                }
                if on {
                    self.replay_sources.active.insert(uuid.clone());
                } else {
                    self.replay_sources.active.remove(uuid);
                }
            }
            self.replay_source_step(uuid, now);
        }
    }

    /// `replay_source_tick` d'une source.
    fn replay_source_step(&mut self, uuid: &str, now: u64) {
        let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
        if p.retrieve_timestamp != 0 && p.retrieve_timestamp < now {
            p.retrieve_timestamp = 0;
            self.replay_retrieve(uuid, now);
        }
        let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
        if p.filter_loaded {
            if p.saving == Saving::Starting {
                self.replay_save(uuid);
            }
            let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
            if p.tick(now) {
                p.text_dirty = true;
            }
        }
        self.replay_source_outputs(uuid, now);
    }

    /// Ce que la lecture a produit : son, texte, barre de progression,
    /// scène à afficher.
    fn replay_source_outputs(&mut self, uuid: &str, now: u64) {
        let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
        let audio = std::mem::take(&mut p.audio_out);
        let switch = p.switch_scene.take();
        let progress = p.progress.take();
        let text = std::mem::take(&mut p.text_dirty).then(|| (p.text_source_name.clone(), p.text(now)));
        let progress_name = p.progress_source_name.clone();
        if !audio.is_empty()
            && let Some(f) = crate::audio::feed(uuid)
        {
            for (planes, rate) in audio {
                f.push(planes.as_ref().clone(), rate);
            }
        }
        let Ok(l) = &self.loaded else { return };
        // `replay_update_progress_crop` : rognage à droite de chaque
        // élément de la source de progression, dans toutes les scènes.
        let crop = progress.and_then(|t| {
            let src = by_name(l, &progress_name)?;
            let v = self.video.as_ref()?;
            let w = v.base_size(&src.uuid)?.0;
            (w != 0).then(|| (src.uuid.clone(), v.replays.get(uuid).map_or(w, |p| p.progress_crop(t, w))))
        });
        let items: Vec<(String, i64, u32)> = crop.map_or_else(Vec::new, |(target, right)| {
            l.scenes
                .iter()
                .flat_map(|(s, scene)| {
                    scene.items.iter().filter(|i| i.source_uuid == target).map(|i| (s.name.clone(), i.id, right))
                })
                .collect()
        });
        // `replay_update_text`
        let text = text.and_then(|(name, t)| {
            let src = by_name(l, &name)?;
            (src.settings.get_string("text") != t).then(|| (src.uuid.clone(), t))
        });
        let mut changed = false;
        if let Some(doc) = self.doc.as_mut() {
            if let Some((target, t)) = text {
                changed |= doc.edit_source_quiet(&target, |s| s.settings.set_string("text", &t));
            }
            for (scene, id, right) in items {
                changed |= doc.edit_item_quiet(&scene, id, |i| {
                    i.crop.left = 0;
                    i.crop.right = right;
                });
            }
        }
        if changed {
            self.refresh();
        }
        if let Some(scene) = switch {
            self.replay_switch_scene(&scene);
        }
    }

    /// `obs_frontend_set_current_scene` d'une scène nommée.
    fn replay_switch_scene(&mut self, scene: &str) {
        if self.loaded.as_ref().is_ok_and(|l| l.scene(scene).is_some()) {
            self.ws_call("SetCurrentProgramScene", serde_json::json!({ "sceneName": scene }));
        }
    }

    /// `replay_source_update` : la lecture relit ses réglages ; les
    /// filtres sont retirés de l'ancienne source (ou quand la source est
    /// désactivée), posés ou réglés sur la nouvelle.
    fn replay_update(&mut self, uuid: &str, name: &str, s: &Data, now: u64) {
        let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
        let first = !self.replay_sources.applied.contains_key(uuid);
        self.replay_sources.applied.insert(uuid.to_owned(), s.clone());
        let (old_v, old_a) = (p.source_name.clone(), p.source_audio_name.clone());
        p.update(s, now);
        p.text_dirty = true;
        let (new_v, new_a, disabled) = (p.source_name.clone(), p.source_audio_name.clone(), p.disabled);
        let Ok(l) = &self.loaded else { return };
        let mut removes: Vec<(String, [&str; 2])> = Vec::new();
        if !first
            && (old_v != new_v || disabled)
            && let Some(src) = by_name(l, &old_v)
        {
            removes.push((src.uuid.clone(), [FILTER_ASYNC_ID, FILTER_ID]));
        }
        if !first
            && (old_a != new_a || disabled)
            && let Some(src) = by_name(l, &old_a)
        {
            removes.push((src.uuid.clone(), [FILTER_AUDIO_ID, FILTER_AUDIO_ID]));
        }
        // (source, filtre à régler ou type à poser)
        let mut ops: Vec<(String, Result<String, &'static str>)> = Vec::new();
        let mut loaded = false;
        if !disabled {
            if new_v != name
                && let Some(src) = by_name(l, &new_v)
            {
                let found =
                    src.filters.iter().find(|f| (f.id == FILTER_ASYNC_ID || f.id == FILTER_ID) && f.name == name);
                match found {
                    Some(f) => ops.push((src.uuid.clone(), Ok(f.uuid.clone()))),
                    None => {
                        let flags = crate::ws_requests::output_flags(&src.versioned_id);
                        let id = if flags & FLAG_ASYNC != 0 { FILTER_ASYNC_ID } else { FILTER_ID };
                        log::info!("[replay_source: '{name}'] created filter for '{new_v}'");
                        ops.push((src.uuid.clone(), Err(id)));
                    }
                }
                loaded = true;
            }
            if new_a != name
                && let Some(src) = by_name(l, &new_a)
            {
                // `EnumAudioVideoFilter` : le filtre vidéo de la même source
                // prend aussi le son.
                let pending = ops.iter().any(|(u, _)| *u == src.uuid);
                let found = src.filters.iter().find(|f| filter_kind(&f.id).is_some() && f.name == name);
                match found {
                    Some(f) => {
                        if !pending {
                            ops.push((src.uuid.clone(), Ok(f.uuid.clone())));
                        }
                        loaded = true;
                    }
                    None if pending => loaded = true,
                    None => {
                        let flags = crate::ws_requests::output_flags(&src.versioned_id);
                        if flags & FLAG_AUDIO != 0 {
                            log::info!("[replay_source: '{name}'] created audio filter for '{new_a}'");
                            ops.push((src.uuid.clone(), Err(FILTER_AUDIO_ID)));
                            loaded = true;
                        }
                    }
                }
            }
        }
        if loaded && let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) {
            p.filter_loaded = true;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        let mut changed = false;
        for (parent, ids) in &removes {
            changed |= doc.remove_filters_quiet(parent, |f| ids.contains(&f.id.as_str()) && f.name == name);
        }
        for (parent, op) in ops {
            match op {
                Ok(filter) => {
                    changed |= doc.edit_filter_quiet(&parent, &filter, |d| {
                        sync_filter_settings(d, s);
                    });
                }
                Err(id) => {
                    // `obs_source_create_private(id, nom, settings)` : les
                    // réglages de la source, durée et seuil écrits.
                    let mut fs = s.clone();
                    sync_filter_settings(&mut fs, s);
                    changed |= doc.add_filter_quiet(&parent, id, name, fs).is_some();
                }
            }
        }
        if changed {
            self.refresh();
        }
    }

    /// `replay_retrieve` : la relecture est prise dans les tampons du
    /// filtre vidéo (`source`) et du filtre audio (`source_audio`).
    fn replay_retrieve(&mut self, uuid: &str, now: u64) {
        let Ok(l) = &self.loaded else { return };
        let Some(name) = l.source(uuid).map(|s| s.name.clone()) else { return };
        let Some(p) = self.video.as_ref().and_then(|v| v.replays.get(uuid)) else { return };
        let find = |source: &str, ids: &[&str]| {
            let src = by_name(l, source)?;
            let f = src.filters.iter().find(|f| ids.contains(&f.id.as_str()) && f.name == name)?;
            find_capture(&f.uuid)
        };
        let vf = find(&p.source_name, &[FILTER_ASYNC_ID, FILTER_ID]);
        let af = find(&p.source_audio_name, &[FILTER_AUDIO_ID, FILTER_ASYNC_ID, FILTER_ID]);
        let Some(r) = retrieve(vf.as_ref(), af.as_ref()) else { return };
        let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
        p.add_replay(r, now);
        p.text_dirty = true;
    }

    /// Bouton « Charger la relecture » (`replay_button`).
    pub(crate) fn replay_source_button(&mut self, uuid: &str) {
        self.replay_retrieve(uuid, crate::audio::now_ns());
        self.replay_source_outputs(uuid, crate::audio::now_ns());
    }

    /// Raccourci (ou `execute_action`) d'une « Replay Source ».
    pub(crate) fn replay_source_hotkey(&mut self, uuid: &str, index: usize) {
        let now = crate::audio::now_ns();
        let current = self.scene.clone();
        let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
        match index {
            // `replay_hotkey`
            hk::LOAD => {
                log::info!("[replay_source] Load replay pressed");
                if p.load(now) {
                    self.replay_retrieve(uuid, now);
                }
            }
            // `replay_disable_hotkey` / `replay_enable_hotkey` :
            // `obs_source_update(source, NULL)`.
            hk::DISABLE | hk::ENABLE => {
                let off = index == hk::DISABLE;
                if p.disabled == off {
                    return;
                }
                p.disabled = off;
                let Ok(l) = &self.loaded else { return };
                let Some(src) = l.source(uuid) else { return };
                let (name, mut s) = (src.name.clone(), src.settings.clone());
                s.erase("execute_action");
                self.replay_update(uuid, &name, &s, now);
            }
            // `replay_next_scene_current_hotkey`
            hk::NEXT_SCENE_CURRENT => p.next_scene_name = current,
            // `replay_next_scene_hotkey`
            hk::NEXT_SCENE => {
                let next = p.next_scene_name.clone();
                if !next.is_empty() && next != current {
                    self.replay_switch_scene(&next);
                }
            }
            _ => {
                p.hotkey(index, now);
                p.text_dirty = true;
            }
        }
        self.replay_source_outputs(uuid, now);
    }

    /// `replay_save` : la relecture courante part dans un fil d'encodage
    /// (x264 et AAC en FLV, ou UT Video et PCM en AVI sans perte).
    fn replay_save(&mut self, uuid: &str) {
        let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) else { return };
        p.saving = Saving::None;
        if p.current.count() == 0 {
            return;
        }
        let replay = p.current.clone();
        let (lossless, dir, fmt) = (p.lossless, p.directory.clone(), p.file_format.clone());
        let name = self.loaded.as_ref().ok().and_then(|l| l.source(uuid)).map(|s| s.name.clone()).unwrap_or_default();
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        // Le canevas du profil (`obs_get_video`), ou ses valeurs par défaut.
        let config = self
            .profile_ini()
            .and_then(|ini| obs_config::Config::open(&ini, obs_config::OpenType::Existing).ok())
            .unwrap_or_else(|| obs_config::Config::parse(""));
        let canvas = crate::outputs::Canvas::load(&config, fps).ok();
        let Some(canvas) = canvas else {
            log::warn!("[replay_source: '{name}'] error output start: profil illisible");
            return;
        };
        let Some(bin) = crate::outputs::bin_dir() else {
            log::warn!("[replay_source: '{name}'] error output start: FFmpeg introuvable");
            return;
        };
        let file = crate::rec_names::generate(
            if lossless { "avi" } else { "flv" },
            true,
            &fmt,
            &chrono::Local::now(),
            &obs_platform::system::time_zone_name(),
            &canvas.names(),
        );
        let mut path = dir.replace('\\', "/");
        if !path.ends_with('/') {
            path.push('/');
        }
        path.push_str(&file);
        // Images 10 bits d'un périphérique : converties sur le GPU avant
        // l'encodage (le fil n'a que des octets RGBA).
        let mut converted = HashMap::new();
        if let Some(v) = self.video.as_mut() {
            for (i, f) in replay.video.iter().enumerate() {
                if let Img::Dshow(d) = &f.img
                    && d.extended.is_some()
                {
                    converted.insert(i, Arc::new(v.replay_hdr_rgba(d)));
                }
            }
        }
        log::info!("[replay_source: '{name}'] start saving '{file}'");
        let job = SaveJob {
            replay,
            path: path.clone(),
            lossless,
            fps: canvas.fps,
            color: canvas.color,
            full_range: canvas.full_range,
            pix_fmt: canvas.pix_fmt.to_owned(),
            converted,
        };
        match std::thread::Builder::new().name("replay-save".into()).spawn(move || save_run(&bin, job)) {
            Ok(h) => {
                if let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(uuid)) {
                    p.saving = Saving::Writing;
                }
                self.replay_sources.saves.push((uuid.to_owned(), path, h));
            }
            Err(e) => log::warn!("[replay_source: '{name}'] error output start: {e}"),
        }
    }

    /// Enregistrements terminés : la source peut en lancer un autre.
    fn replay_saves_poll(&mut self) {
        let saves = &mut self.replay_sources.saves;
        if saves.iter().all(|(_, _, h)| !h.is_finished()) {
            return;
        }
        let (done, rest): (Vec<_>, Vec<_>) = std::mem::take(saves).into_iter().partition(|(_, _, h)| h.is_finished());
        *saves = rest;
        for (uuid, path, h) in done {
            match h.join() {
                Ok(Ok(())) => log::info!("[replay_source] saved '{path}'"),
                Ok(Err(e)) => log::warn!("[replay_source] error output: {e}"),
                Err(_) => log::warn!("[replay_source] error output: fil arrêté"),
            }
            if let Some(p) = self.video.as_mut().and_then(|v| v.replays.get_mut(&uuid)) {
                p.saving = Saving::None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(n: u8) -> Img {
        Img::Rgba { width: 1, height: 1, data: Arc::new(vec![n, 0, 0, 255]) }
    }

    fn val(f: &Frame) -> u8 {
        match &f.img {
            Img::Rgba { data, .. } => data[0],
            _ => 255,
        }
    }

    const MS: u64 = 1_000_000;

    /// Relecture de `n` images espacées de 100 ms, la première à 1 s.
    fn replay(n: u64) -> Replay {
        let video: Vec<Frame> = (0..n).map(|i| Frame { ts: 1000 * MS + i * 100 * MS, img: img(i as u8) }).collect();
        Replay {
            first: video[0].ts,
            last: video[n as usize - 1].ts,
            video: Arc::new(video),
            rate: 48_000,
            channels: 2,
            ..Default::default()
        }
    }

    fn player(settings: &str) -> Player {
        let mut p = Player::default();
        p.update(&Data::from_json(settings).unwrap(), 1);
        p
    }

    /// Tampons : durée tenue, recalage des horodatages, seuil du son.
    #[test]
    fn tampons_des_filtres() {
        let mut c = Capture::default();
        c.set_duration(250);
        for i in 0..6u64 {
            c.push_rendered(i * 100 * MS, img(i as u8));
        }
        // Gardées : celles de moins de 250 ms d'écart avec la dernière.
        assert_eq!(c.video.iter().map(val).collect::<Vec<_>>(), vec![3, 4, 5]);
        // Durée plus courte : les images partent.
        c.set_duration(100);
        assert!(c.video.is_empty());

        // Images d'un périphérique : horloge propre recalée sur la nôtre
        // (premier écart pris, puis l'espacement du périphérique).
        let mut a = Capture::default();
        a.set_duration(10_000);
        let os = 50_000 * MS;
        a.push_async(10 * MS, img(1), os);
        a.push_async(43 * MS, img(2), os + 30 * MS);
        assert_eq!(a.video[0].ts, os);
        assert_eq!(a.video[1].ts, os + 33 * MS);
        // Pas plus récente que la dernière : ignorée.
        a.push_async(43 * MS, img(3), os + 40 * MS);
        assert_eq!(a.video.len(), 2);

        // Son : -20 dB de seuil, 0,05 ne le passe pas, 0,2 si.
        let mut s = Capture { sound_trigger: true, ..Default::default() };
        s.update(FILTER_AUDIO_ID, &Data::from_json(r#"{"duration":1000,"threshold":-20.0}"#).unwrap());
        assert!((s.threshold - 0.1).abs() < 1e-6);
        let quiet = [0.05f32; 4];
        s.push_audio(&[&quiet, &quiet], 4, 48_000, 5 * MS, 5 * MS);
        assert!(!s.triggered);
        let loud = [0.2f32; 4];
        s.push_audio(&[&quiet, &loud], 4, 48_000, 6 * MS, 6 * MS);
        assert!(s.triggered);
        assert_eq!((s.rate, s.channels, s.audio.len()), (48_000, 2, 2));
        // Le filtre vidéo rendu ne lit pas le seuil : zéro, comme le module.
        let mut v = Capture::default();
        v.update(FILTER_ID, &Data::from_json(r#"{"duration":1000,"threshold":-20.0}"#).unwrap());
        assert_eq!(v.threshold, 0.0);
        // Son plus vieux que durée + 2 s : retiré.
        s.push_audio(&[&quiet], 4, 48_000, 3200 * MS, 3200 * MS);
        assert_eq!(s.audio.len(), 1);
    }

    /// Reprise des tampons : images et son, tampons vidés.
    #[test]
    fn reprise_des_tampons() {
        let v = Arc::new(Mutex::new(Capture { duration: 10_000 * MS, ..Default::default() }));
        let a = Arc::new(Mutex::new(Capture { duration: 10_000 * MS, ..Default::default() }));
        assert!(retrieve(Some(&v), Some(&a)).is_none());
        for i in 0..3u64 {
            lock(&v).push_rendered(1000 * MS + i * 40 * MS, img(i as u8));
        }
        let pl = [0.5f32; 8];
        lock(&a).push_audio(&[&pl, &pl], 8, 44_100, 1010 * MS, 1010 * MS);
        let r = retrieve(Some(&v), Some(&a)).unwrap();
        assert_eq!((r.first, r.last, r.video.len(), r.audio.len()), (1000 * MS, 1080 * MS, 3, 1));
        assert_eq!((r.rate, r.channels), (44_100, 2));
        assert!(lock(&v).video.is_empty() && lock(&a).audio.is_empty());
        // Son seul : bornes prises du son ; sans son : stéréo 48 kHz.
        lock(&a).push_audio(&[&pl], 8, 48_000, 2000 * MS, 2000 * MS);
        let r = retrieve(None, Some(&a)).unwrap();
        assert_eq!((r.first, r.last, r.video.len()), (2000 * MS, 2000 * MS, 0));
        lock(&v).push_rendered(5, img(0));
        let r = retrieve(Some(&v), None).unwrap();
        assert_eq!((r.rate, r.channels), (48_000, 2));
    }

    /// Lecture à l'endroit, à demi-vitesse, puis la boucle.
    #[test]
    fn lecture_vitesse_et_boucle() {
        let mut p = player(r#"{"speed_percent":50.0}"#);
        p.active = true;
        let t0 = 10_000 * MS;
        p.add_replay(replay(5), t0);
        assert!(p.play && p.events.contains(&MediaEvent::Play));
        p.tick(t0);
        assert_eq!(val(p.shown.as_ref().unwrap()), 0);
        assert_eq!(p.video_frame_position, 1);
        // À demi-vitesse, 100 ms de relecture durent 200 ms ; entre deux
        // échéances, l'image suivante part déjà (source sans tampon : elle
        // s'affiche aussitôt, comme le module).
        p.tick(t0 + 150 * MS);
        assert_eq!(val(p.shown.as_ref().unwrap()), 1);
        p.tick(t0 + 210 * MS);
        assert_eq!((val(p.shown.as_ref().unwrap()), p.video_frame_position), (1, 2));
        // Rendue à l'avant-dernière, la lecture déclenche l'action de fin
        // (boucle par défaut) : la dernière n'est pas montrée.
        p.tick(t0 + 610 * MS);
        assert_eq!(val(p.shown.as_ref().unwrap()), 3);
        assert!(p.restart);
        p.tick(t0 + 700 * MS);
        assert_eq!(val(p.shown.as_ref().unwrap()), 0);
        assert_eq!(p.start_timestamp, t0 + 700 * MS);
        // Durée et temps de la lecture (ms) pour les commandes média.
        assert_eq!(p.media_duration(), 800);
        assert_eq!(p.media_time(t0 + 1000 * MS), 300);
    }

    /// À l'envers, masquer à la fin, puis « En avant » repart du début.
    #[test]
    fn envers_et_fin() {
        let mut p = player(&format!(r#"{{"backward":true,"end_action":{END_ACTION_HIDE}}}"#));
        p.active = true;
        let t0 = 20_000 * MS;
        p.add_replay(replay(4), t0);
        assert!(p.backward);
        p.tick(t0);
        assert_eq!(val(p.shown.as_ref().unwrap()), 3);
        // Arrivée à la première : fin (masquer), sans montrer la première.
        p.tick(t0 + 210 * MS);
        assert_eq!(val(p.shown.as_ref().unwrap()), 1);
        assert!(p.end && !p.play && p.events.contains(&MediaEvent::Ended));
        p.tick(t0 + 320 * MS);
        assert!(p.shown.is_none());
        p.hotkey(hk::FORWARD, t0 + 400 * MS);
        assert!(p.play && !p.backward && !p.end);
        p.tick(t0 + 400 * MS);
        assert_eq!(val(p.shown.as_ref().unwrap()), 0);
    }

    /// Vitesse : bornes, 3/2, normale ou plus vite ; le départ est recalé
    /// pour rester sur la même image.
    #[test]
    fn vitesse_et_depart() {
        let mut p = player("{}");
        p.active = true;
        let t0 = 5_000 * MS;
        p.add_replay(replay(10), t0);
        p.tick(t0 + 450 * MS);
        assert_eq!(p.video_frame_position, 5);
        let before = p.start_timestamp;
        p.hotkey(hk::HALF, t0 + 450 * MS);
        assert_eq!(p.speed_percent, 50.0);
        // Image 5 à 500 ms : 1000 ms à demi-vitesse, départ reculé de 500 ms.
        assert_eq!(p.start_timestamp, before - 500 * MS);
        p.hotkey(hk::NORMAL_OR_FASTER, t0);
        assert_eq!(p.speed_percent, 100.0);
        p.hotkey(hk::NORMAL_OR_FASTER, t0);
        assert_eq!(p.speed_percent, 150.0);
        for _ in 0..10 {
            p.hotkey(hk::FASTER, t0);
        }
        assert_eq!(p.speed_percent, 400.0);
        p.hotkey(hk::SLOWER_5, t0);
        assert_eq!(p.speed_percent, 395.0);
        assert_eq!(p.text_with("%SPEED%", t0), "395.0%");
    }

    impl Player {
        fn text_with(&mut self, fmt: &str, now: u64) -> String {
            self.text_format = fmt.into();
            self.text(now)
        }
    }

    /// Pas à pas : pause, image suivante, retour à la fin au bord.
    #[test]
    fn pas_a_pas() {
        let mut p = player(r#"{"frame_step_count":2}"#);
        p.active = true;
        let t0 = 7_000 * MS;
        p.add_replay(replay(6), t0);
        p.tick(t0);
        // La lecture est déjà sur la suivante (1) : un pas mène à 2.
        p.hotkey(hk::NEXT_FRAME, t0 + 10 * MS);
        assert!(!p.play && p.video_frame_position == 2);
        assert!(p.tick(t0 + 20 * MS));
        assert_eq!(val(p.shown.as_ref().unwrap()), 2);
        p.hotkey(hk::NEXT_N_FRAMES, t0 + 30 * MS);
        assert_eq!(p.video_frame_position, 4);
        p.hotkey(hk::PREV_FRAME, t0 + 40 * MS);
        assert_eq!(p.video_frame_position, 3);
        // Au-delà de la fin : l'action de fin (boucle), retour au début.
        p.hotkey(hk::NEXT_N_FRAMES, t0 + 50 * MS);
        p.hotkey(hk::NEXT_N_FRAMES, t0 + 60 * MS);
        assert_eq!(p.video_frame_position, 0);
    }

    /// Plusieurs relectures : la plus vieille part au-delà du maximum ;
    /// suivante, précédente, retirer, vider ; texte du compteur.
    #[test]
    fn liste_des_relectures() {
        let mut p = player(r#"{"replays":2,"text":"%INDEX%/%COUNT% %DURATION%s %FPS% ips"}"#);
        p.active = true;
        let t = 1_000 * MS;
        p.add_replay(replay(3), t);
        p.add_replay(replay(5), t);
        assert_eq!(p.text(t), "1/2 0.20s 15 ips");
        p.hotkey(hk::NEXT, t);
        assert_eq!(p.text(t), "2/2 0.40s 12 ips");
        p.add_replay(replay(7), t);
        // Trois pour deux places : la première part, la position suit.
        assert_eq!(p.replays.len(), 2);
        assert_eq!(p.replay_position, 0);
        assert_eq!(p.current.video.len(), 5);
        p.hotkey(hk::LAST, t);
        assert_eq!(p.current.video.len(), 7);
        p.hotkey(hk::REMOVE, t);
        assert_eq!((p.replays.len(), p.current.video.len()), (1, 5));
        p.hotkey(hk::CLEAR, t);
        assert!(p.replays.is_empty() && p.shown.is_none() && p.end);
        assert_eq!(p.text(t), "0/0 s 0 ips");
    }

    /// Délai de départ : rien avant le départ ; découpe du début et de la
    /// fin, puis annulation.
    #[test]
    fn delai_et_decoupe() {
        let mut p = player(r#"{"start_delay":300}"#);
        p.active = true;
        let t0 = 3_000 * MS;
        p.add_replay(replay(10), t0);
        assert_eq!(p.current.trim_front, -300 * MS as i64);
        // Départ reporté de 300 ms : rien pendant l'attente.
        p.tick(t0);
        p.tick(t0 + 250 * MS);
        assert!(p.shown.is_none());
        p.tick(t0 + 410 * MS);
        assert_eq!(val(p.shown.as_ref().unwrap()), 1);
        p.hotkey(hk::TRIM_RESET, t0);
        assert_eq!(p.replays[0].trim_front, -300 * MS as i64);
        // Couper le début à la position actuelle.
        let mut q = player("{}");
        q.active = true;
        q.add_replay(replay(10), t0);
        q.tick(t0 + 400 * MS);
        q.hotkey(hk::TRIM_FRONT, t0 + 400 * MS);
        assert_eq!(q.current.trim_front, 400 * MS as i64);
        q.hotkey(hk::TRIM_END, t0 + 700 * MS);
        assert_eq!(q.current.trim_end, 200 * MS as i64);
        assert_eq!(q.replays[0].trim_end, 200 * MS as i64);
        q.hotkey(hk::TRIM_RESET, t0);
        assert_eq!((q.current.trim_front, q.current.trim_end), (0, 0));
    }

    /// Image la plus proche (`find_closest_frame`).
    #[test]
    fn image_la_plus_proche() {
        let p = Player { current: replay(5), ..Default::default() };
        let at = |i: u64| 1000 * MS + i * 100 * MS;
        assert_eq!(p.find_closest_frame(at(2), true), 2);
        assert_eq!(p.find_closest_frame(at(2) + 1, true), 2);
        assert_eq!(p.find_closest_frame(at(2) + 1, false), 3);
        assert_eq!(p.find_closest_frame(0, false), 0);
        assert_eq!(p.find_closest_frame(u64::MAX, false), 4);
    }

    /// Réglages : valeurs par défaut, vitesse hors bornes, actions.
    #[test]
    fn reglages_et_actions() {
        let p = player(r#"{"speed_percent":1000.0}"#);
        assert_eq!(p.speed_percent, 100.0);
        assert_eq!(p.end_action, END_ACTION_LOOP);
        assert_eq!(p.frame_step_count, 5);
        assert_eq!(execute_action("Load"), Some(hk::LOAD));
        assert_eq!(execute_action("SwitchToNextScene"), Some(hk::NEXT_SCENE));
        assert_eq!(execute_action("rien"), None);
        let mut f = Data::new();
        let src = Data::from_json(r#"{"duration":3000,"sound_trigger":true,"threshold":-12.5}"#).unwrap();
        assert!(sync_filter_settings(&mut f, &src));
        assert!(!sync_filter_settings(&mut f, &src));
        assert_eq!((f.get_int("duration"), f.get_double("threshold")), (3000, -12.5));
        let ctx = PropsCtx {
            video: vec!["Cam".into(), "Scène".into()],
            scenes: vec!["Scène".into()],
            asyncs: vec!["Cam".into()],
            all: vec!["Cam".into(), "Texte".into()],
            ..Default::default()
        };
        let mut props = properties(&ctx);
        let mut s = Data::from_json(r#"{"source":"Scène","text_source":"","sound_trigger":false}"#).unwrap();
        props.apply_settings(&mut s);
        assert!(!props.get("internal_frames").unwrap().visible());
        assert!(!props.get("text").unwrap().visible());
        assert!(!props.get("threshold").unwrap().visible());
        let mut s = Data::from_json(r#"{"source":"Cam","text_source":"Texte","sound_trigger":true}"#).unwrap();
        props.apply_settings(&mut s);
        assert!(props.get("internal_frames").unwrap().visible());
        assert!(props.get("text").unwrap().visible());
        assert!(props.get("threshold").unwrap().visible());
        assert_eq!(HOTKEYS.len(), 37);
    }
}
