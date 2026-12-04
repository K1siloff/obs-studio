//! L'audio d'une source (`obs-source.c`) : réception des échantillons et
//! recalage de leurs horodatages, tampons d'entrée, actions de volume
//! datées, sourdine, appuyer-pour-parler et appuyer-pour-couper, balance,
//! mono, puis rendu d'un tic sur les six pistes.
//!
//! Les tailles de tampon sont comptées en octets comme dans le C (un
//! flottant = 4 octets) pour garder les mêmes seuils.

use crate::format::{AUDIO_OUTPUT_FRAMES, MAX_AUDIO_CHANNELS, MAX_AUDIO_MIXES, SpeakerLayout, mul_div64};
use std::collections::VecDeque;

const F: usize = std::mem::size_of::<f32>();

/// Taille au-delà de laquelle un tampon d'entrée refuse les données
/// (`MAX_BUF_SIZE`).
pub const MAX_BUF_SIZE: usize = 1000 * AUDIO_OUTPUT_FRAMES * F;
/// En deçà, un horodatage est recalé sur la suite attendue
/// (`TS_SMOOTHING_THRESHOLD`).
pub const TS_SMOOTHING_THRESHOLD: u64 = 70_000_000;
/// Au-delà, c'est un saut d'horodatage (`MAX_TS_VAR`).
pub const MAX_TS_VAR: u64 = 2_000_000_000;

/// `enum obs_monitoring_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MonitoringType {
    #[default]
    None,
    MonitorOnly,
    MonitorAndOutput,
}

/// Une action datée (`struct audio_action`), appliquée au bon échantillon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActionKind {
    Volume(f32),
    Mute(bool),
    PushToTalk(bool),
    PushToMute(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Action {
    pub timestamp: u64,
    pub kind: ActionKind,
}

/// Rappel audio d'une source (`obs_source_add_audio_capture_callback`) :
/// les plans reçus, le nombre d'échantillons, l'horodatage d'origine et si
/// la source est muette à cet instant.
pub type AudioCaptureFn = Box<dyn FnMut(&[&[f32]], u32, u64, bool) + Send>;

/// `uint64_diff`
#[inline]
fn diff(a: u64, b: u64) -> u64 {
    a.abs_diff(b)
}

/// `conv_frames_to_time`
#[inline]
fn frames_to_time(sample_rate: usize, frames: usize) -> u64 {
    if sample_rate == 0 { 0 } else { mul_div64(frames as u64, 1_000_000_000, sample_rate as u64) }
}

/// `conv_time_to_frames`
#[inline]
fn time_to_frames(sample_rate: usize, duration: u64) -> usize {
    mul_div64(duration, sample_rate as u64, 1_000_000_000) as usize
}

/// `close_float`
#[inline]
fn close(a: f32, b: f32, precision: f32) -> bool {
    (a - b).abs() <= precision
}

/// Le format de sortie vu par une source.
#[derive(Clone, Copy, Debug)]
pub struct OutputFormat {
    pub sample_rate: usize,
    pub speakers: SpeakerLayout,
}

impl OutputFormat {
    pub fn channels(&self) -> usize {
        self.speakers.channels()
    }
}

/// Instantané de l'état interne, pour les tests de parité.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebugState {
    pub audio_ts: u64,
    pub next_audio_ts_min: u64,
    pub next_audio_sys_ts_min: u64,
    pub timing_adjust: u64,
    pub input_size: u64,
    pub last_input_size: u64,
    pub pending: bool,
    pub timing_set: bool,
    pub pending_stop: bool,
    pub actions: u32,
    pub volume: f32,
    pub muted: bool,
}

/// L'état audio d'une source (les champs `audio_*` de `struct obs_source`).
pub struct SourceAudio {
    pub name: String,

    // horodatage
    pub(crate) audio_ts: u64,
    pub(crate) timing_set: bool,
    pub(crate) timing_adjust: u64,
    pub(crate) next_audio_ts_min: u64,
    pub(crate) next_audio_sys_ts_min: u64,
    pub(crate) last_sync_offset: i64,
    pub(crate) resample_offset: u64,

    // tampons (tailles en octets comme le C)
    pub(crate) input: [VecDeque<f32>; MAX_AUDIO_CHANNELS],
    pub(crate) last_input_size: usize,
    pub(crate) pending_stop: bool,
    pub(crate) audio_pending: bool,
    pub(crate) audio_is_duplicated: bool,
    /// `audio_output_buf[mix][canal]`, à plat.
    pub(crate) output: Box<[f32]>,
    /// `audio_data` : les échantillons reçus après balance et mono.
    scratch: Vec<Vec<f32>>,
    /// Pistes de `output` rendues au dernier tic (les autres valent zéro).
    pub(crate) valid_mixes: u32,

    // réglages
    pub(crate) volume: f32,
    pub(crate) user_volume: f32,
    pub(crate) muted: bool,
    pub(crate) user_muted: bool,
    pub(crate) enabled: bool,
    pub(crate) push_to_mute_enabled: bool,
    pub(crate) push_to_mute_pressed: bool,
    pub(crate) user_push_to_mute_pressed: bool,
    pub(crate) push_to_mute_delay: u64,
    pub(crate) push_to_mute_stop_time: u64,
    pub(crate) push_to_talk_enabled: bool,
    pub(crate) push_to_talk_pressed: bool,
    pub(crate) user_push_to_talk_pressed: bool,
    pub(crate) push_to_talk_delay: u64,
    pub(crate) push_to_talk_stop_time: u64,
    pub(crate) sync_offset: i64,
    pub(crate) balance: f32,
    pub(crate) force_mono: bool,
    pub(crate) mixers: u32,
    pub(crate) monitoring: MonitoringType,
    pub(crate) actions: Vec<Action>,

    // place dans l'arbre
    pub(crate) active: bool,
    pub(crate) removed: bool,

    pub(crate) capture_callbacks: Vec<AudioCaptureFn>,
}

#[inline]
fn out_index(mix: usize, ch: usize) -> usize {
    (mix * MAX_AUDIO_CHANNELS + ch) * AUDIO_OUTPUT_FRAMES
}

impl SourceAudio {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            audio_ts: 0,
            timing_set: false,
            timing_adjust: 0,
            next_audio_ts_min: 0,
            next_audio_sys_ts_min: 0,
            last_sync_offset: 0,
            resample_offset: 0,
            input: Default::default(),
            last_input_size: 0,
            pending_stop: false,
            audio_pending: false,
            audio_is_duplicated: false,
            output: vec![0.0; MAX_AUDIO_MIXES * MAX_AUDIO_CHANNELS * AUDIO_OUTPUT_FRAMES].into_boxed_slice(),
            scratch: Vec::new(),
            valid_mixes: 0,
            volume: 1.0,
            user_volume: 1.0,
            muted: false,
            user_muted: false,
            enabled: true,
            push_to_mute_enabled: false,
            push_to_mute_pressed: false,
            user_push_to_mute_pressed: false,
            push_to_mute_delay: 0,
            push_to_mute_stop_time: 0,
            push_to_talk_enabled: false,
            push_to_talk_pressed: false,
            user_push_to_talk_pressed: false,
            push_to_talk_delay: 0,
            push_to_talk_stop_time: 0,
            sync_offset: 0,
            balance: 0.5,
            force_mono: false,
            mixers: 0xFF,
            monitoring: MonitoringType::None,
            actions: Vec::new(),
            active: true,
            removed: false,
            capture_callbacks: Vec::new(),
        }
    }

    /// Octets en attente dans le premier tampon d'entrée.
    #[inline]
    pub(crate) fn input_size(&self) -> usize {
        self.input[0].len() * F
    }

    pub fn audio_ts(&self) -> u64 {
        self.audio_ts
    }

    #[doc(hidden)]
    pub fn debug_state(&self) -> DebugState {
        DebugState {
            audio_ts: self.audio_ts,
            next_audio_ts_min: self.next_audio_ts_min,
            next_audio_sys_ts_min: self.next_audio_sys_ts_min,
            timing_adjust: self.timing_adjust,
            input_size: self.input_size() as u64,
            last_input_size: self.last_input_size as u64,
            pending: self.audio_pending,
            timing_set: self.timing_set,
            pending_stop: self.pending_stop,
            actions: self.actions.len() as u32,
            volume: self.volume,
            muted: self.muted,
        }
    }

    /// Le tampon d'entrée du canal `ch`.
    #[doc(hidden)]
    pub fn debug_input(&self, ch: usize) -> Vec<f32> {
        self.input[ch].iter().copied().collect()
    }

    /// Les échantillons rendus au dernier tic, piste `mix`, canal `ch`.
    pub fn output(&self, mix: usize, ch: usize) -> &[f32] {
        static SILENCE: [f32; AUDIO_OUTPUT_FRAMES] = [0.0; AUDIO_OUTPUT_FRAMES];
        if self.valid_mixes & (1 << mix) == 0 {
            return &SILENCE;
        }
        let i = out_index(mix, ch);
        &self.output[i..i + AUDIO_OUTPUT_FRAMES]
    }

    // ------------------------------------------------------------ réglages

    /// `obs_source_set_volume` : prend effet à l'échantillon de `now`.
    pub fn set_volume(&mut self, volume: f32, now: u64) {
        self.actions.push(Action { timestamp: now, kind: ActionKind::Volume(volume) });
        self.user_volume = volume;
    }

    pub fn user_volume(&self) -> f32 {
        self.user_volume
    }

    /// `obs_source_set_muted`
    pub fn set_muted(&mut self, muted: bool, now: u64) {
        self.user_muted = muted;
        self.actions.push(Action { timestamp: now, kind: ActionKind::Mute(muted) });
    }

    pub fn user_muted(&self) -> bool {
        self.user_muted
    }

    /// Raccourci « appuyer pour couper » (`obs_source_hotkey_push_to_mute`).
    pub fn push_to_mute(&mut self, pressed: bool, now: u64) {
        self.actions.push(Action { timestamp: now, kind: ActionKind::PushToMute(pressed) });
        self.user_push_to_mute_pressed = pressed;
    }

    /// Raccourci « appuyer pour parler » (`obs_source_hotkey_push_to_talk`).
    pub fn push_to_talk(&mut self, pressed: bool, now: u64) {
        self.actions.push(Action { timestamp: now, kind: ActionKind::PushToTalk(pressed) });
        self.user_push_to_talk_pressed = pressed;
    }

    pub fn enable_push_to_mute(&mut self, enabled: bool) {
        self.push_to_mute_enabled = enabled;
    }

    pub fn enable_push_to_talk(&mut self, enabled: bool) {
        self.push_to_talk_enabled = enabled;
    }

    /// Délais de relâchement, en millisecondes.
    pub fn set_push_delays(&mut self, mute_ms: u64, talk_ms: u64) {
        self.push_to_mute_delay = mute_ms;
        self.push_to_talk_delay = talk_ms;
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Décalage de synchronisation en nanosecondes (`obs_source_set_sync_offset`).
    pub fn set_sync_offset(&mut self, offset: i64) {
        self.sync_offset = offset;
    }

    /// 0 = gauche, 0,5 = centre, 1 = droite.
    pub fn set_balance(&mut self, balance: f32) {
        self.balance = balance;
    }

    /// `OBS_SOURCE_FLAG_FORCE_MONO`
    pub fn set_force_mono(&mut self, mono: bool) {
        self.force_mono = mono;
    }

    /// Pistes où la source est mixée (bit 0 = piste 1).
    pub fn set_mixers(&mut self, mixers: u32) {
        self.mixers = mixers;
    }

    pub fn set_monitoring_type(&mut self, t: MonitoringType) {
        self.monitoring = t;
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub fn set_removed(&mut self, removed: bool) {
        self.removed = removed;
    }

    pub fn add_capture_callback(&mut self, f: AudioCaptureFn) {
        self.capture_callbacks.push(f);
    }

    // ------------------------------------------------------------ réception

    /// `obs_source_output_audio` pour du flottant planaire déjà au format
    /// de sortie : balance, mono, puis mise en tampon.
    pub fn output_audio(&mut self, fmt: &OutputFormat, planes: &[&[f32]], frames: u32, timestamp: u64, now: u64) {
        let channels = fmt.channels();
        let n = frames as usize;
        let mono_output = channels == 1;
        let balanced =
            !mono_output && fmt.speakers == SpeakerLayout::Stereo && (self.balance > 0.51 || self.balance < 0.49);
        if !balanced && (mono_output || !self.force_mono) {
            // Rien à transformer : les plans reçus vont droit au tampon.
            self.output_audio_data(fmt, &planes[..channels], frames, timestamp, now);
            return;
        }

        // copy_audio_data
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.resize_with(channels, Vec::new);
        for (ch, dst) in scratch.iter_mut().enumerate() {
            dst.clear();
            dst.extend_from_slice(&planes[ch][..n]);
        }

        if balanced {
            balance_sine_law(&mut scratch, n, self.balance);
        }
        if !mono_output && self.force_mono {
            downmix_to_mono(&mut scratch, n);
        }

        let mut refs: [&[f32]; MAX_AUDIO_CHANNELS] = [&[]; MAX_AUDIO_CHANNELS];
        for (r, s) in refs.iter_mut().zip(&scratch) {
            *r = s.as_slice();
        }
        self.output_audio_data(fmt, &refs[..channels], frames, timestamp, now);
        self.scratch = scratch;
    }

    /// `reset_audio_timing`
    fn reset_timing(&mut self, timestamp: u64, os_time: u64) {
        self.timing_set = true;
        self.timing_adjust = os_time.wrapping_sub(timestamp);
    }

    /// `reset_audio_data`
    fn reset_data(&mut self, os_time: u64) {
        for buf in &mut self.input {
            buf.clear();
        }
        self.last_input_size = 0;
        self.audio_ts = os_time;
        self.next_audio_sys_ts_min = os_time;
    }

    /// `source_output_audio_place`
    fn place(&mut self, fmt: &OutputFormat, data: &[&[f32]], frames: u32, timestamp: u64) {
        let size = frames as usize * F;
        if self.audio_ts == 0 || timestamp < self.audio_ts {
            self.reset_data(timestamp);
        }
        let placement = mul_div64(timestamp - self.audio_ts, fmt.sample_rate as u64, 1_000_000_000) as usize * F;
        if placement + size > MAX_BUF_SIZE {
            return;
        }
        let at = placement / F;
        for (ch, buf) in self.input.iter_mut().enumerate().take(fmt.channels()) {
            // deque_place : agrandi avec des zéros si besoin, puis coupé après.
            let src = &data[ch][..frames as usize];
            buf.truncate(at);
            if buf.len() < at {
                buf.resize(at, 0.0);
            }
            buf.extend(src);
        }
        self.last_input_size = 0;
    }

    /// `source_output_audio_push_back`
    fn push_back(&mut self, fmt: &OutputFormat, data: &[&[f32]], frames: u32) {
        let size = frames as usize * F;
        if self.input_size() + size > MAX_BUF_SIZE {
            return;
        }
        for (ch, buf) in self.input.iter_mut().enumerate().take(fmt.channels()) {
            buf.extend(&data[ch][..frames as usize]);
        }
        self.last_input_size = 0;
    }

    /// `source_muted`
    fn source_muted(&mut self, os_time: u64) -> bool {
        if self.push_to_mute_enabled && self.user_push_to_mute_pressed {
            self.push_to_mute_stop_time = os_time.wrapping_add(self.push_to_mute_delay.wrapping_mul(1_000_000));
        }
        if self.push_to_talk_enabled && self.user_push_to_talk_pressed {
            self.push_to_talk_stop_time = os_time.wrapping_add(self.push_to_talk_delay.wrapping_mul(1_000_000));
        }
        let ptm_active = self.user_push_to_mute_pressed || os_time < self.push_to_mute_stop_time;
        let ptt_active = self.user_push_to_talk_pressed || os_time < self.push_to_talk_stop_time;
        !self.enabled
            || self.user_muted
            || (self.push_to_mute_enabled && ptm_active)
            || (self.push_to_talk_enabled && !ptt_active)
    }

    /// `source_output_audio_data`
    fn output_audio_data(&mut self, fmt: &OutputFormat, data: &[&[f32]], frames: u32, timestamp: u64, os_time: u64) {
        let sample_rate = fmt.sample_rate;
        let mut ts = timestamp;
        let mut using_direct_ts = false;
        let mut push_back = false;

        if diff(ts, os_time) < MAX_TS_VAR {
            self.timing_adjust = 0;
            self.timing_set = true;
            using_direct_ts = true;
        }

        if !self.timing_set {
            self.reset_timing(ts, os_time);
        } else if self.next_audio_ts_min != 0 {
            let d = diff(self.next_audio_ts_min, ts);
            if d > MAX_TS_VAR && !using_direct_ts {
                // handle_ts_jump
                log::debug!(
                    "Timestamp for source '{}' jumped by '{d}', expected value {}, input value {ts}",
                    self.name,
                    self.next_audio_ts_min
                );
                self.reset_timing(ts, os_time);
                self.reset_data(os_time);
            } else if d < TS_SMOOTHING_THRESHOLD {
                ts = self.next_audio_ts_min;
            }
        }

        self.next_audio_ts_min = ts.wrapping_add(frames_to_time(sample_rate, frames as usize));
        ts = ts.wrapping_add(self.timing_adjust);

        if self.next_audio_sys_ts_min == ts {
            push_back = true;
        } else if self.next_audio_sys_ts_min != 0 {
            let d = diff(self.next_audio_sys_ts_min, ts);
            if d < TS_SMOOTHING_THRESHOLD {
                push_back = true;
            } else if d > MAX_TS_VAR {
                self.reset_timing(timestamp, os_time);
                ts = timestamp.wrapping_add(self.timing_adjust);
            }
        }

        let sync_offset = self.sync_offset;
        ts = ts.wrapping_add(sync_offset as u64);
        ts = ts.wrapping_sub(self.resample_offset);

        self.next_audio_sys_ts_min = self.next_audio_ts_min.wrapping_add(self.timing_adjust);

        if self.last_sync_offset != sync_offset {
            if self.last_sync_offset != 0 {
                push_back = false;
            }
            self.last_sync_offset = sync_offset;
        }

        if self.monitoring != MonitoringType::MonitorOnly {
            if push_back && self.audio_ts != 0 {
                self.push_back(fmt, data, frames);
            } else {
                self.place(fmt, data, frames, ts);
            }
        }

        // source_signal_audio_data : les rappels, du dernier au premier.
        let muted = self.source_muted(os_time);
        let mut cbs = std::mem::take(&mut self.capture_callbacks);
        for cb in cbs.iter_mut().rev() {
            cb(data, frames, timestamp, muted);
        }
        self.capture_callbacks = cbs;
    }

    // ------------------------------------------------------------ rendu

    /// `get_source_volume`
    fn source_volume(&mut self, os_time: u64) -> f32 {
        if self.push_to_mute_enabled && self.push_to_mute_pressed {
            self.push_to_mute_stop_time = os_time.wrapping_add(self.push_to_mute_delay.wrapping_mul(1_000_000));
        }
        if self.push_to_talk_enabled && self.push_to_talk_pressed {
            self.push_to_talk_stop_time = os_time.wrapping_add(self.push_to_talk_delay.wrapping_mul(1_000_000));
        }
        let ptm_active = self.push_to_mute_pressed || os_time < self.push_to_mute_stop_time;
        let ptt_active = self.push_to_talk_pressed || os_time < self.push_to_talk_stop_time;
        let muted = !self.enabled
            || self.muted
            || (self.push_to_mute_enabled && ptm_active)
            || (self.push_to_talk_enabled && !ptt_active);
        if muted || close(self.volume, 0.0, 0.0001) {
            return 0.0;
        }
        if close(self.volume, 1.0, 0.0001) {
            return 1.0;
        }
        self.volume
    }

    fn apply_action(&mut self, a: &Action) {
        match a.kind {
            ActionKind::Volume(v) => self.volume = v,
            ActionKind::Mute(m) => self.muted = m,
            ActionKind::PushToTalk(p) => self.push_to_talk_pressed = p,
            ActionKind::PushToMute(p) => self.push_to_mute_pressed = p,
        }
    }

    /// `apply_audio_actions` : un volume par échantillon.
    fn apply_actions(&mut self, channels: usize, sample_rate: usize) {
        let mut vol_data = [0.0f32; AUDIO_OUTPUT_FRAMES];
        let mut cur_vol = self.source_volume(self.audio_ts);
        let mut frame_num = 0;
        // Chaque action appliquée est retirée : on regarde toujours la première.
        while let Some(&action) = self.actions.first() {
            let timestamp = action.timestamp.max(self.audio_ts);
            let new_frame_num = time_to_frames(sample_rate, timestamp - self.audio_ts);
            if new_frame_num >= AUDIO_OUTPUT_FRAMES {
                break;
            }
            self.actions.remove(0);
            self.apply_action(&action);
            if new_frame_num > frame_num {
                vol_data[frame_num..new_frame_num].fill(cur_vol);
                frame_num = new_frame_num;
            }
            cur_vol = self.source_volume(timestamp);
        }
        vol_data[frame_num..].fill(cur_vol);

        // Le C multiplie aussi les pistes de la source que le moteur
        // n'utilise pas ; elles restent à zéro et ne sont pas mixées.
        for mix in 0..MAX_AUDIO_MIXES {
            if self.valid_mixes & (1 << mix) != 0 {
                for ch in 0..channels {
                    let o = out_index(mix, ch);
                    for (s, v) in self.output[o..o + AUDIO_OUTPUT_FRAMES].iter_mut().zip(&vol_data) {
                        *s *= *v;
                    }
                }
            }
        }
    }

    /// `apply_audio_volume`
    fn apply_volume(&mut self, mixers: u32, channels: usize, sample_rate: usize) {
        if let Some(first) = self.actions.first() {
            let duration = frames_to_time(sample_rate, AUDIO_OUTPUT_FRAMES);
            if first.timestamp < self.audio_ts.wrapping_add(duration) {
                self.apply_actions(channels, sample_rate);
                return;
            }
        }
        let vol = self.source_volume(self.audio_ts);
        if vol == 1.0 {
            return;
        }
        if vol == 0.0 || mixers == 0 {
            self.valid_mixes = 0;
            return;
        }
        for mix in 0..MAX_AUDIO_MIXES {
            if self.valid_mixes & (1 << mix) != 0 {
                // multiply_output_audio : les `channels` premiers canaux, à la suite.
                let o = out_index(mix, 0);
                for s in &mut self.output[o..o + AUDIO_OUTPUT_FRAMES * channels] {
                    *s *= vol;
                }
            }
        }
    }

    /// `obs_source_audio_render` pour une entrée (`process_audio_source_tick`).
    pub(crate) fn render(&mut self, mixers: u32, channels: usize, sample_rate: usize, size: usize) {
        if self.audio_ts == 0 {
            self.audio_pending = true;
            return;
        }
        if self.input_size() < size {
            self.audio_pending = true;
            return;
        }
        // Le C copie l'entrée sur la piste 1, la recopie sur chaque piste
        // active et met les autres à zéro. Ici, seules les pistes actives
        // sont écrites ; `valid_mixes` dit lesquelles, et une piste absente
        // compte pour zéro (ajouter +0 au mixage ne change aucun bit : il
        // part de +0 et ne peut pas devenir -0).
        let n = size / F;
        let valid = self.mixers & mixers & ((1 << MAX_AUDIO_MIXES) - 1);
        let first = valid.trailing_zeros() as usize;
        if valid != 0 {
            for ch in 0..channels {
                let o = out_index(first, ch);
                let (a, b) = self.input[ch].as_slices();
                let la = a.len().min(n);
                self.output[o..o + la].copy_from_slice(&a[..la]);
                self.output[o + la..o + n].copy_from_slice(&b[..n - la]);
            }
            for mix in first + 1..MAX_AUDIO_MIXES {
                if valid & (1 << mix) != 0 {
                    let (src, dst) = (out_index(first, 0), out_index(mix, 0));
                    self.output.copy_within(src..src + n * channels, dst);
                }
            }
        }
        self.valid_mixes = valid;
        self.apply_volume(mixers, channels, sample_rate);
        self.audio_pending = false;
    }

    /// Retire `bytes` octets en tête des `channels` premiers tampons.
    pub(crate) fn pop_front(&mut self, channels: usize, bytes: usize) {
        for buf in self.input.iter_mut().take(channels) {
            let n = (bytes / F).min(buf.len());
            buf.drain(..n);
        }
    }
}

/// `process_audio_balancing`, loi du sinus. Tout est en `float` : dans
/// libobs, `M_PI` est un `float` (`graphics/math-defs.h`).
fn balance_sine_law(data: &mut [Vec<f32>], frames: usize, balance: f32) {
    let half_pi = std::f32::consts::PI / 2.0;
    let (gl, gr) = (((1.0 - balance) * half_pi).sin(), (balance * half_pi).sin());
    let (l, rest) = data.split_at_mut(1);
    for (a, b) in l[0][..frames].iter_mut().zip(rest[0][..frames].iter_mut()) {
        *a *= gl;
        *b *= gr;
    }
}

/// `downmix_to_mono_planar`
fn downmix_to_mono(data: &mut [Vec<f32>], frames: usize) {
    let channels = data.len();
    let inv = 1.0f32 / channels as f32;
    let (first, rest) = data.split_at_mut(1);
    for ch in rest.iter() {
        for (a, b) in first[0][..frames].iter_mut().zip(&ch[..frames]) {
            *a += *b;
        }
    }
    for a in &mut first[0][..frames] {
        *a *= inv;
    }
    for ch in rest.iter_mut() {
        ch[..frames].copy_from_slice(&first[0][..frames]);
    }
}
