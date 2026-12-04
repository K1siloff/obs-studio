//! Parité du moteur audio avec libobs (`obs-audio.c`, `media-io/audio-io.c`
//! et l'audio d'`obs-source.c`, compilés tels quels) : mêmes événements des
//! deux côtés, puis, après chaque tic, mêmes sorties sur chaque piste (au
//! bit près, bornées et non bornées), même tampon global, même état de
//! chaque source.
//!
//! `PARITY_AUDIO` : nombre de scénarios (300 par défaut), de 150 tics.

use obs_audio::{
    Audio, AudioInfo, AudioSource, ManualClock, MonitoringType, SpeakerLayout, format::audio_frames_to_ns,
};
use obs_bench::c::CAudio;
use std::sync::{Arc, Mutex};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, per_mille: u64) -> bool {
        self.below(1000) < per_mille
    }
    fn float(&mut self) -> f32 {
        (self.below(1 << 24) as f32 / (1 << 24) as f32) * 2.0 - 1.0
    }
}

type Captures = Arc<Mutex<Vec<(usize, bool, u64, Vec<f32>)>>>;

#[derive(Clone, Copy)]
enum Timing {
    /// Horodatages proches de l'horloge (pris tels quels).
    Direct,
    /// Horloge d'un périphérique, décalée (recalée par `timing_adjust`).
    Device(u64),
}

struct Src {
    r: AudioSource,
    c: i32,
    timing: Timing,
    /// Prochain horodatage, dans l'horloge de la source.
    next_ts: u64,
    /// Échantillons à produire d'avance (latence).
    lead_ns: u64,
    stalled: u32,
}

fn same_f32(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()))
}

static STATS: Mutex<[u64; 6]> = Mutex::new([0; 6]);

fn scenario(seed: u64, ticks: usize) -> (usize, usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let rate: usize = if rng.chance(700) { 48_000 } else { 44_100 };
    let speakers = match rng.below(10) {
        0 => SpeakerLayout::Mono,
        1 => SpeakerLayout::FivePointOne,
        2 => SpeakerLayout::SevenPointOne,
        _ => SpeakerLayout::Stereo,
    };
    let channels = speakers.channels();
    let max_ms = match rng.below(4) {
        0 => 0,
        1 => 200,
        2 => 500,
        _ => 960,
    };
    let fixed = rng.chance(150);
    let info = AudioInfo { sample_rate: rate, speakers, max_buffering_ms: max_ms, fixed_buffering: fixed };
    let max_ticks = if max_ms == 0 { 45 } else { (max_ms as usize * rate / 1000 / 1024) as u32 };

    let clock = Arc::new(ManualClock::default());
    let audio = Audio::new(info, clock.clone());
    let mut c = CAudio::new(rate as u32, speakers.to_int(), max_ticks, fixed, channels);

    let t0: u64 = 1_000_000_000_000 + rng.below(1_000_000_000);
    clock.set(t0);
    c.set_time(t0);

    // sorties
    let captures: Captures = Arc::default();
    let mut connected = Vec::new();
    for mix in 0..6 {
        for clip in [false, true] {
            if rng.chance(if mix == 0 { 700 } else { 250 }) {
                assert!(c.connect(mix, clip));
                let cap = captures.clone();
                audio.connect(
                    mix,
                    clip,
                    Box::new(move |m, planes, ts| {
                        let data: Vec<f32> = planes.iter().flat_map(|p| p.iter().copied()).collect();
                        cap.lock().unwrap().push((m, clip, ts, data));
                    }),
                );
                connected.push((mix, clip));
            }
        }
    }

    // sources
    let n_sources = 1 + rng.below(5) as usize;
    let mut srcs = Vec::new();
    for i in 0..n_sources {
        let name = format!("source {i}");
        let r = audio.create_source(&name);
        let cs = c.create_source(&name);
        let timing = if rng.chance(500) { Timing::Direct } else { Timing::Device(rng.below(1 << 50) + 1) };
        let lead_ns = rng.below(60_000_000);
        let next_ts = match timing {
            Timing::Direct => t0 - lead_ns.min(t0),
            Timing::Device(base) => base,
        };
        srcs.push(Src { r, c: cs, timing, next_ts, lead_ns, stalled: 0 });
    }
    // canaux de sortie : les sources racines (les autres sont rendues sans être mixées)
    for (i, s) in srcs.iter().enumerate() {
        if rng.chance(800) {
            let ch = 1 + i as u32;
            audio.set_output_channel(ch as usize, Some(&s.r));
            c.set_channel(ch, Some(s.c));
        }
    }

    let frame_choices = [1024u32, 480, 441, 960, 256, 2048, 1, 333, 4096];
    let mut prev_time = t0;
    let mut produced_time = vec![t0; n_sources];
    let mut outputs = 0;

    for k in 0..ticks {
        let audio_time = t0 + audio_frames_to_ns(rate, 1024 * (k as u64 + 1));
        let mut now = prev_time;

        // événements entre deux tics, à des instants croissants
        let events = rng.below(8);
        for _ in 0..events {
            now += rng.below((audio_time - now).max(1) / 2 + 1);
            clock.set(now);
            c.set_time(now);
            let i = rng.below(n_sources as u64) as usize;
            let s = &srcs[i];
            match rng.below(100) {
                0..=4 => {
                    let v = match rng.below(4) {
                        0 => 0.0,
                        1 => 1.0,
                        2 => 1.00005,
                        _ => rng.float().abs() * 2.0,
                    };
                    s.r.set_volume(v);
                    c.set_volume(s.c, v);
                }
                5..=7 => {
                    let m = rng.chance(500);
                    s.r.set_muted(m);
                    c.set_muted(s.c, m);
                }
                8..=10 => {
                    let p = rng.chance(500);
                    s.r.push_to_mute(p);
                    c.push_to_mute(s.c, p);
                }
                11..=13 => {
                    let p = rng.chance(500);
                    s.r.push_to_talk(p);
                    c.push_to_talk(s.c, p);
                }
                14 => {
                    let e = rng.chance(500);
                    s.r.lock().enable_push_to_mute(e);
                    c.enable_push_to_mute(s.c, e);
                }
                15 => {
                    let e = rng.chance(500);
                    s.r.lock().enable_push_to_talk(e);
                    c.enable_push_to_talk(s.c, e);
                }
                16 => {
                    let (a, b) = (rng.below(400), rng.below(400));
                    s.r.lock().set_push_delays(a, b);
                    c.set_push_delays(s.c, a, b);
                }
                17 => {
                    let e = rng.chance(800);
                    s.r.lock().set_enabled(e);
                    c.set_enabled(s.c, e);
                }
                18 => {
                    let o = (rng.below(400_000_000) as i64) - 200_000_000;
                    s.r.lock().set_sync_offset(o);
                    c.set_sync_offset(s.c, o);
                }
                19..=20 => {
                    let b = match rng.below(3) {
                        0 => 0.5,
                        1 => rng.float().abs(),
                        _ => 0.505,
                    };
                    s.r.lock().set_balance(b);
                    c.set_balance(s.c, b);
                }
                21 => {
                    let m = rng.chance(500);
                    s.r.lock().set_force_mono(m);
                    c.set_force_mono(s.c, m);
                }
                22 => {
                    let m = rng.below(64) as u32 | if rng.chance(500) { 0xC0 } else { 0 };
                    s.r.lock().set_mixers(m);
                    c.set_mixers(s.c, m);
                }
                23 => {
                    let t = rng.below(3) as i32;
                    let mt = match t {
                        0 => MonitoringType::None,
                        1 => MonitoringType::MonitorOnly,
                        _ => MonitoringType::MonitorAndOutput,
                    };
                    s.r.lock().set_monitoring_type(mt);
                    c.set_monitoring_type(s.c, t);
                }
                24 => {
                    let a = rng.chance(850);
                    s.r.lock().set_active(a);
                    c.set_active(s.c, a);
                }
                _ => {}
            }
        }

        // production des échantillons
        for (i, s) in srcs.iter_mut().enumerate() {
            if s.stalled > 0 {
                s.stalled -= 1;
                produced_time[i] = audio_time;
                continue;
            }
            if rng.chance(15) {
                s.stalled = 1 + rng.below(60) as u32;
            }
            let target = audio_time + s.lead_ns;
            let mut guard = 0;
            while produced_time[i] < target && guard < 40 {
                guard += 1;
                let frames = frame_choices[rng.below(frame_choices.len() as u64) as usize];
                // perturbations de l'horodatage
                let mut ts = s.next_ts;
                match rng.below(1000) {
                    0..=19 => ts = ts.wrapping_add(rng.below(5_000_000)),
                    20..=29 => ts = ts.saturating_sub(rng.below(5_000_000)),
                    30..=32 => ts = ts.wrapping_add(100_000_000 + rng.below(400_000_000)),
                    33..=34 => ts = ts.saturating_sub(200_000_000),
                    35 => ts = ts.wrapping_add(3_000_000_000 + rng.below(10_000_000_000)),
                    36 => ts = 0,
                    _ => {}
                }
                let d = audio_frames_to_ns(rate, frames as u64);
                s.next_ts = ts.wrapping_add(d);
                produced_time[i] += d;
                if let Timing::Direct = s.timing {
                    // l'horloge directe suit l'horloge du système
                }
                let planes: Vec<Vec<f32>> = (0..channels)
                    .map(|_| (0..frames).map(|_| if rng.chance(1) { f32::NAN } else { rng.float() * 1.4 }).collect())
                    .collect();
                let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
                s.r.output_audio(&refs, frames, ts);
                c.output(s.c, &refs, frames, ts);
            }
        }

        // tic
        clock.set(audio_time);
        c.set_time(audio_time);
        captures.lock().unwrap().clear();
        audio.tick(audio_time, prev_time);
        c.tick(audio_time, prev_time);
        prev_time = audio_time;

        let ctx = format!("graine {seed}, tic {k}");
        let got = captures.lock().unwrap().clone();
        for &(mix, clip) in &connected {
            let (calls, cts, cdata) = c.capture(mix, clip);
            let r: Vec<_> = got.iter().filter(|(m, cl, _, _)| *m == mix && *cl == clip).collect();
            assert_eq!(r.len() as u32, calls, "{ctx} : appels piste {mix} ({clip})");
            if let Some((_, _, rts, rdata)) = r.first() {
                assert_eq!(*rts, cts, "{ctx} : horodatage piste {mix}");
                if !same_f32(rdata, &cdata) {
                    let bad: Vec<_> = rdata
                        .iter()
                        .zip(&cdata)
                        .enumerate()
                        .filter(|(_, (x, y))| x.to_bits() != y.to_bits() && !(x.is_nan() && y.is_nan()))
                        .take(5)
                        .map(|(i, (x, y))| format!("[{i}] rust {x:e} c {y:e}"))
                        .collect();
                    let n = rdata
                        .iter()
                        .zip(&cdata)
                        .filter(|(x, y)| x.to_bits() != y.to_bits() && !(x.is_nan() && y.is_nan()))
                        .count();
                    panic!("{ctx} : échantillons piste {mix} ({clip}) : {n} écarts {bad:?}");
                }
                outputs += 1;
            }
        }
        let b = audio.buffering();
        let (total, wait, buffered) = c.core_state();
        assert_eq!(
            (b.total_ticks, b.wait_ticks, b.pending_timestamps as u64),
            (total, wait, buffered),
            "{ctx} : tampon"
        );
        {
            let mut st = STATS.lock().unwrap();
            st[0] += u64::from(total > 0);
            st[1] += u64::from(total as u32 == max_ticks);
            st[2] += u64::from(wait > 0);
        }
        for (i, s) in srcs.iter().enumerate() {
            let cs = c.source_state(s.c);
            let g = s.r.lock();
            let rs = g.debug_state();
            let as_c = obs_bench::c::AuState {
                audio_ts: rs.audio_ts,
                next_audio_ts_min: rs.next_audio_ts_min,
                next_audio_sys_ts_min: rs.next_audio_sys_ts_min,
                timing_adjust: rs.timing_adjust,
                input_size: rs.input_size,
                last_input_size: rs.last_input_size,
                pending: rs.pending as u32,
                timing_set: rs.timing_set as u32,
                pending_stop: rs.pending_stop as u32,
                actions: rs.actions,
                volume: rs.volume,
                muted: rs.muted as u32,
            };
            assert_eq!(as_c, cs, "{ctx} : source {i}");
            {
                let mut st = STATS.lock().unwrap();
                st[3] += u64::from(cs.pending != 0);
                st[4] += u64::from(cs.audio_ts == 0 && cs.input_size > 0);
                st[5] += u64::from(cs.pending_stop != 0);
            }
            if k % 25 == 0 {
                for ch in 0..channels {
                    assert!(same_f32(&g.debug_input(ch), &c.source_input(s.c, ch)), "{ctx} : tampon de la source {i}");
                }
            }
        }
    }
    (ticks, outputs)
}

#[test]
fn scenarios_aleatoires() {
    let n: u64 = std::env::var("PARITY_AUDIO").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let (mut ticks, mut outputs) = (0, 0);
    for seed in 1..=n {
        let (t, o) = scenario(seed, 150);
        ticks += t;
        outputs += o;
    }
    eprintln!("audio : {n} scénarios, {ticks} tics, {outputs} sorties comparées au bit près");
    let st = STATS.lock().unwrap();
    eprintln!(
        "couverture : tampon actif {} tics, au maximum {}, attente {}, sources en attente {}, sans horodatage avec données {}, arrêt supposé {}",
        st[0], st[1], st[2], st[3], st[4], st[5]
    );
}

#[test]
fn gains_de_balance() {
    let mut bad = 0;
    let mut first = Vec::new();
    for i in 0..=100_000u32 {
        let b = i as f32 / 100_000.0;
        let (cl, cr) = obs_bench::c::balance_gains(b);
        let half_pi = std::f32::consts::PI / 2.0;
        let l = ((1.0f32 - b) * half_pi).sin();
        let r = (b * half_pi).sin();
        if l.to_bits() != cl.to_bits() || r.to_bits() != cr.to_bits() {
            bad += 1;
            if first.len() < 5 {
                first.push(format!("{b}: rust ({l:e},{r:e}) c ({cl:e},{cr:e}) arg {:e}", b * half_pi));
            }
        }
    }
    assert_eq!(bad, 0, "{first:?}");
}
