//! Source « Média » (`obs-ffmpeg-source.c`) et son lecteur
//! (`shared/media-playback` : `media.c`, `decode.c`) : un fil par média
//! décode vidéo et son, les cadence sur leurs horodatages, boucle, se met
//! en pause, cherche, s'arrête ; la source suit ses réglages, son
//! activation, ses raccourcis et ses états (`obs_media_state`).

use obs_data::Data;
use obs_platform::encode::{MediaFrame, MediaReader};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// `enum obs_media_state` (états que prend une source média).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MediaState {
    #[default]
    None,
    Playing,
    Paused,
    Stopped,
    Ended,
}

impl MediaState {
    /// Nom d'obs-websocket (`OBS_MEDIA_STATE_*`).
    pub(crate) fn ws(self) -> &'static str {
        match self {
            Self::None => "OBS_MEDIA_STATE_NONE",
            Self::Playing => "OBS_MEDIA_STATE_PLAYING",
            Self::Paused => "OBS_MEDIA_STATE_PAUSED",
            Self::Stopped => "OBS_MEDIA_STATE_STOPPED",
            Self::Ended => "OBS_MEDIA_STATE_ENDED",
        }
    }
}

/// Signaux média d'une source (`media_started`, `media_ended`,
/// `media_play`…), relayés par obs-websocket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaEvent {
    Started,
    Ended,
    Play,
    Pause,
    Restart,
    Stopped,
    Next,
    Previous,
}

impl MediaEvent {
    /// `media_play`… : `ObsMediaInputAction` d'obs-websocket ; `None`
    /// pour `media_started` et `media_ended`.
    pub(crate) fn action(self) -> Option<&'static str> {
        Some(match self {
            Self::Started | Self::Ended => return None,
            Self::Play => "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY",
            Self::Pause => "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE",
            Self::Restart => "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART",
            Self::Stopped => "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP",
            Self::Next => "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_NEXT",
            Self::Previous => "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PREVIOUS",
        })
    }
}

/// Action média (`obs_source_media_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaAction {
    PlayPause(bool),
    Restart,
    Stop,
    Next,
    Previous,
}

/// Image décodée en RGBA (`obs_source_frame`).
pub(crate) struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Image asynchrone de la source (`async_frames`, `async_preload_frame`).
#[derive(Default)]
pub(crate) struct Screen {
    /// Image affichée ; `None` : rien (`obs_source_output_video(NULL)`).
    pub cur: Option<Arc<VideoFrame>>,
    /// Image préchargée (`obs_source_preload_video`).
    preload: Option<Arc<VideoFrame>>,
    /// Compteur des changements d'image.
    pub serial: u64,
}

impl Screen {
    fn output(&mut self, f: Option<Arc<VideoFrame>>) {
        self.cur = f;
        self.serial += 1;
    }
}

/// Partagé entre la source et le fil de son lecteur.
#[derive(Default)]
struct Shared {
    screen: Screen,
    state: MediaState,
    events: Vec<MediaEvent>,
    looping: bool,
    clear_on_end: bool,
    close_when_inactive: bool,
    is_local: bool,
    destroy_media: bool,
    reconnecting: bool,
    /// `is_track_matte` : l'image reste à la fin (le cache la lit).
    is_track_matte: bool,
    name: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `media_stopped` : fin du média, arrêt ou échec du lecteur.
fn media_stopped(shared: &Mutex<Shared>) {
    let mut s = lock(shared);
    if s.clear_on_end && !s.is_track_matte {
        s.screen.output(None);
    }
    if s.close_when_inactive || !s.is_local {
        s.destroy_media = true;
    }
    if s.state != MediaState::Stopped {
        s.state = MediaState::Ended;
        s.events.push(MediaEvent::Ended);
    }
}

/// `av_rescale_rnd(a, b, c, AV_ROUND_NEAR_INF)`.
fn rescale(a: i64, b: i64, c: i64) -> i64 {
    if c <= 0 {
        return 0;
    }
    let p = i128::from(a) * i128::from(b);
    let half = i128::from(c) / 2;
    let r = if p >= 0 { (p + half) / i128::from(c) } else { -((-p + half) / i128::from(c)) };
    r as i64
}

// ------------------------------------------------------------ le lecteur

/// Commandes du lecteur, sous son verrou (`mp_media_t`).
#[derive(Default)]
struct Ctl {
    active: bool,
    pause: bool,
    reset: bool,
    kill: bool,
    seek: bool,
    seek_pos: i64,
    reset_ts: bool,
    looping: bool,
    stopping: bool,
    reconnecting: bool,
    /// `preload_frame` : la source redemande l'image d'attente.
    preload_frame: bool,
    /// Sémaphore (`os_sem_post` / `os_sem_wait`).
    sem: u32,
}

/// Ce que le fil publie pour la source.
#[derive(Default)]
struct Info {
    has_video: bool,
    duration_us: i64,
    /// `mp_media_get_frames`.
    nb_frames: i64,
    /// `mp_media_get_base_pts`, en nanosecondes.
    base_pts: i64,
    /// Étiquettes du fichier (source VLC : `get_metadata`).
    tags: Vec<(String, String)>,
}

/// Réglages d'ouverture (`struct mp_media_info`).
#[derive(Clone)]
struct Open {
    bin: PathBuf,
    path: String,
    format: String,
    options: String,
    speed: i32,
    is_local: bool,
    /// `force_range` : 0 celle du fichier, 1 limitée, 2 complète.
    range: i64,
    uuid: String,
    /// `request_preload` (stinger) : l'image d'attente n'est donnée qu'à
    /// la demande (`mp_media_preload_frame`).
    request_preload: bool,
    /// `full_decode` d'un fichier local : tout le média décodé en mémoire
    /// à l'ouverture (`is_cached`, `mp_cache`).
    full_decode: bool,
    /// Piste audio choisie (source VLC : `:audio-track`).
    audio_track: Option<usize>,
    /// Piste de sous-titres affichée (source VLC : `:sub-track`).
    subtitle_track: Option<usize>,
}

/// Un média en lecture (`media_playback_t`) : son fil vit avec lui.
pub(crate) struct Player {
    ctl: Arc<(Mutex<Ctl>, Condvar)>,
    /// `interrupt_callback` : `kill || stopping`, lu par FFmpeg pendant
    /// qu'il attend un flux réseau.
    abort: Arc<AtomicBool>,
    info: Arc<Mutex<Info>>,
    speed: i32,
    request_preload: bool,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Player {
    fn create(o: Open, reconnecting: bool, shared: Arc<Mutex<Shared>>) -> Option<Self> {
        let ctl = Arc::new((Mutex::new(Ctl { reconnecting, ..Ctl::default() }), Condvar::new()));
        let info = Arc::new(Mutex::new(Info::default()));
        let speed = o.speed;
        let request_preload = o.request_preload;
        let abort = Arc::new(AtomicBool::new(false));
        let (c, i, ab) = (ctl.clone(), info.clone(), abort.clone());
        let thread = std::thread::Builder::new()
            .name("mp_media_thread".into())
            .spawn(move || {
                let ok = Engine::run(o, &c, &i, &shared, &ab);
                if !ok {
                    media_stopped(&shared);
                }
            })
            .map_err(|e| log::warn!("MP: Could not create media thread: {e}"))
            .ok()?;
        Some(Self { ctl, abort, info, speed, request_preload, thread: Some(thread) })
    }

    fn with(&self, f: impl FnOnce(&mut Ctl)) {
        let (m, cv) = &*self.ctl;
        let mut c = lock(m);
        f(&mut c);
        c.sem += 1;
        cv.notify_all();
    }

    /// `mp_media_play`.
    fn play(&self, looping: bool, reconnecting: bool) {
        self.with(|c| {
            if c.active {
                c.reset = true;
            }
            c.looping = looping;
            c.active = true;
            c.reconnecting = reconnecting;
        });
    }

    /// `mp_media_play_pause`.
    fn play_pause(&self, pause: bool) {
        self.with(|c| {
            if c.active {
                c.pause = pause;
                c.reset_ts = !pause;
            }
        });
    }

    /// `mp_media_stop`.
    fn stop(&self) {
        self.with(|c| {
            if c.active {
                c.reset = true;
                c.active = false;
                c.stopping = true;
                self.abort.store(true, Ordering::Relaxed);
            }
        });
    }

    /// `mp_media_seek` : position en millisecondes.
    fn seek(&self, ms: i64) {
        self.with(|c| {
            if c.active {
                c.seek = true;
                c.seek_pos = ms * 1000;
            }
        });
    }

    /// `mp_media_preload_frame` : l'image d'attente redonnée à la source.
    fn preload_frame(&self) {
        if self.request_preload {
            self.with(|c| c.preload_frame = true);
        }
    }

    /// `mp_media_get_frames`.
    fn nb_frames(&self) -> i64 {
        lock(&self.info).nb_frames
    }

    /// `mp_media_set_looping`.
    fn set_looping(&self, looping: bool) {
        lock(&self.ctl.0).looping = looping;
    }

    fn has_video(&self) -> bool {
        lock(&self.info).has_video
    }

    /// `mp_media_get_duration`, en microsecondes.
    fn duration_us(&self) -> i64 {
        lock(&self.info).duration_us
    }

    /// `mp_media_get_current_time`, en millisecondes.
    fn current_time(&self) -> i64 {
        lock(&self.info).base_pts * i64::from(self.speed) / 100_000_000
    }
}

impl Drop for Player {
    /// `mp_media_free` : arrêt, puis `mp_kill_thread`.
    fn drop(&mut self) {
        self.stop();
        self.abort.store(true, Ordering::Relaxed);
        self.with(|c| c.kill = true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Un flux décodé (`struct mp_decode`).
#[derive(Default)]
struct Dec {
    ready: bool,
    eof: bool,
    frame_pts: i64,
    next_pts: i64,
    last_duration: i64,
    video: Option<Arc<VideoFrame>>,
    key: bool,
    audio: Option<(u32, Vec<Vec<f32>>)>,
}

impl Dec {
    /// `mp_decode_flush`.
    fn flush(&mut self) {
        self.eof = false;
        self.frame_pts = 0;
        self.ready = false;
        self.next_pts = 0;
    }
}

/// Image ou bloc décodé, prêt à jouer.
#[derive(Clone)]
enum Frame {
    Video { frame: Arc<VideoFrame>, pts: Option<i64>, duration: i64, key: bool },
    Audio { rate: u32, planes: Vec<Vec<f32>>, pts: Option<i64>, duration: i64 },
}

impl From<MediaFrame> for Frame {
    fn from(f: MediaFrame) -> Self {
        match f {
            MediaFrame::Video { width, height, rgba, pts, duration, key } => {
                Frame::Video { frame: Arc::new(VideoFrame { width, height, rgba }), pts, duration, key }
            }
            MediaFrame::Audio { rate, planes, pts, duration } => Frame::Audio { rate, planes, pts, duration },
        }
    }
}

impl Frame {
    fn pts(&self) -> Option<i64> {
        match self {
            Frame::Video { pts, .. } | Frame::Audio { pts, .. } => *pts,
        }
    }
}

/// Média décodé en entier à l'ouverture (`mp_cache`, « Précharger la
/// vidéo en RAM ») : la lecture puise dans la mémoire.
struct Cache {
    frames: [Vec<Frame>; 2],
    pos: [usize; 2],
    duration_us: i64,
}

impl Cache {
    /// `mp_cache_init` : tout le fichier décodé.
    fn fill(r: &mut MediaReader) -> Self {
        let mut frames: [Vec<Frame>; 2] = Default::default();
        for (i, video) in [(0, true), (1, false)] {
            if r.has(video) {
                while let Some(f) = r.next(video) {
                    frames[i].push(f.into());
                }
            }
        }
        Self { frames, pos: [0, 0], duration_us: r.duration_us() }
    }

    fn next(&mut self, video: bool) -> Option<Frame> {
        let i = usize::from(!video);
        let f = self.frames[i].get(self.pos[i])?.clone();
        self.pos[i] += 1;
        Some(f)
    }

    /// `seek_to` du cache : première image (et premier bloc) dont
    /// l'horodatage atteint `pos`, sinon la dernière.
    fn seek(&mut self, pos_us: i64) {
        if pos_us > self.duration_us {
            log::warn!("MP: Invalid seek position");
            return;
        }
        let pos_ns = pos_us.saturating_mul(1000);
        for i in 0..2 {
            let list = &self.frames[i];
            self.pos[i] =
                list.iter().position(|f| f.pts().is_some_and(|p| p >= pos_ns)).unwrap_or(list.len().saturating_sub(1));
        }
    }
}

/// Écart d'horodatage au-delà duquel une image passe tout de suite
/// (`MAX_TS_VAR`).
const MAX_TS_VAR: i64 = 2_000_000_000;

/// L'état du fil (`mp_media_t` côté fil).
struct Engine<'a> {
    r: MediaReader,
    /// Média décodé en mémoire (`full_decode`).
    cache: Option<Cache>,
    /// Dernière image donnée à la source (`obsframe`), oubliée dès qu'une
    /// autre se décode.
    obsframe: Option<Arc<VideoFrame>>,
    /// Sous-titres affichés sur l'image (piste choisie).
    subs: Option<crate::subtitles::Overlay>,
    has_video: bool,
    has_audio: bool,
    v: Dec,
    a: Dec,
    base_ts: i64,
    start_ts: i64,
    play_sys_ts: i64,
    next_pts_ns: i64,
    next_ns: i64,
    seek_next_ts: bool,
    got_first_keyframe: bool,
    o: Open,
    epoch: Instant,
    ctl: &'a (Mutex<Ctl>, Condvar),
    info: &'a Mutex<Info>,
    shared: &'a Mutex<Shared>,
    abort: &'a AtomicBool,
}

impl Engine<'_> {
    /// `mp_media_thread` : faux si le média n'a pas pu s'ouvrir ou se
    /// préparer (la source reçoit alors `stop_cb`).
    fn run(
        o: Open,
        ctl: &(Mutex<Ctl>, Condvar),
        info: &Mutex<Info>,
        shared: &Mutex<Shared>,
        abort: &Arc<AtomicBool>,
    ) -> bool {
        // `init_avformat` : rappel d'interruption pour un flux réseau.
        let interrupt = (!o.is_local).then(|| abort.clone());
        let mut r = match MediaReader::open_tracks(
            &o.bin,
            &o.path,
            &o.format,
            &o.options,
            interrupt,
            obs_platform::encode::Tracks { audio: o.audio_track, subtitle: o.subtitle_track },
        ) {
            Ok(r) => r,
            Err(e) => {
                if !lock(&ctl.0).reconnecting {
                    log::warn!("MP: Failed to open media: '{}' ({e})", o.path);
                }
                return false;
            }
        };
        lock(&ctl.0).reconnecting = false;
        r.force_range(match o.range {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        });
        {
            let mut i = lock(info);
            i.has_video = r.has(true);
            i.duration_us = r.duration_us();
            i.nb_frames = if r.has(true) { r.nb_frames() } else { 0 };
            i.tags = r.tags();
        }
        // `is_cached` : fichier local et « Précharger la vidéo en RAM ».
        let cache = (o.full_decode && o.is_local).then(|| Cache::fill(&mut r));
        // Piste au-delà de celles du fichier : un fichier de sous-titres posé
        // à côté (`film.srt`, `film.fr.ass`…), comme VLC les trouve.
        let mut subs = o.subtitle_track.map(|_| crate::subtitles::Overlay::default());
        if let (Some(n), Some(s)) = (o.subtitle_track, subs.as_mut()) {
            let inside = r.subtitle_tracks();
            if n >= inside
                && let Some(f) = crate::subtitles::external_files(&o.path).get(n - inside)
            {
                s.preload(crate::subtitles::read_file(f), r.start_us() * 1000);
            }
        }
        let mut m = Engine {
            has_video: r.has(true),
            has_audio: r.has(false),
            r,
            cache,
            obsframe: None,
            subs,
            v: Dec::default(),
            a: Dec::default(),
            base_ts: 0,
            start_ts: 0,
            play_sys_ts: 0,
            next_pts_ns: 0,
            next_ns: 0,
            seek_next_ts: false,
            got_first_keyframe: false,
            o,
            epoch: Instant::now(),
            ctl,
            info,
            shared,
            abort,
        };
        if !m.reset() {
            return false;
        }
        loop {
            let (is_active, pause) = {
                let c = lock(&ctl.0);
                (c.active, c.pause)
            };
            let mut timeout = false;
            if !is_active || pause {
                m.wait();
                if pause {
                    m.reset_ts();
                }
            } else {
                timeout = m.sleep();
            }
            let (reset, kill, pause, seek, seek_pos, reset_time, preload_frame) = {
                let mut c = lock(&ctl.0);
                let v = (c.reset, c.kill, c.pause, c.seek, c.seek_pos, c.reset_ts, c.preload_frame);
                c.reset = false;
                c.kill = false;
                c.preload_frame = false;
                c.seek = false;
                c.reset_ts = false;
                v
            };
            if kill {
                break;
            }
            if reset {
                m.reset();
                continue;
            }
            if seek {
                m.seek_next_ts = true;
                m.seek_to(seek_pos);
                m.publish();
                continue;
            }
            if reset_time {
                m.reset_ts();
                continue;
            }
            if pause {
                continue;
            }
            // Image d'attente redemandée (stinger) : celle qui attend.
            if preload_frame
                && !is_active
                && let Some(f) = m.obsframe.clone()
            {
                m.preload_cb(f);
            }
            if is_active && !timeout {
                if m.has_video {
                    m.next_video(false);
                }
                if m.has_audio {
                    m.next_audio();
                }
                m.prepare_frames();
                m.publish();
                if m.eof() {
                    continue;
                }
                m.calc_next_ns();
            }
        }
        true
    }

    fn now(&self) -> i64 {
        self.epoch.elapsed().as_nanos() as i64 + 1
    }

    /// `os_sem_wait`.
    fn wait(&self) {
        let (m, cv) = self.ctl;
        let mut c = lock(m);
        while c.sem == 0 {
            c = cv.wait(c).unwrap_or_else(|e| e.into_inner());
        }
        c.sem -= 1;
    }

    fn publish(&self) {
        lock(self.info).base_pts = self.base_pts();
    }

    /// `mp_decode_next` : image ou bloc suivant du flux, horodaté.
    fn decode_next(&mut self, video: bool) {
        let f = match self.cache.as_mut() {
            Some(c) => c.next(video),
            None => self.r.next(video).map(Frame::from),
        };
        // Sous-titres de la piste choisie posés sur l'image.
        let f = match (f, &mut self.subs) {
            (Some(Frame::Video { frame, pts: Some(p), duration, key }), Some(s)) => {
                Some(Frame::Video { frame: s.apply(frame, p, self.r.take_subtitles()), pts: Some(p), duration, key })
            }
            (f, _) => f,
        };
        let speed = i64::from(self.o.speed);
        let d = if video { &mut self.v } else { &mut self.a };
        let Some(f) = f else {
            d.eof = true;
            return;
        };
        let last_pts = d.frame_pts;
        let (pts, duration) = match f {
            Frame::Video { frame, pts, duration, key } => {
                d.video = Some(frame);
                d.key = key;
                (pts, duration)
            }
            Frame::Audio { rate, planes, pts, duration } => {
                let n = planes.first().map_or(0, Vec::len) as i64;
                d.audio = Some((rate, planes));
                // `get_estimated_duration` du son.
                let est = rescale(n, 1_000_000_000, i64::from(rate));
                (pts, if duration > 0 { duration } else { est })
            }
        };
        d.frame_pts = pts.unwrap_or(d.next_pts);
        let mut duration = if duration > 0 {
            duration
        } else if last_pts != 0 {
            d.frame_pts - last_pts
        } else {
            d.last_duration
        };
        if speed != 100 {
            d.frame_pts = rescale(d.frame_pts, 100, speed);
            duration = rescale(duration, 100, speed);
        }
        d.last_duration = duration;
        d.next_pts = d.frame_pts + duration;
        d.ready = true;
    }

    /// `mp_media_prepare_frames`.
    fn prepare_frames(&mut self) -> bool {
        while !(self.ready_to_start()) {
            // Un stinger interrompu peut redemander son image pendant
            // qu'une autre se décode : elle n'est plus valable.
            self.obsframe = None;
            if self.has_video && !self.v.ready && !self.v.eof {
                self.decode_next(true);
            }
            if self.has_audio && !self.a.ready && !self.a.eof {
                self.decode_next(false);
            }
        }
        true
    }

    /// `mp_media_ready_to_start`.
    fn ready_to_start(&self) -> bool {
        !(self.has_audio && !self.a.eof && !self.a.ready) && !(self.has_video && !self.v.eof && !self.v.ready)
    }

    /// `mp_media_get_next_min_pts`.
    fn next_min_pts(&self) -> i64 {
        let mut min = i64::MAX;
        if self.has_video && self.v.ready {
            min = min.min(self.v.frame_pts);
        }
        if self.has_audio && self.a.ready {
            min = min.min(self.a.frame_pts);
        }
        min
    }

    /// `mp_media_get_base_pts`.
    fn base_pts(&self) -> i64 {
        let mut base = 0;
        if self.has_video && self.v.next_pts > base {
            base = self.v.next_pts;
        }
        if self.has_audio && self.a.next_pts > base {
            base = self.a.next_pts;
        }
        base
    }

    /// `mp_media_can_play_frame`.
    fn can_play(&self, d: &Dec) -> bool {
        d.ready && (d.frame_pts <= self.next_pts_ns || d.frame_pts - self.next_pts_ns > MAX_TS_VAR)
    }

    /// `mp_media_next_audio`.
    fn next_audio(&mut self) {
        if !self.can_play(&self.a) {
            return;
        }
        self.a.ready = false;
        let Some((rate, planes)) = self.a.audio.take() else { return };
        // `samples_per_sec = f->sample_rate * m->speed / 100`.
        let rate = (i64::from(rate) * i64::from(self.o.speed) / 100).max(1) as u32;
        if let Some(feed) = crate::audio::feed(&self.o.uuid) {
            feed.push(planes, rate);
        }
        self.reconnected();
    }

    /// `mp_media_next_video` : `preload` montre l'image prête sans la
    /// consommer (image d'attente, image après une recherche en pause).
    fn next_video(&mut self, preload: bool) {
        if !preload {
            if !self.can_play(&self.v) {
                return;
            }
            self.v.ready = false;
        } else if !self.v.ready {
            return;
        }
        let Some(frame) = self.v.video.clone() else { return };
        if frame.width == 0 || frame.height == 0 {
            log::error!(
                "MP: media frame width or height are zero ('{}': {}x{})",
                self.o.path,
                frame.width,
                frame.height
            );
            return;
        }
        self.obsframe = Some(frame.clone());
        if !self.o.is_local && !self.got_first_keyframe {
            if !self.v.key {
                return;
            }
            self.got_first_keyframe = true;
        }
        if !preload {
            // `get_frame` ; « Replay Filter Async » avec « Capturer les
            // images internes » prend chaque image du lecteur.
            crate::replay_source::tap_media(&self.o.uuid, &frame, true);
            lock(self.shared).screen.output(Some(frame));
        } else if self.seek_next_ts {
            // `seek_frame` : `obs_source_set_video_frame`.
            lock(self.shared).screen.output(Some(frame));
        } else if !self.o.request_preload {
            self.preload_cb(frame);
        }
    }

    /// `preload_frame` de la source (`obs_source_preload_video`).
    fn preload_cb(&self, frame: Arc<VideoFrame>) {
        let mut s = lock(self.shared);
        if s.close_when_inactive {
            return;
        }
        if s.clear_on_end || s.looping {
            s.screen.preload = Some(frame);
        }
        drop(s);
        self.reconnected();
    }

    /// « Reconnected. » au premier son ou à la première image reçus après
    /// une coupure d'un flux réseau.
    fn reconnected(&self) {
        if self.o.is_local {
            return;
        }
        let mut s = lock(self.shared);
        if std::mem::take(&mut s.reconnecting) {
            log::info!("[Media Source '{}']: Reconnected.", s.name);
        }
    }

    /// `mp_media_calc_next_ns`.
    fn calc_next_ns(&mut self) {
        let min_next_ns = self.next_min_pts();
        let mut delta = min_next_ns - self.next_pts_ns;
        if self.seek_next_ts {
            delta = 0;
            self.seek_next_ts = false;
        } else if !(0..=3_000_000_000).contains(&delta) {
            delta = 0;
        }
        self.next_ns += delta;
        self.next_pts_ns = min_next_ns;
    }

    /// `seek_to` : position en microsecondes.
    fn seek_to(&mut self, pos: i64) {
        if self.o.is_local {
            match self.cache.as_mut() {
                Some(c) => c.seek(pos),
                None => self.r.seek(pos),
            }
        }
        if self.has_video && self.o.is_local {
            self.v.flush();
            let pause = lock(&self.ctl.0).pause;
            if self.seek_next_ts && pause && self.prepare_frames() {
                self.next_video(true);
            }
        }
        if self.has_audio && self.o.is_local {
            self.a.flush();
        }
    }

    /// `mp_media_reset`.
    fn reset(&mut self) -> bool {
        let next_ts = self.base_pts();
        let offset = next_ts - self.next_pts_ns;
        let start_time = self.r.start_us();
        self.base_ts += next_ts;
        self.seek_next_ts = false;
        self.seek_to(start_time);
        let (stopping, active) = {
            let mut c = lock(&self.ctl.0);
            let v = (c.stopping, c.active);
            c.stopping = false;
            if !c.kill {
                self.abort.store(false, Ordering::Relaxed);
            }
            v
        };
        if !self.prepare_frames() {
            return false;
        }
        if active {
            if self.play_sys_ts == 0 {
                self.play_sys_ts = self.now();
            }
            self.start_ts = self.next_min_pts();
            self.next_pts_ns = self.start_ts;
            if self.next_ns != 0 {
                self.next_ns += offset;
            }
        } else {
            self.start_ts = self.next_min_pts();
            self.next_pts_ns = self.start_ts;
            self.play_sys_ts = self.now();
            self.next_ns = 0;
        }
        lock(&self.ctl.0).pause = false;
        if !active && self.o.is_local {
            self.next_video(true);
        }
        self.publish();
        if stopping {
            media_stopped(self.shared);
        }
        true
    }

    /// `reset_ts`.
    fn reset_ts(&mut self) {
        self.base_ts += self.base_pts();
        self.play_sys_ts = self.now();
        self.start_ts = self.next_min_pts();
        self.next_pts_ns = self.start_ts;
        self.next_ns = 0;
    }

    /// `mp_media_sleep` : vrai si l'attente dépasse 200 ms (rien n'est
    /// joué à ce tour).
    fn sleep(&mut self) -> bool {
        let mut timeout = false;
        if self.next_ns == 0 {
            self.next_ns = self.now();
        } else {
            let t = self.now();
            if self.next_ns > t {
                let delta_ms = ((self.next_ns - t + 500_000) / 1_000_000) as u64;
                if delta_ms > 0 {
                    timeout = delta_ms > 200;
                    std::thread::sleep(Duration::from_millis(if timeout { 200 } else { delta_ms }));
                }
            }
        }
        timeout
    }

    /// `mp_media_eof` : fin des deux flux ; boucle ou arrêt.
    fn eof(&mut self) -> bool {
        let v_ended = !self.has_video || !self.v.ready;
        let a_ended = !self.has_audio || !self.a.ready;
        let eof = v_ended && a_ended;
        if eof {
            {
                let mut c = lock(&self.ctl.0);
                if !c.looping {
                    c.active = false;
                    c.stopping = true;
                }
            }
            self.reset();
        }
        eof
    }
}

// ------------------------------------------------------------ la source

/// État vu par les raccourcis Lecture / Pause (`s->state`,
/// `obs_source_showing`), sur le fil des raccourcis.
#[derive(Default)]
pub(crate) struct HotkeyState {
    pub playing: AtomicBool,
    pub showing: AtomicBool,
}

fn hotkey_states() -> MutexGuard<'static, std::collections::HashMap<String, Arc<HotkeyState>>> {
    static STATES: std::sync::LazyLock<Mutex<std::collections::HashMap<String, Arc<HotkeyState>>>> =
        std::sync::LazyLock::new(Default::default);
    lock(&STATES)
}

/// État partagé avec les raccourcis de la source `uuid`.
pub(crate) fn hotkey_state(uuid: &str) -> Arc<HotkeyState> {
    hotkey_states().entry(uuid.to_owned()).or_default().clone()
}

/// La source `uuid` a disparu.
pub(crate) fn forget(uuid: &str) {
    hotkey_states().remove(uuid);
}

/// Une source « Média » (`struct ffmpeg_source`).
pub(crate) struct MediaSource {
    shared: Arc<Mutex<Shared>>,
    media: Option<Player>,
    bin: Option<PathBuf>,
    uuid: String,
    input: Option<String>,
    input_format: Option<String>,
    ffmpeg_options: Option<String>,
    is_local_file: bool,
    is_looping: bool,
    is_hw_decoding: bool,
    range: i64,
    is_linear_alpha: bool,
    speed_percent: i32,
    buffering_mb: i64,
    seekable: bool,
    close_when_inactive: bool,
    clear_on_end: bool,
    restart_on_activate: bool,
    is_stinger: bool,
    is_track_matte: bool,
    full_decode: bool,
    audio_track: Option<usize>,
    subtitle_track: Option<usize>,
    reconnect_delay_sec: i64,
    reconnect_at: Option<Instant>,
    /// Réglages appliqués (`ffmpeg_source_update` quand ils changent).
    settings: Option<Data>,
    /// `obs_source_active` : au programme.
    pub active: bool,
    /// `obs_source_showing` : affichée quelque part.
    pub showing: bool,
    pub hotkeys: Arc<HotkeyState>,
}

const RIST_PROTO: &str = "rist";

impl MediaSource {
    pub(crate) fn new(uuid: &str, name: &str, bin: Option<PathBuf>) -> Self {
        let shared = Shared { name: name.to_owned(), ..Shared::default() };
        Self {
            shared: Arc::new(Mutex::new(shared)),
            media: None,
            bin,
            uuid: uuid.to_owned(),
            input: None,
            input_format: None,
            ffmpeg_options: None,
            is_local_file: false,
            is_looping: false,
            is_hw_decoding: false,
            range: 0,
            is_linear_alpha: false,
            speed_percent: 0,
            buffering_mb: 0,
            seekable: false,
            close_when_inactive: false,
            clear_on_end: false,
            restart_on_activate: false,
            is_stinger: false,
            is_track_matte: false,
            full_decode: false,
            audio_track: None,
            subtitle_track: None,
            reconnect_delay_sec: 10,
            reconnect_at: None,
            settings: None,
            active: false,
            showing: false,
            hotkeys: hotkey_state(uuid),
        }
    }

    /// « Appliquer l'alpha dans l'espace linéaire ».
    pub(crate) fn linear_alpha(&self) -> bool {
        self.is_linear_alpha
    }

    pub(crate) fn settings(&self) -> Option<&Data> {
        self.settings.as_ref()
    }

    pub(crate) fn rename(&self, name: &str) {
        lock(&self.shared).name = name.to_owned();
    }

    /// Image affichée et son compteur de changements.
    pub(crate) fn frame(&self) -> (Option<Arc<VideoFrame>>, u64) {
        let s = lock(&self.shared);
        (s.screen.cur.clone(), s.screen.serial)
    }

    pub(crate) fn state(&self) -> MediaState {
        lock(&self.shared).state
    }

    fn set_state(&self, st: MediaState) {
        lock(&self.shared).state = st;
    }

    fn emit(&self, e: MediaEvent) {
        lock(&self.shared).events.push(e);
    }

    /// Signaux émis depuis la dernière lecture.
    pub(crate) fn take_events(&self) -> Vec<MediaEvent> {
        std::mem::take(&mut lock(&self.shared).events)
    }

    fn output_video(&self, f: Option<Arc<VideoFrame>>) {
        lock(&self.shared).screen.output(f);
    }

    /// `ffmpeg_source_update` (réglages complétés des valeurs par défaut).
    pub(crate) fn update(&mut self, settings: &Data) {
        let active = self.active;
        let is_local_file = settings.get_bool("is_local_file");
        let is_stinger = settings.get_bool("is_stinger");
        let mut should_restart = is_local_file != self.is_local_file || is_stinger != self.is_stinger;
        let (input, input_format, is_looping);
        if is_local_file {
            input = settings.get_string("local_file").to_owned();
            input_format = None;
            is_looping = settings.get_bool("looping");
            if let Some(cur) = &self.input
                && !should_restart
            {
                should_restart |= *cur != input;
            }
        } else {
            should_restart = true;
            input = settings.get_string("input").to_owned();
            input_format = Some(settings.get_string("input_format").to_owned());
            let d = settings.get_int("reconnect_delay_sec");
            self.reconnect_delay_sec = if d == 0 { 10 } else { d };
            is_looping = false;
        }
        // `stop_reconnect_thread`.
        if !self.is_local_file {
            self.reconnect_at = None;
        }
        let is_hw_decoding = settings.get_bool("hw_decode");
        let range = settings.get_int("color_range");
        let mut speed_percent = settings.get_int("speed_percent") as i32;
        if !(1..=200).contains(&speed_percent) {
            speed_percent = 100;
        }
        let ffmpeg_options = settings.get_string("ffmpeg_options").to_owned();
        // Réglage privé de la source VLC (jamais enregistré).
        let audio_track = usize::try_from(settings.get_int("audio_track_index"))
            .ok()
            .filter(|_| settings.has_user_value("audio_track_index"));
        if audio_track != self.audio_track {
            should_restart = true;
            self.audio_track = audio_track;
        }
        let subtitle_track = usize::try_from(settings.get_int("subtitle_track_index"))
            .ok()
            .filter(|_| settings.has_user_value("subtitle_track_index"));
        if subtitle_track != self.subtitle_track {
            should_restart = true;
            self.subtitle_track = subtitle_track;
        }
        if self.is_hw_decoding != is_hw_decoding
            || self.range != range
            || self.speed_percent != speed_percent
            || self.ffmpeg_options.as_ref().is_some_and(|o| *o != ffmpeg_options)
        {
            should_restart = true;
        }
        // Média fini et boucle activée : l'utilisateur s'attend à ce qu'il
        // reparte.
        if active && self.state() == MediaState::Ended && is_looping && !self.is_looping {
            should_restart = true;
        }
        self.is_looping = is_looping;
        self.close_when_inactive = settings.get_bool("close_when_inactive");
        self.is_hw_decoding = is_hw_decoding;
        self.clear_on_end = settings.get_bool("clear_on_media_end");
        self.restart_on_activate = if input.len() >= RIST_PROTO.len()
            && input.as_bytes()[..RIST_PROTO.len()].eq_ignore_ascii_case(RIST_PROTO.as_bytes())
        {
            false
        } else {
            settings.get_bool("restart_on_activate")
        };
        self.range = range;
        self.is_linear_alpha = settings.get_bool("linear_alpha");
        crate::replay_source::set_linear_alpha(&self.uuid, self.is_linear_alpha);
        self.speed_percent = speed_percent;
        self.buffering_mb = settings.get_int("buffering_mb");
        self.is_local_file = is_local_file;
        self.seekable = settings.get_bool("seekable");
        self.is_stinger = is_stinger;
        self.is_track_matte = settings.get_bool("is_track_matte");
        self.full_decode = settings.get_bool("full_decode");
        self.input = Some(input.clone());
        self.input_format = input_format.clone();
        self.ffmpeg_options = Some(ffmpeg_options.clone());
        {
            let mut s = lock(&self.shared);
            s.looping = is_looping;
            s.clear_on_end = self.clear_on_end;
            s.close_when_inactive = self.close_when_inactive;
            s.is_local = is_local_file;
            s.is_track_matte = self.is_track_matte;
        }
        if self.media.is_some() && should_restart {
            self.media = None;
        }
        if let Some(m) = &self.media {
            m.set_looping(is_looping);
        }
        if (!self.close_when_inactive || active) && should_restart {
            self.open();
        }
        if settings.get_bool("log_changes") {
            log::info!(
                "[Media Source '{}']: settings:\n\tinput:                   {}\n\tinput_format:            {}\n\tspeed:                   {}\n\tis_looping:              {}\n\tis_linear_alpha:         {}\n\tis_hw_decoding:          {}\n\tis_clear_on_media_end:   {}\n\trestart_on_activate:     {}\n\tclose_when_inactive:     {}\n\tfull_decode:             {}\n\tffmpeg_options:          {}",
                lock(&self.shared).name,
                input,
                input_format.as_deref().unwrap_or("(null)"),
                speed_percent,
                yes(is_looping),
                yes(self.is_linear_alpha),
                yes(is_hw_decoding),
                yes(self.clear_on_end),
                yes(self.restart_on_activate),
                yes(self.close_when_inactive),
                yes(settings.get_bool("full_decode")),
                ffmpeg_options
            );
        }
        if (!self.restart_on_activate || active) && should_restart {
            self.start();
        }
        self.settings = Some(settings.clone());
    }

    /// `ffmpeg_source_open`.
    fn open(&mut self) {
        let Some(input) = self.input.clone().filter(|i| !i.is_empty()) else { return };
        let Some(bin) = self.bin.clone() else {
            log::warn!("MP: Failed to open media: '{input}' (DLL FFmpeg d'OBS introuvables)");
            return;
        };
        let is_local = self.is_local_file || self.seekable;
        // `init_avformat` : tampon réseau, options de l'utilisateur, délai
        // d'attente d'un flux ; `AVFMT_FLAG_NOBUFFER` sans tampon.
        let buffering = self.buffering_mb * 1024 * 1024;
        let is_rist = input.len() >= RIST_PROTO.len() && input[..RIST_PROTO.len()].eq_ignore_ascii_case(RIST_PROTO);
        let mut opts: Vec<String> = Vec::new();
        if buffering == 0 {
            opts.push("fflags=nobuffer".into());
        }
        if buffering != 0 && !is_local && !is_rist {
            opts.push(format!("buffer_size={buffering}"));
        }
        if let Some(o) = self.ffmpeg_options.as_ref().filter(|o| !o.is_empty()) {
            opts.push(o.clone());
        }
        if !is_local {
            opts.push("stimeout=30000000".into());
        }
        let o = Open {
            bin,
            path: input,
            format: self.input_format.clone().unwrap_or_default(),
            options: opts.join(" "),
            speed: self.speed_percent,
            is_local,
            range: self.range,
            uuid: self.uuid.clone(),
            request_preload: self.is_stinger,
            full_decode: self.full_decode,
            audio_track: self.audio_track,
            subtitle_track: self.subtitle_track,
        };
        let reconnecting = lock(&self.shared).reconnecting;
        self.media = Player::create(o, reconnecting, self.shared.clone());
    }

    /// `ffmpeg_source_start`.
    fn start(&mut self) {
        if self.media.is_none() {
            self.open();
        }
        let Some(m) = &self.media else { return };
        let reconnecting = lock(&self.shared).reconnecting;
        m.play(self.is_looping, reconnecting);
        let has_video = m.has_video();
        {
            let mut s = lock(&self.shared);
            if self.is_local_file && has_video && (self.clear_on_end || self.is_looping) {
                // `obs_source_show_preloaded_video`.
                if let Some(p) = s.screen.preload.clone() {
                    s.screen.output(Some(p));
                }
            } else {
                s.screen.output(None);
            }
            s.state = MediaState::Playing;
            s.events.push(MediaEvent::Started);
        }
    }

    /// Lecture depuis le début, sans signal (liste de lecture de la source
    /// VLC : `libvlc_media_player_play`).
    pub(crate) fn start_item(&mut self) {
        self.start();
    }

    /// Pause ou reprise sans signal (`libvlc_media_list_player_pause` /
    /// `_play`).
    pub(crate) fn pause_quiet(&mut self, pause: bool) {
        if let Some(m) = &self.media {
            m.play_pause(pause);
            self.set_state(if pause { MediaState::Paused } else { MediaState::Playing });
        }
    }

    /// Arrêt sans signal (`libvlc_media_list_player_stop`) : l'image
    /// reste.
    pub(crate) fn stop_quiet(&mut self) {
        if let Some(m) = &self.media {
            m.stop();
        }
        self.set_state(MediaState::Stopped);
    }

    /// Image retirée (`obs_source_output_video(NULL)`).
    pub(crate) fn clear(&self) {
        self.output_video(None);
    }

    /// `ffmpeg_source_tick` : lecteur fermé après sa fin, reconnexion d'un
    /// flux réseau après le délai.
    pub(crate) fn tick(&mut self) {
        let destroy = std::mem::take(&mut lock(&self.shared).destroy_media);
        if destroy {
            self.media = None;
            if !self.is_local_file {
                let was = std::mem::replace(&mut lock(&self.shared).reconnecting, true);
                if !was {
                    log::warn!("[Media Source '{}']: Disconnected. Reconnecting...", lock(&self.shared).name);
                }
                self.reconnect_at = Some(Instant::now() + Duration::from_secs(self.reconnect_delay_sec.max(0) as u64));
            }
        }
        // `ffmpeg_source_reconnect`.
        if self.reconnect_at.is_some_and(|t| Instant::now() >= t) {
            self.reconnect_at = None;
            if self.media.is_none() {
                let active = self.active;
                if !self.close_when_inactive || active {
                    self.open();
                }
                if !self.restart_on_activate || active {
                    self.start();
                }
            }
        }
        let st = self.state();
        self.hotkeys.playing.store(st == MediaState::Playing, Ordering::SeqCst);
        self.hotkeys.showing.store(self.showing, Ordering::SeqCst);
    }

    /// `ffmpeg_source_activate`.
    pub(crate) fn activate(&mut self) {
        if self.restart_on_activate {
            self.media_restart();
        }
    }

    /// `ffmpeg_source_deactivate`.
    pub(crate) fn deactivate(&mut self) {
        if self.restart_on_activate
            && let Some(m) = &self.media
        {
            m.stop();
            if self.clear_on_end {
                self.output_video(None);
            }
        }
    }

    /// `obs_source_media_play_pause` (`ffmpeg_source_play_pause`, puis le
    /// signal `media_pause` ou `media_play`).
    pub(crate) fn media_play_pause(&mut self, pause: bool) {
        if self.media.is_none() {
            self.open();
        }
        if let Some(m) = &self.media {
            m.play_pause(pause);
            if pause {
                self.set_state(MediaState::Paused);
            } else {
                self.set_state(MediaState::Playing);
                self.emit(MediaEvent::Started);
            }
        }
        self.emit(if pause { MediaEvent::Pause } else { MediaEvent::Play });
    }

    /// `obs_source_media_restart`.
    pub(crate) fn media_restart(&mut self) {
        if self.showing {
            self.start();
        }
        self.set_state(MediaState::Playing);
        self.emit(MediaEvent::Restart);
    }

    /// `obs_source_media_stop`.
    pub(crate) fn media_stop(&mut self) {
        if let Some(m) = &self.media {
            m.stop();
            self.output_video(None);
            self.set_state(MediaState::Stopped);
        }
        self.emit(MediaEvent::Stopped);
    }

    /// `preload_first_frame` (procédure appelée par le stinger à la fin de
    /// sa transition) : le cache s'efface, l'image d'attente revient.
    pub(crate) fn preload_first_frame(&self) {
        if self.is_track_matte {
            self.output_video(None);
        }
        if let Some(m) = &self.media {
            m.preload_frame();
        }
    }

    /// `get_duration` (procédure) : durée en nanosecondes.
    pub(crate) fn duration_ns(&self) -> i64 {
        self.media.as_ref().map_or(0, |m| m.duration_us()) * 1000
    }

    /// `get_nb_frames` (procédure).
    pub(crate) fn nb_frames(&self) -> i64 {
        self.media.as_ref().map_or(0, Player::nb_frames)
    }

    /// Étiquettes du média ouvert (`AVFormatContext.metadata`).
    pub(crate) fn tags(&self) -> Vec<(String, String)> {
        self.media.as_ref().map(|m| lock(&m.info).tags.clone()).unwrap_or_default()
    }

    /// Fichier ou adresse ouvert.
    pub(crate) fn input(&self) -> Option<&str> {
        self.input.as_deref()
    }

    /// `obs_source_media_get_duration`, en millisecondes.
    pub(crate) fn duration(&self) -> i64 {
        self.media.as_ref().map_or(0, |m| m.duration_us() / 1000)
    }

    /// `obs_source_media_get_time`, en millisecondes.
    pub(crate) fn time(&self) -> i64 {
        self.media.as_ref().map_or(0, Player::current_time)
    }

    /// `obs_source_media_set_time`.
    pub(crate) fn set_time(&self, ms: i64) {
        if let Some(m) = &self.media {
            m.seek(ms);
        }
    }

    /// `ffmpeg_source_play_hotkey` / `_pause_hotkey` / `restart_hotkey` /
    /// `stop_hotkey`.
    pub(crate) fn hotkey(&mut self, op: crate::scene_hotkeys::MediaOp) {
        use crate::scene_hotkeys::MediaOp;
        if !self.showing {
            return;
        }
        let playing = self.state() == MediaState::Playing;
        match op {
            MediaOp::Play if !playing => self.media_play_pause(false),
            MediaOp::Pause if playing => self.media_play_pause(true),
            MediaOp::PlayPause => self.media_play_pause(playing),
            MediaOp::Restart => self.media_restart(),
            MediaOp::Stop => self.media_stop(),
            _ => {}
        }
    }
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrondi_comme_av_rescale() {
        assert_eq!(rescale(1024, 1_000_000_000, 48000), 21_333_333);
        assert_eq!(rescale(3, 100, 200), 2);
        assert_eq!(rescale(-3, 100, 200), -2);
        assert_eq!(rescale(5, 1, 0), 0);
    }
}
