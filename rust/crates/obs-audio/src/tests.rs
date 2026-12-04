use crate::*;
use std::sync::{Arc, Mutex};

type Captures<T> = Arc<Mutex<Vec<(T, Vec<f32>)>>>;

fn engine() -> (Audio, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::default());
    (Audio::new(AudioInfo::default(), clock.clone()), clock)
}

#[test]
fn une_source_passe_telle_quelle() {
    let (audio, clock) = engine();
    let t0 = 10_000_000_000u64;
    clock.set(t0);
    let mic = audio.create_source("Micro");
    audio.set_output_channel(3, Some(&mic));
    let got: Captures<u64> = Arc::default();
    let g = got.clone();
    audio.connect(0, false, Box::new(move |_, planes, ts| g.lock().unwrap().push((ts, planes[0].to_vec()))));

    let samples: Vec<f32> = (0..4096).map(|i| ((i as f32) * 0.01).sin() * 0.5).collect();
    let step = format::audio_frames_to_ns(48_000, 1024);
    mic.output_audio(&[&samples, &samples], 4096, t0);
    for k in 0..4 {
        let t = t0 + step * (k + 1);
        clock.set(t);
        audio.tick(t, t - step);
    }
    let got = got.lock().unwrap();
    assert_eq!(got.len(), 4);
    for (k, (ts, data)) in got.iter().enumerate() {
        assert_eq!(*ts, t0 + step * k as u64);
        assert_eq!(data[..], samples[k * 1024..(k + 1) * 1024]);
    }
}

#[test]
fn volume_sourdine_et_bornes() {
    let (audio, clock) = engine();
    let t0 = 10_000_000_000u64;
    clock.set(t0);
    let s = audio.create_source("Bureau");
    audio.set_output_channel(1, Some(&s));
    let got: Captures<bool> = Arc::default();
    for clip in [false, true] {
        let g = got.clone();
        audio.connect(0, clip, Box::new(move |_, planes, _| g.lock().unwrap().push((clip, planes[0].to_vec()))));
    }
    s.set_volume(4.0);
    let loud = vec![0.5f32; 1024];
    s.output_audio(&[&loud, &loud], 1024, t0);
    let step = format::audio_frames_to_ns(48_000, 1024);
    clock.set(t0 + step);
    audio.tick(t0 + step, t0);
    let got = std::mem::take(&mut *got.lock().unwrap());
    let clamped = got.iter().find(|(c, _)| !c).unwrap();
    let raw = got.iter().find(|(c, _)| *c).unwrap();
    assert!(clamped.1.iter().all(|&v| v == 1.0));
    assert!(raw.1.iter().all(|&v| v == 2.0));

    s.set_muted(true);
    s.output_audio(&[&loud, &loud], 1024, t0 + step);
    clock.set(t0 + 2 * step);
    audio.tick(t0 + 2 * step, t0 + step);
    assert!(s.lock().output(0, 0).iter().all(|&v| v == 0.0));
}

#[test]
fn decibels() {
    assert_eq!(mul_to_db(0.0), f32::NEG_INFINITY);
    assert_eq!(db_to_mul(f32::NEG_INFINITY), 0.0);
    assert!((db_to_mul(-6.0) - 0.501_187_2).abs() < 1e-6);
    assert!((mul_to_db(0.5) + 6.020_6).abs() < 1e-3);
}
