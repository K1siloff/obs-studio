//! Le mixage (`obs-audio.c`) et le fil de sortie (`media-io/audio-io.c`).
//!
//! À chaque tic de 1024 échantillons, le moteur rend chaque source,
//! cherche la source la plus en retard, ajoute du tampon si besoin (jusqu'à
//! `max_buffering_ticks`), mixe les sources racines sur les six pistes,
//! retire les échantillons consommés, puis borne le mixage à [-1, 1] et le
//! remet aux sorties branchées.

use crate::format::{
    AUDIO_OUTPUT_FRAMES, MAX_AUDIO_CHANNELS, MAX_AUDIO_MIXES, MAX_CHANNELS, SpeakerLayout, audio_frames_to_ns,
    mul_div64, ns_to_audio_frames,
};
use crate::source::{OutputFormat, SourceAudio};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

const F: usize = std::mem::size_of::<f32>();
const MAX_AUDIO_SIZE: usize = AUDIO_OUTPUT_FRAMES * F;

/// Horloge du moteur (`os_gettime_ns`), remplaçable dans les tests.
pub trait Clock: Send + Sync {
    fn now_ns(&self) -> u64;
}

/// Horloge monotone du système.
pub struct SystemClock {
    base: std::time::Instant,
}

impl Default for SystemClock {
    fn default() -> Self {
        Self { base: std::time::Instant::now() }
    }
}

impl Clock for SystemClock {
    fn now_ns(&self) -> u64 {
        // Jamais nul : un horodatage nul veut dire « pas d'horodatage ».
        self.base.elapsed().as_nanos() as u64 + 1_000_000_000
    }
}

/// Horloge réglée à la main.
#[derive(Default)]
pub struct ManualClock(std::sync::atomic::AtomicU64);

impl ManualClock {
    pub fn set(&self, ns: u64) {
        self.0.store(ns, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Clock for ManualClock {
    fn now_ns(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Réglages du moteur (`struct obs_audio_info2`).
#[derive(Clone, Copy, Debug)]
pub struct AudioInfo {
    pub sample_rate: usize,
    pub speakers: SpeakerLayout,
    /// Tampon maximal en millisecondes (0 : 45 tics, environ 960 ms à 48 kHz).
    pub max_buffering_ms: u32,
    /// Tampon fixe : tout le tampon maximal dès qu'une source est en retard.
    pub fixed_buffering: bool,
}

impl Default for AudioInfo {
    fn default() -> Self {
        Self { sample_rate: 48_000, speakers: SpeakerLayout::Stereo, max_buffering_ms: 0, fixed_buffering: false }
    }
}

/// Une source audio du moteur.
#[derive(Clone)]
pub struct AudioSource {
    inner: Arc<Mutex<SourceAudio>>,
    shared: Arc<Shared>,
}

struct Shared {
    format: OutputFormat,
    clock: Arc<dyn Clock>,
}

impl AudioSource {
    /// Accès à l'état audio de la source.
    pub fn lock(&self) -> MutexGuard<'_, SourceAudio> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> u64 {
        self.shared.clock.now_ns()
    }

    /// `obs_source_output_audio` (flottant planaire au format du moteur).
    pub fn output_audio(&self, planes: &[&[f32]], frames: u32, timestamp: u64) {
        let now = self.now();
        self.lock().output_audio(&self.shared.format, planes, frames, timestamp, now);
    }

    pub fn set_volume(&self, volume: f32) {
        let now = self.now();
        self.lock().set_volume(volume, now);
    }

    pub fn set_muted(&self, muted: bool) {
        let now = self.now();
        self.lock().set_muted(muted, now);
    }

    pub fn push_to_mute(&self, pressed: bool) {
        let now = self.now();
        self.lock().push_to_mute(pressed, now);
    }

    pub fn push_to_talk(&self, pressed: bool) {
        let now = self.now();
        self.lock().push_to_talk(pressed, now);
    }

    fn same(&self, other: &AudioSource) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

/// Une sortie branchée sur une piste (`audio_output_connect`) : reçoit la
/// piste, les plans et l'horodatage du premier échantillon.
pub type OutputFn = Box<dyn FnMut(usize, &[&[f32]], u64) + Send>;

struct Output {
    allow_clipping: bool,
    callback: OutputFn,
    id: u64,
}

#[derive(Clone, Copy)]
struct TsInfo {
    start: u64,
    end: u64,
}

struct Core {
    info: AudioInfo,
    sources: Vec<AudioSource>,
    channels: Vec<Option<AudioSource>>,
    mix_audio: bool,
    outputs: [Vec<Output>; MAX_AUDIO_MIXES],
    next_output_id: u64,

    buffered_timestamps: VecDeque<TsInfo>,
    buffered_ts: u64,
    buffering_wait_ticks: u64,
    total_buffering_ticks: i32,
    max_buffering_ticks: i32,

    render_order: Vec<AudioSource>,
    root_nodes: Vec<AudioSource>,
    mixes: Box<[f32]>,
    unclamped: Box<[f32]>,
}

/// Le moteur audio (`obs->audio` et son `audio_t`).
pub struct Audio {
    core: Mutex<Core>,
    shared: Arc<Shared>,
}

/// État du tampon global, pour les tests et l'interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferingState {
    pub total_ticks: i32,
    pub wait_ticks: u64,
    pub pending_timestamps: usize,
}

#[inline]
fn mix_index(mix: usize, ch: usize) -> usize {
    (mix * MAX_AUDIO_CHANNELS + ch) * AUDIO_OUTPUT_FRAMES
}

impl Audio {
    pub fn new(info: AudioInfo, clock: Arc<dyn Clock>) -> Self {
        let max_buffering_ticks = if info.max_buffering_ms != 0 {
            let max_frames = info.max_buffering_ms as usize * info.sample_rate / 1000;
            (max_frames / AUDIO_OUTPUT_FRAMES) as i32
        } else {
            45
        };
        let format = OutputFormat { sample_rate: info.sample_rate, speakers: info.speakers };
        let size = MAX_AUDIO_MIXES * MAX_AUDIO_CHANNELS * AUDIO_OUTPUT_FRAMES;
        Self {
            core: Mutex::new(Core {
                info,
                sources: Vec::new(),
                channels: vec![None; MAX_CHANNELS],
                mix_audio: true,
                outputs: Default::default(),
                next_output_id: 0,
                buffered_timestamps: VecDeque::new(),
                buffered_ts: 0,
                buffering_wait_ticks: 0,
                total_buffering_ticks: 0,
                max_buffering_ticks,
                render_order: Vec::new(),
                root_nodes: Vec::new(),
                mixes: vec![0.0; size].into_boxed_slice(),
                unclamped: vec![0.0; size].into_boxed_slice(),
            }),
            shared: Arc::new(Shared { format, clock }),
        }
    }

    fn core(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn info(&self) -> AudioInfo {
        self.core().info
    }

    pub fn channels(&self) -> usize {
        self.shared.format.channels()
    }

    pub fn now(&self) -> u64 {
        self.shared.clock.now_ns()
    }

    /// Une source qui produit de l'audio (mise en tête de la liste, comme
    /// `obs_source_init_finalize`).
    pub fn create_source(&self, name: &str) -> AudioSource {
        let s = AudioSource { inner: Arc::new(Mutex::new(SourceAudio::new(name))), shared: self.shared.clone() };
        self.core().sources.insert(0, s.clone());
        s
    }

    /// Retire une source du moteur.
    pub fn remove_source(&self, source: &AudioSource) {
        let mut core = self.core();
        core.sources.retain(|s| !s.same(source));
        for c in core.channels.iter_mut() {
            if c.as_ref().is_some_and(|s| s.same(source)) {
                *c = None;
            }
        }
    }

    /// `obs_set_output_source` : les canaux 0 à 63 de la vue principale.
    pub fn set_output_channel(&self, channel: usize, source: Option<&AudioSource>) {
        if channel < MAX_CHANNELS {
            self.core().channels[channel] = source.cloned();
        }
    }

    /// `audio_output_connect` : `allow_clipping` donne le mixage non borné.
    pub fn connect(&self, mix: usize, allow_clipping: bool, callback: OutputFn) -> Option<u64> {
        if mix >= MAX_AUDIO_MIXES {
            return None;
        }
        let mut core = self.core();
        let id = core.next_output_id;
        core.next_output_id += 1;
        core.outputs[mix].push(Output { allow_clipping, callback, id });
        Some(id)
    }

    /// `audio_output_disconnect`
    pub fn disconnect(&self, id: u64) {
        let mut core = self.core();
        for outs in core.outputs.iter_mut() {
            outs.retain(|o| o.id != id);
        }
    }

    pub fn buffering(&self) -> BufferingState {
        let core = self.core();
        BufferingState {
            total_ticks: core.total_buffering_ticks,
            wait_ticks: core.buffering_wait_ticks,
            pending_timestamps: core.buffered_timestamps.len(),
        }
    }

    /// Un tic du fil audio (`input_and_output`) : `audio_time` est la fin
    /// de l'intervalle, `prev_time` son début.
    pub fn tick(&self, audio_time: u64, prev_time: u64) {
        let mut core = self.core();
        let core = &mut *core;
        let channels = self.shared.format.channels();

        let mut active_mixes = 0u32;
        for (i, outs) in core.outputs.iter().enumerate() {
            if !outs.is_empty() {
                active_mixes |= 1 << i;
            }
        }
        // Le C efface les six pistes ; seules les actives sont lues.
        for mix in 0..MAX_AUDIO_MIXES {
            if active_mixes & (1 << mix) != 0 {
                let o = mix_index(mix, 0);
                core.mixes[o..o + AUDIO_OUTPUT_FRAMES * channels].fill(0.0);
            }
        }

        let Some(new_ts) = core.audio_callback(prev_time, audio_time, active_mixes, &self.shared.format) else {
            return;
        };

        // clamp_audio_output
        for mix in 0..MAX_AUDIO_MIXES {
            if core.outputs[mix].is_empty() {
                continue;
            }
            for ch in 0..channels {
                let o = mix_index(mix, ch);
                core.unclamped[o..o + AUDIO_OUTPUT_FRAMES].copy_from_slice(&core.mixes[o..o + AUDIO_OUTPUT_FRAMES]);
                for v in &mut core.mixes[o..o + AUDIO_OUTPUT_FRAMES] {
                    let x = if v.is_nan() { 0.0 } else { *v };
                    let x = if x > 1.0 { 1.0 } else { x };
                    *v = if x < -1.0 { -1.0 } else { x };
                }
            }
        }

        // do_audio_output : les sorties de la dernière à la première.
        for mix in 0..MAX_AUDIO_MIXES {
            let (mixes, unclamped) = (&core.mixes, &core.unclamped);
            for out in core.outputs[mix].iter_mut().rev() {
                let buf = if out.allow_clipping { unclamped } else { mixes };
                let mut planes: [&[f32]; MAX_AUDIO_CHANNELS] = [&[]; MAX_AUDIO_CHANNELS];
                for (ch, p) in planes.iter_mut().enumerate().take(channels) {
                    let o = mix_index(mix, ch);
                    *p = &buf[o..o + AUDIO_OUTPUT_FRAMES];
                }
                (out.callback)(mix, &planes[..channels], new_ts);
            }
        }
    }

    /// Lance le fil audio : un tic toutes les 1024 échantillons, calé sur
    /// l'horloge du moteur (`audio_thread`).
    pub fn spawn_thread(self: &Arc<Self>) -> AudioThread {
        let audio = self.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop2 = stop.clone();
        let handle = std::thread::Builder::new()
            .name("audio-io: audio thread".into())
            .spawn(move || {
                let rate = audio.shared.format.sample_rate;
                let start = audio.now();
                let mut prev = start;
                let mut samples = 0u64;
                while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
                    samples += AUDIO_OUTPUT_FRAMES as u64;
                    let t = start + audio_frames_to_ns(rate, samples);
                    let now = audio.now();
                    if t > now {
                        std::thread::sleep(std::time::Duration::from_nanos(t - now));
                    }
                    audio.tick(t, prev);
                    prev = t;
                }
            })
            .expect("fil audio");
        AudioThread { stop, handle: Some(handle) }
    }
}

/// Le fil audio, arrêté à la destruction.
pub struct AudioThread {
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for AudioThread {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Core {
    fn buffering_maxed(&self) -> bool {
        self.total_buffering_ticks == self.max_buffering_ticks
    }

    /// `push_audio_tree`
    fn push_tree(&mut self, source: &AudioSource) {
        if !self.render_order.iter().any(|s| s.same(source)) {
            source.lock().audio_is_duplicated = false;
            self.render_order.push(source.clone());
        }
    }

    /// `audio_callback` : `None` tant que le tampon se remplit.
    fn audio_callback(&mut self, start: u64, end: u64, mixers: u32, fmt: &OutputFormat) -> Option<u64> {
        let sample_rate = fmt.sample_rate;
        let channels = fmt.channels();
        let audio_size = AUDIO_OUTPUT_FRAMES * F;

        self.render_order.clear();
        self.root_nodes.clear();

        self.buffered_timestamps.push_back(TsInfo { start, end });
        let mut ts = *self.buffered_timestamps.front().expect("horodatage");
        let mut min_ts = ts.start;

        // ordre de rendu : les canaux de la vue, puis toutes les sources audio
        let channel_sources = std::mem::take(&mut self.channels);
        for s in channel_sources.iter().flatten() {
            {
                let g = s.lock();
                if !g.active || g.removed {
                    continue;
                }
            }
            if self.mix_audio {
                self.root_nodes.push(s.clone());
            }
            // obs_source_enum_active_tree : une entrée n'a pas d'enfants.
            self.push_tree(s);
        }
        self.channels = channel_sources;
        let sources = std::mem::take(&mut self.sources);
        for s in &sources {
            if !s.lock().removed {
                self.push_tree(s);
            }
        }

        // rendu
        let order = std::mem::take(&mut self.render_order);
        for s in &order {
            let mut g = s.lock();
            g.render(mixers, channels, sample_rate, audio_size);
            if self.buffering_maxed() && g.audio_ts != 0 && g.audio_ts < ts.start {
                let rerender = ignore_audio(&mut g, channels, sample_rate, ts.start);
                if rerender {
                    g.render(mixers, channels, sample_rate, audio_size);
                }
            }
        }
        self.render_order = order;

        // horodatage minimal
        let buffering_name = calc_min_ts(&sources, sample_rate, &mut min_ts);

        // tampon
        if self.info.fixed_buffering {
            if !self.buffering_maxed() {
                self.set_fixed_buffering(sample_rate, &mut ts);
            }
        } else if min_ts < ts.start {
            self.add_buffering(sample_rate, &mut ts, min_ts, buffering_name.as_deref().unwrap_or("(null)"));
        }

        // mixage
        if self.buffering_wait_ticks == 0 {
            for s in &self.root_nodes {
                let g = s.lock();
                if g.audio_pending {
                    continue;
                }
                if g.audio_ts != 0 {
                    mix_audio(&mut self.mixes, &g, channels, sample_rate, ts, mixers);
                }
            }
        }

        // échantillons consommés
        for s in &sources {
            discard_audio(&mut s.lock(), channels, sample_rate, ts);
        }
        self.sources = sources;

        self.render_order.clear();
        self.buffered_timestamps.pop_front();

        if self.buffering_wait_ticks != 0 {
            self.buffering_wait_ticks -= 1;
            return None;
        }
        Some(ts.start)
    }

    /// `set_fixed_audio_buffering`
    fn set_fixed_buffering(&mut self, sample_rate: usize, ts: &mut TsInfo) {
        if self.buffering_maxed() {
            return;
        }
        if self.buffering_wait_ticks == 0 {
            self.buffered_ts = ts.start;
        }
        let mut ticks = self.max_buffering_ticks - self.total_buffering_ticks;
        self.total_buffering_ticks += ticks;
        let total_ms = self.total_buffering_ticks as usize * AUDIO_OUTPUT_FRAMES * 1000 / sample_rate;
        log::info!("Enabling fixed audio buffering, total audio buffering is now {total_ms} milliseconds");
        self.push_buffered(sample_rate, ts, &mut ticks);
    }

    /// `add_audio_buffering`
    fn add_buffering(&mut self, sample_rate: usize, ts: &mut TsInfo, min_ts: u64, name: &str) {
        if self.buffering_maxed() {
            return;
        }
        if self.buffering_wait_ticks == 0 {
            self.buffered_ts = ts.start;
        }
        let offset = ts.start - min_ts;
        let frames = ns_to_audio_frames(sample_rate, offset);
        let mut ticks = frames.div_ceil(AUDIO_OUTPUT_FRAMES as u64) as i32;
        self.total_buffering_ticks += ticks;
        if self.total_buffering_ticks >= self.max_buffering_ticks {
            ticks -= self.total_buffering_ticks - self.max_buffering_ticks;
            self.total_buffering_ticks = self.max_buffering_ticks;
            log::warn!("Max audio buffering reached!");
        }
        let ms = ticks as usize * AUDIO_OUTPUT_FRAMES * 1000 / sample_rate;
        let total_ms = self.total_buffering_ticks as usize * AUDIO_OUTPUT_FRAMES * 1000 / sample_rate;
        log::info!(
            "adding {ms} milliseconds of audio buffering, total audio buffering is now {total_ms} milliseconds (source: {name})"
        );
        self.push_buffered(sample_rate, ts, &mut ticks);
    }

    fn push_buffered(&mut self, sample_rate: usize, ts: &mut TsInfo, ticks: &mut i32) {
        let frames = |t: u64| audio_frames_to_ns(sample_rate, t * AUDIO_OUTPUT_FRAMES as u64);
        let mut new_ts =
            TsInfo { start: self.buffered_ts.wrapping_sub(frames(self.buffering_wait_ticks)), end: ts.end };
        while *ticks > 0 {
            *ticks -= 1;
            self.buffering_wait_ticks += 1;
            let cur = self.buffering_wait_ticks;
            new_ts.end = new_ts.start;
            new_ts.start = self.buffered_ts.wrapping_sub(frames(cur));
            self.buffered_timestamps.push_front(new_ts);
        }
        // Sans tic ajouté (retard de moins d'un échantillon), le C recopie
        // une fin d'intervalle jamais écrite ; ici elle reste celle d'origine.
        *ts = new_ts;
    }
}

/// `convert_time_to_frames`
#[inline]
fn time_to_frames(sample_rate: usize, t: u64) -> usize {
    mul_div64(t, sample_rate as u64, 1_000_000_000) as usize
}

/// `mix_audio`
fn mix_audio(mixes: &mut [f32], s: &SourceAudio, channels: usize, sample_rate: usize, ts: TsInfo, mixers: u32) {
    let mut total = AUDIO_OUTPUT_FRAMES;
    let mut start_point = 0;
    if s.audio_ts < ts.start || ts.end <= s.audio_ts {
        return;
    }
    if s.audio_ts != ts.start {
        start_point = time_to_frames(sample_rate, s.audio_ts - ts.start);
        if start_point == AUDIO_OUTPUT_FRAMES {
            return;
        }
        total -= start_point;
    }
    // Le C ajoute les six pistes ; une piste inactive ou non rendue vaut
    // zéro et ne change rien.
    for mix in 0..MAX_AUDIO_MIXES {
        if (mixers & s.valid_mixes) & (1 << mix) == 0 {
            continue;
        }
        for ch in 0..channels {
            let m = mix_index(mix, ch) + start_point;
            let a = mix_index(mix, ch);
            for (dst, src) in mixes[m..m + total].iter_mut().zip(&s.output[a..a + total]) {
                *dst += *src;
            }
        }
    }
}

/// `ignore_audio`
fn ignore_audio(s: &mut SourceAudio, channels: usize, sample_rate: usize, start_ts: u64) -> bool {
    let num_floats = s.input_size() / F;
    // Branche gardée du C : `audio_callback` n'appelle `ignore_audio` que
    // si `audio_ts` est non nul, elle n'est donc jamais prise.
    if s.audio_ts == 0 && num_floats != 0 {
        let size = s.input_size();
        s.pop_front(channels, size);
        s.last_input_size = 0;
        return false;
    }
    if num_floats != 0 {
        let mut drop = mul_div64(start_ts - s.audio_ts - 1, sample_rate as u64, 1_000_000_000) as usize + 1;
        if drop > num_floats {
            drop = num_floats;
        }
        s.pop_front(channels, drop * F);
        s.last_input_size = 0;
        s.audio_ts = s.audio_ts.wrapping_add(mul_div64(drop as u64, 1_000_000_000, sample_rate as u64));
        log::debug!("[src: {}] ts lag after ignoring: {}", s.name, start_ts.wrapping_sub(s.audio_ts));
        if s.audio_ts == start_ts - 1 {
            s.audio_ts = start_ts;
        }
        if s.audio_ts >= start_ts {
            return true;
        }
    }
    if !s.audio_pending || num_floats != 0 {
        log::warn!(
            "Source {} audio is lagging (over by {:.2} ms) at max audio buffering. Restarting source audio.",
            s.name,
            start_ts.wrapping_sub(s.audio_ts) as f64 / 1_000_000.0
        );
    }
    s.audio_pending = true;
    s.audio_ts = 0;
    s.timing_set = false;
    false
}

/// `discard_if_stopped`
fn discard_if_stopped(s: &mut SourceAudio, channels: usize) -> bool {
    let last = s.last_input_size;
    let size = s.input_size();
    if size == 0 {
        return false;
    }
    if last == size {
        if !s.pending_stop {
            s.pending_stop = true;
            return false;
        }
        for buf in s.input.iter_mut().take(channels) {
            buf.clear();
        }
        s.pending_stop = false;
        s.audio_ts = 0;
        s.last_input_size = 0;
        true
    } else {
        s.last_input_size = size;
        false
    }
}

/// `discard_audio` (une entrée n'a pas de rendu personnalisé).
fn discard_audio(s: &mut SourceAudio, channels: usize, sample_rate: usize, ts: TsInfo) {
    let mut total = AUDIO_OUTPUT_FRAMES;
    if ts.end <= s.audio_ts {
        return;
    }
    if s.audio_ts < ts.start.wrapping_sub(1) {
        if s.audio_pending && s.input_size() < MAX_AUDIO_SIZE && discard_if_stopped(s, channels) {
            return;
        }
        return;
    }
    if s.audio_ts != ts.start && s.audio_ts != ts.start.wrapping_sub(1) {
        let start_point = time_to_frames(sample_rate, s.audio_ts - ts.start);
        if start_point == AUDIO_OUTPUT_FRAMES {
            return;
        }
        total -= start_point;
    }
    let size = total * F;
    if s.input_size() < size {
        if discard_if_stopped(s, channels) {
            return;
        }
        s.audio_ts = ts.end;
        return;
    }
    s.pop_front(channels, size);
    s.last_input_size = 0;
    s.pending_stop = false;
    s.audio_ts = ts.end;
}

/// `audio_buffer_insufficient`
fn buffer_insufficient(s: &mut SourceAudio, sample_rate: usize, min_ts: u64) -> bool {
    let mut total = AUDIO_OUTPUT_FRAMES;
    if s.audio_pending || s.audio_ts == 0 {
        return false;
    }
    if s.audio_ts != min_ts && s.audio_ts != min_ts.wrapping_sub(1) {
        let start_point = time_to_frames(sample_rate, s.audio_ts.wrapping_sub(min_ts));
        if start_point >= AUDIO_OUTPUT_FRAMES {
            return false;
        }
        total -= start_point;
    }
    if s.input_size() < total * F {
        s.audio_pending = true;
        return true;
    }
    false
}

/// `find_min_ts`
fn find_min_ts(sources: &[AudioSource], min_ts: &mut u64) -> Option<String> {
    let mut name = None;
    for s in sources {
        let g = s.lock();
        if !g.audio_pending && g.audio_ts != 0 && g.audio_ts < *min_ts {
            *min_ts = g.audio_ts;
            name = Some(g.name.clone());
        }
    }
    name
}

/// `calc_min_ts`
fn calc_min_ts(sources: &[AudioSource], sample_rate: usize, min_ts: &mut u64) -> Option<String> {
    let mut name = find_min_ts(sources, min_ts);
    let mut recalc = false;
    for s in sources {
        recalc |= buffer_insufficient(&mut s.lock(), sample_rate, *min_ts);
    }
    if recalc {
        name = find_min_ts(sources, min_ts);
    }
    name
}
