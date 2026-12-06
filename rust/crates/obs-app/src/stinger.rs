//! Transition « Stinger » (`transition-stinger.c` d'obs-transitions) : une
//! vidéo privée (source « Média » en mode stinger, image d'attente
//! préchargée) joue par-dessus la bascule de A vers B au point de
//! transition, ou mêle A et B par son cache de piste ; sa durée est celle
//! de la vidéo plus 250 ms (`obs_transition_enable_fixed`). Son son part
//! dans les pistes, et vers l'écoute si on le demande ; A et B suivent la
//! courbe choisie (fondu sortant puis entrant, ou fondu enchaîné).

use crate::media::{MediaSource, MediaState};
use obs_data::Data;
use std::path::PathBuf;
use std::sync::Arc;

/// `TIMING_FRAME` : point de transition en images.
const TIMING_FRAME: i64 = 1;

/// `enum matte_layout`.
pub(crate) const MATTE_LAYOUT_HORIZONTAL: i64 = 0;
pub(crate) const MATTE_LAYOUT_VERTICAL: i64 = 1;
pub(crate) const MATTE_LAYOUT_SEPARATE_FILE: i64 = 2;
pub(crate) const MATTE_LAYOUT_MASK: i64 = 3;

/// `FADE_STYLE_CROSS_FADE`.
const FADE_STYLE_CROSS_FADE: i64 = 1;

/// Une transition stinger (`struct stinger_info`).
pub(crate) struct Stinger {
    /// Nom de la transition (la vidéo s'appelle « <nom> (Stinger) »).
    name: String,
    /// Identifiant de la vidéo privée (son, raccourcis).
    pub uuid: String,
    bin: Option<PathBuf>,
    pub media: MediaSource,
    /// Cache de piste d'un fichier séparé.
    pub matte: Option<MediaSource>,
    /// Réglages appliqués (`stinger_update` quand ils changent).
    settings: Option<Data>,
    duration_ns: u64,
    duration_frames: u64,
    transition_point_ns: u64,
    transition_point_frame: u64,
    pub transition_point: f32,
    transition_a_mul: f32,
    transition_b_mul: f32,
    pub transitioning: bool,
    transition_point_is_frame: bool,
    pub monitoring: bool,
    cross_fade: bool,
    pub track_matte_enabled: bool,
    pub matte_layout: i64,
    pub matte_width_factor: f32,
    pub matte_height_factor: f32,
    pub invert_matte: bool,
    pub do_texrender: bool,
    pub matte_rendered: bool,
    /// `obs_transition_enable_fixed` : durée fixe, en millisecondes.
    pub fixed_ms: u32,
    /// Son de la vidéo vers les pistes (stingers du programme et des
    /// éléments ; pas ceux de l'aperçu des propriétés).
    feed: Option<Arc<crate::audio::Feed>>,
    /// Dernière image d'interface où elle a servi.
    pub seen: u64,
}

/// `obs_source_add_active_child` : la vidéo s'affiche et s'active.
fn add_active_child(m: &mut MediaSource) {
    m.showing = true;
    if !m.active {
        m.active = true;
        m.activate();
    }
}

/// `obs_source_remove_active_child`.
fn remove_active_child(m: &mut MediaSource) {
    if m.active {
        m.active = false;
        m.deactivate();
    }
    m.showing = false;
}

/// Procédure `restart` de la source média (`restart_hotkey`).
fn restart_proc(m: &mut MediaSource) {
    if m.showing {
        m.media_restart();
    }
}

/// Réglages d'une vidéo privée, complétés comme par
/// `obs_source_create_private` (valeurs par défaut de la source média).
fn media_settings(mut s: Data) -> Data {
    crate::props::defaults("ffmpeg_source", (1920, 1080), &mut s);
    s
}

/// `calc_fade`
fn calc_fade(t: f32, mul: f32) -> f32 {
    let t = t * mul;
    if t > 1.0 { 1.0 } else { t }
}

impl Stinger {
    /// `stinger_create` : `audio` donne au son de la vidéo sa voie vers
    /// les pistes (`output_channels` du profil).
    pub(crate) fn new(uuid: &str, name: &str, bin: Option<PathBuf>, settings: &Data, audio: Option<usize>) -> Self {
        let mut s = Self {
            name: name.to_owned(),
            uuid: uuid.to_owned(),
            bin: bin.clone(),
            media: MediaSource::new(uuid, &format!("{name} (Stinger)"), bin),
            matte: None,
            settings: None,
            duration_ns: 0,
            duration_frames: 0,
            transition_point_ns: 0,
            transition_point_frame: 0,
            transition_point: 0.0,
            transition_a_mul: 0.0,
            transition_b_mul: 0.0,
            transitioning: false,
            transition_point_is_frame: false,
            monitoring: false,
            cross_fade: false,
            track_matte_enabled: false,
            matte_layout: 0,
            matte_width_factor: 1.0,
            matte_height_factor: 1.0,
            invert_matte: false,
            do_texrender: false,
            matte_rendered: false,
            // `obs_transition_enable_fixed(s->source, true, 0)`.
            fixed_ms: 0,
            feed: audio.map(|ch| crate::audio::private_feed(uuid, ch)),
            seen: 0,
        };
        s.update(settings);
        s
    }

    pub(crate) fn settings(&self) -> Option<&Data> {
        self.settings.as_ref()
    }

    /// `stinger_update` (réglages complétés de `stinger_defaults`).
    pub(crate) fn update(&mut self, settings: &Data) {
        let mut st = settings.clone();
        crate::props_transitions::defaults("obs_stinger_transition", &mut st);
        let path = st.get_string("path");
        let mut ms = Data::new();
        ms.set_string("local_file", path);
        ms.set_bool("hw_decode", st.get_bool("hw_decode"));
        ms.set_bool("looping", false);
        ms.set_bool("full_decode", st.get_bool("preload"));
        ms.set_bool("is_stinger", true);
        // Valeur d'avant ce changement, comme dans le C.
        ms.set_bool("is_track_matte", self.track_matte_enabled);

        if self.transitioning {
            remove_active_child(&mut self.media);
        }
        // Nouvelle vidéo privée (`obs_source_create_private`).
        self.media = MediaSource::new(&self.uuid, &format!("{} (Stinger)", self.name), self.bin.clone());
        self.media.update(&media_settings(ms));
        if self.transitioning {
            add_active_child(&mut self.media);
        }

        let point = st.get_int("transition_point");
        self.transition_point_is_frame = st.get_int("tp_type") == TIMING_FRAME;
        if self.transition_point_is_frame {
            self.transition_point_frame = point as u64;
        } else {
            self.transition_point_ns = point.wrapping_mul(1_000_000) as u64;
        }

        self.track_matte_enabled = st.get_bool("track_matte_enabled");
        self.matte_layout = st.get_int("track_matte_layout");
        self.matte_width_factor = if self.matte_layout == MATTE_LAYOUT_HORIZONTAL { 2.0 } else { 1.0 };
        self.matte_height_factor = if self.matte_layout == MATTE_LAYOUT_VERTICAL { 2.0 } else { 1.0 };
        self.invert_matte = st.get_bool("invert_matte");
        self.do_texrender = self.track_matte_enabled && self.matte_layout < MATTE_LAYOUT_SEPARATE_FILE;

        if let Some(mut m) = self.matte.take()
            && self.transitioning
        {
            remove_active_child(&mut m);
        }
        if self.track_matte_enabled && self.matte_layout == MATTE_LAYOUT_SEPARATE_FILE {
            let mut tm = Data::new();
            tm.set_string("local_file", st.get_string("track_matte_path"));
            tm.set_bool("looping", false);
            // Source privée sans nom ; son coupé (jamais de voie audio).
            let mut m = MediaSource::new(&format!("{}\u{0}cache", self.uuid), "", self.bin.clone());
            m.update(&media_settings(tm));
            if self.transitioning {
                add_active_child(&mut m);
            }
            self.matte = Some(m);
        }

        self.monitoring = st.get_bool("enable_monitoring");
        self.cross_fade = st.get_int("audio_fade_style") == FADE_STYLE_CROSS_FADE;
        self.settings = Some(settings.clone());
    }

    /// `stinger_transition_start` : durée fixe calculée (vidéo + 250 ms,
    /// ou celle du cache s'il est plus long), point de transition, vidéo
    /// lancée ; déjà en cours, la vidéo repart du début.
    pub(crate) fn start(&mut self) {
        let state = self.media.state();
        if self.transitioning || state == MediaState::Playing {
            restart_proc(&mut self.media);
            if let Some(m) = self.matte.as_mut() {
                restart_proc(m);
            }
            return;
        }
        self.matte_rendered = false;
        self.duration_ns = (self.media.duration_ns() as u64).wrapping_add(250_000_000);
        self.duration_frames = self.media.nb_frames() as u64;
        self.transition_point = if self.transition_point_is_frame {
            (self.transition_point_frame as f64 / self.duration_frames as f64) as f32
        } else {
            (self.transition_point_ns as f64 / self.duration_ns as f64) as f32
        };
        // Borné à [0,001 ; 0,999] (NaN reste NaN, comme dans le C).
        self.transition_point = self.transition_point.clamp(0.001, 0.999);
        self.transition_a_mul = 1.0 / self.transition_point;
        self.transition_b_mul = 1.0 / (1.0 - self.transition_point);
        if self.track_matte_enabled
            && let Some(m) = self.matte.as_mut()
        {
            let tm_duration_ns = m.duration_ns() as u64;
            self.duration_ns = self.duration_ns.max(tm_duration_ns);
            add_active_child(m);
        }
        self.fixed_ms = (self.duration_ns / 1_000_000) as u32;
        add_active_child(&mut self.media);
        self.transitioning = true;
    }

    /// `stinger_transition_stop` : vidéo désactivée, image d'attente
    /// redemandée.
    pub(crate) fn stop(&mut self) {
        remove_active_child(&mut self.media);
        if let Some(m) = self.matte.as_mut() {
            remove_active_child(m);
        }
        self.media.preload_first_frame();
        self.transitioning = false;
    }

    /// `video_tick` des vidéos privées ; leurs signaux ne vont nulle part.
    pub(crate) fn tick(&mut self) {
        self.media.tick();
        let _ = self.media.take_events();
        if let Some(m) = self.matte.as_mut() {
            m.tick();
            let _ = m.take_events();
        }
    }

    /// La vidéo a une voie vers les pistes.
    pub(crate) fn has_audio(&self) -> bool {
        self.feed.is_some()
    }

    /// `mix_a` du style choisi.
    pub(crate) fn mix_a(&self, t: f32) -> f32 {
        if self.cross_fade { 1.0 - t } else { 1.0 - calc_fade(t, self.transition_a_mul) }
    }

    /// `mix_b` du style choisi.
    pub(crate) fn mix_b(&self, t: f32) -> f32 {
        if self.cross_fade { t } else { 1.0 - calc_fade(1.0 - t, self.transition_b_mul) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Point de transition borné, multiplicateurs et courbes de
    /// `mix_a_fade_in_out` / `mix_b_fade_in_out`.
    #[test]
    fn courbes_du_stinger() {
        let mut d = Data::new();
        d.set_int("transition_point", 500);
        let mut s = Stinger::new("\u{0}essai-stinger", "Essai", None, &d, None);
        // Pas de vidéo : durée 0 + 250 ms, point borné à 0,999.
        s.start();
        assert_eq!(s.fixed_ms, 250);
        assert_eq!(s.transition_point, 0.999);
        assert!(s.transitioning);
        s.stop();
        assert!(!s.transitioning);
        s.transition_point = 0.25;
        s.transition_a_mul = 4.0;
        s.transition_b_mul = 1.0 / 0.75;
        assert_eq!(s.mix_a(0.0), 1.0);
        assert_eq!(s.mix_a(0.125), 0.5);
        assert_eq!(s.mix_a(0.25), 0.0);
        assert_eq!(s.mix_b(0.25), 0.0);
        assert!((s.mix_b(0.625) - 0.5).abs() < 1e-6);
        assert_eq!(s.mix_b(1.0), 1.0);
        d.set_int("audio_fade_style", 1);
        s.update(&d);
        assert_eq!((s.mix_a(0.3), s.mix_b(0.3)), (0.7, 0.3));
    }
}
