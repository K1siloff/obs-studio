//! Écoute des sources (`audio-monitoring/monitoring-mix.c` et
//! `win32/wasapi-output.c`) : le son de chaque source écoutée, après ses
//! filtres, au volume de son curseur (la sourdine ne coupe pas l'écoute,
//! comme dans libobs), mélangé et borné à ±1, part vers le périphérique
//! d'écoute du profil (`[Audio] MonitoringDeviceId`).
//!
//! Une capture de sortie audio du périphérique d'écoute n'est pas écoutée
//! (`OBS_SOURCE_DO_NOT_SELF_MONITOR`) ; quand elle est active et non
//! coupée, les sources écoutées quittent les pistes qu'elle alimente
//! (déduplication de libobs, voir [`crate::mixbus::Bus::set_dedup`]).

use crate::App;
use crate::audio::Strip;
use crate::mixbus::{self, InputCfg};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::time::{Duration, Instant};

/// Réserve avant de jouer, pour absorber l'irrégularité des captures.
const PRIME_MS: usize = 30;
/// Capture de sortie audio (`OBS_SOURCE_DO_NOT_SELF_MONITOR`).
const OUTPUT_CAPTURE: &str = "wasapi_output_capture";

#[derive(Default)]
pub struct Monitor {
    stream: Option<cpal::Stream>,
    /// Périphérique ouvert (identifiant du profil).
    device: Option<String>,
    /// Identifiant du périphérique par défaut, relu toutes les deux secondes.
    default_id: Option<(Instant, String)>,
    /// Dernier échec d'ouverture, pour ne pas réessayer à chaque image.
    failed: Option<(Instant, String)>,
}

impl Monitor {
    /// `get_default_id`, gardé deux secondes.
    fn default_id(&mut self) -> String {
        if let Some((t, id)) = &self.default_id
            && t.elapsed() < Duration::from_secs(2)
        {
            return id.clone();
        }
        let id = cpal::default_host()
            .default_output_device()
            .and_then(|d| d.id().ok())
            .map(|id| id.id().to_string())
            .unwrap_or_default();
        self.default_id = Some((Instant::now(), id.clone()));
        id
    }

    /// `devices_match` : « default » désigne le périphérique par défaut.
    pub fn devices_match(&mut self, a: &str, b: &str) -> bool {
        let a = if a == "default" { self.default_id() } else { a.to_owned() };
        let b = if b == "default" { self.default_id() } else { b.to_owned() };
        !a.is_empty() && a == b
    }

    fn close(&mut self) {
        self.stream = None;
        self.device = None;
        mixbus::monitor().stop();
    }

    /// Ouvre le périphérique d'écoute : le mélange d'écoute prend sa
    /// fréquence et ses canaux (le rééchantillonnage des sources y mène).
    fn open(&mut self, id: &str) -> Result<(), String> {
        let host = cpal::default_host();
        let device = if id.is_empty() || id == "default" {
            host.default_output_device()
        } else {
            host.output_devices().ok().and_then(|mut it| it.find(|d| d.id().is_ok_and(|d| d.id() == id)))
        }
        .ok_or("périphérique d'écoute absent")?;
        let config = device.default_output_config().map_err(|e| format!("format inconnu : {e}"))?;
        if config.sample_format() != cpal::SampleFormat::F32 {
            return Err(format!("échantillons {} : seul le flottant est écrit", config.sample_format()));
        }
        let rate = config.sample_rate();
        let ch = config.channels() as usize;
        let bus = mixbus::monitor().clone();
        bus.start(rate, ch.min(8), 500, crate::encoder_props::obs_bin_dir());
        let prime = rate as usize * PRIME_MS / 1000;
        let mut primed = false;
        let stream = device
            .build_output_stream(
                config.into(),
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    let frames = data.len() / ch.max(1);
                    if !primed {
                        if bus.max_queued() < prime {
                            data.fill(0.0);
                            return;
                        }
                        primed = true;
                    }
                    let mix = bus.pull(frames);
                    if bus.max_queued() == 0 {
                        primed = false;
                    }
                    // `monitoring_mix_clamp`.
                    for (f, out) in data.chunks_exact_mut(ch).enumerate() {
                        for (c, o) in out.iter_mut().enumerate() {
                            let s = mix[0].get(c.min(mix[0].len() - 1)).map_or(0.0, |p| p[f]);
                            *o = if s.is_nan() { 0.0 } else { s.clamp(-1.0, 1.0) };
                        }
                    }
                },
                |_| {},
                None,
            )
            .map_err(|e| format!("ouverture impossible : {e}"))?;
        stream.play().map_err(|e| format!("lecture impossible : {e}"))?;
        self.stream = Some(stream);
        self.device = Some(id.to_owned());
        Ok(())
    }

    /// Une image : sources écoutées, périphérique, déduplication.
    /// `extra` : sources sans tranche écoutées (vidéos des stingers en
    /// cours, volume 1).
    pub fn tick(&mut self, device_id: &str, strips: &[Strip], extra: &[String]) {
        let mut listened: Vec<&Strip> = Vec::new();
        let mut dup: Option<(String, u32)> = None;
        for s in strips {
            let self_capture = s.kind == OUTPUT_CAPTURE && self.devices_match(&s.device, device_id);
            if self_capture {
                // `should_silence_monitored_source` : active, non coupée.
                if s.is_live() && !s.muted && s.fader.mul() > 0.0001 {
                    dup = Some((s.uuid.clone(), s.props.mixers));
                }
                continue;
            }
            if s.props.monitoring && s.is_live() {
                listened.push(s);
            }
        }
        mixbus::global().set_dedup(dup);
        if listened.is_empty() && extra.is_empty() {
            if self.stream.is_some() {
                self.close();
            }
            return;
        }
        if self.device.as_deref() != Some(device_id) {
            self.close();
            if self.failed.as_ref().is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(5)) {
                return;
            }
            if let Err(e) = self.open(device_id) {
                log::warn!("Audio monitoring: {e}");
                self.failed = Some((Instant::now(), e));
                mixbus::monitor().stop();
                return;
            }
            self.failed = None;
        }
        let bus = mixbus::monitor();
        for s in &listened {
            // `user_volume` : le curseur, sourdine ignorée.
            bus.set_input(&s.uuid, InputCfg { gain: s.fader.mul(), mixers: 1, ..InputCfg::default() });
        }
        for u in extra {
            bus.set_input(u, InputCfg { mixers: 1, ..InputCfg::default() });
        }
        bus.retain(|u| listened.iter().any(|s| s.uuid == u) || extra.iter().any(|e| e == u));
    }
}

impl App {
    /// `video_tick` des filtres audio : la chaîne latérale d'un compresseur
    /// cherche sa source par son nom (`obs_get_source_by_name`).
    pub(crate) fn audio_filters_tick(&mut self) {
        let names: Vec<(String, String)> = match &self.loaded {
            Ok(l) => l
                .sources
                .iter()
                .chain(l.scenes.iter().map(|(s, _)| s))
                .chain(l.globals.iter().map(|(_, s)| s))
                .map(|s| (s.name.clone(), s.uuid.clone()))
                .collect(),
            Err(_) => Vec::new(),
        };
        obs_audio::filters::set_source_names(names);
        for s in &self.strips {
            s.chain.lock().unwrap_or_else(|e| e.into_inner()).video_tick();
        }
    }

    pub(crate) fn monitor_tick(&mut self) {
        let id = self.profile.as_ref().map_or("default", |p| p.monitor_id.as_str()).to_owned();
        let extra: Vec<String> = self
            .video
            .as_ref()
            .map(|v| v.stinger_audio())
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, monitored, playing)| *monitored && *playing)
            .map(|(u, _, _)| u)
            .collect();
        self.monitor.tick(&id, &self.strips, &extra);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaut_et_identifiants() {
        let mut m = Monitor { default_id: Some((Instant::now(), "{casque}".into())), ..Monitor::default() };
        assert!(m.devices_match("default", "{casque}"));
        assert!(m.devices_match("{casque}", "default"));
        assert!(m.devices_match("default", "default"));
        assert!(!m.devices_match("{hp}", "default"));
        // Sans périphérique par défaut connu, rien ne correspond.
        m.default_id = Some((Instant::now(), String::new()));
        assert!(!m.devices_match("default", "default"));
    }

    /// Le périphérique par défaut s'ouvre et consomme le mélange d'écoute
    /// à son rythme (du silence : rien ne s'entend).
    #[test]
    fn sortie_consomme_le_melange() {
        if cpal::default_host().default_output_device().is_none() {
            return;
        }
        let mut m = Monitor::default();
        m.open("default").expect("ouverture");
        let bus = mixbus::monitor();
        bus.set_input("essai", InputCfg { mixers: 1, ..InputCfg::default() });
        // 400 ms de silence d'un coup, à 48 kHz stéréo.
        bus.push("essai", &[vec![0.0; 19200], vec![0.0; 19200]], 19200, 48000, false);
        let before = bus.max_queued();
        assert!(before > 0);
        std::thread::sleep(Duration::from_millis(300));
        let after = bus.max_queued();
        assert!(after < before, "{before} -> {after}");
        m.close();
    }
}
