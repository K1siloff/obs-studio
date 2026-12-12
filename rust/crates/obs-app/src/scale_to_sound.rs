//! Filtre « Scale To Sound » de Dimtpap (obs-scale-to-sound 1.2.5,
//! `scale-to-sound.c`) : sa cible est dessinée plus petite ou plus grande
//! selon le niveau du son d'une source choisie (seuil et plafond en dB,
//! tailles minimale et maximale en pourcentage, lissage, inversion, largeur
//! et hauteur séparément). Le son arrive paquet par paquet
//! (`obs_source_add_audio_capture_callback`) : niveau RMS du premier canal
//! en dB, lissé d'un pas fixe par paquet ; sans paquet depuis 0,5 s, il
//! retombe. La cible est dessinée à la taille calculée par
//! `default_move.effect` du module (qui décale les sommets de `inputPos`
//! pixels : une fraction de pixel, l'image reste en haut à gauche, comme
//! dans OBS). Le rendu est dans `video_filters.rs`.
//!
//! Écarts : les corrections que `update` écrit dans les réglages (plafond
//! sous le seuil, taille maximale sous la minimale) sont appliquées au
//! calcul sans être réécrites ; la liste des sources audio ne contient pas
//! la source du filtre elle-même.

use crate::scripting_lua::gfx::FILTER_INPUT;
use obs_audio::filters::Listener;
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, Properties, PropertyContainer};
use obs_video::{Blend, EffectNode, FxTex, Node};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ID: &str = "scale_to_sound";
/// `SOURCE_NAME`
pub const NAME: &str = "Scale To Sound";

const AUDSRC: &str = "STS_AUDSRC";
const MINLVL: &str = "STS_MIN_LVL";
const MAXLVL: &str = "STS_MAXLVL";
const MINPER: &str = "STS_MINPER";
const MAXPER: &str = "STS_MAXPER";
const INVSCL: &str = "STS_INVSCL";
const SMOOTH: &str = "STS_SMOOTH";
const SCALEW: &str = "STS_SCALEW";
const SCALEH: &str = "STS_SCALEH";
const XPOSAL: &str = "STS_XPOSAL";
const YPOSAL: &str = "STS_YPOSAL";

pub const BEGINNING: i64 = 0;
pub const CENTER: i64 = 1;
pub const END: i64 = 2;

/// Clé des pipelines de `default_move.effect`.
const KEY: u64 = 1 << 51;

/// `scale_to_sound_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_double(MINLVL, -40.0);
    s.set_default_double(MAXLVL, 0.0);
    s.set_default_int(MINPER, 90);
    s.set_default_int(MAXPER, 100);
    s.set_default_bool(INVSCL, false);
    s.set_default_double(SMOOTH, 0.0);
    s.set_default_bool(SCALEW, true);
    s.set_default_bool(SCALEH, true);
    s.set_default_int(XPOSAL, CENTER);
    s.set_default_int(YPOSAL, CENTER);
}

/// `scale_to_sound_properties` (libellés du module, qui n'est pas
/// traduit, mis en français) ; `audio_sources` : sources qui ont du son,
/// dans l'ordre d'`obs_enum_sources`.
pub fn properties(audio_sources: &[String]) -> Properties {
    let mut p = Properties::new();
    if let Some(l) = p.add_list(AUDSRC, "Source audio", ComboType::List, ComboFormat::String) {
        for n in audio_sources {
            l.list_add_string(n, n);
        }
    }
    if let Some(x) = p.add_float_slider(MINLVL, "Seuil du son", -100.0, -0.5, 0.5) {
        x.float_set_suffix(Some("dB"));
    }
    if let Some(x) = p.add_float_slider(MAXLVL, "Plafond du son", -99.5, 0.0, 0.5) {
        x.float_set_suffix(Some("dB"));
    }
    if let Some(x) = p.add_int_slider(MINPER, "Taille minimale", 0, 99, 1) {
        x.int_set_suffix(Some("%"));
    }
    if let Some(x) = p.add_int_slider(MAXPER, "Taille maximale", 1, 100, 1) {
        x.int_set_suffix(Some("%"));
    }
    p.add_bool(INVSCL, "Échelle inversée");
    p.add_float_slider(SMOOTH, "Lissage", 0.0, 0.99, 0.01);
    p.add_bool(SCALEW, "Mettre la largeur à l'échelle");
    p.add_bool(SCALEH, "Mettre la hauteur à l'échelle");
    if let Some(l) = p.add_list(XPOSAL, "Alignement horizontal", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Gauche", BEGINNING);
        l.list_add_int("Centre", CENTER);
        l.list_add_int("Droite", END);
    }
    if let Some(l) = p.add_list(YPOSAL, "Alignement vertical", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Haut", BEGINNING);
        l.list_add_int("Centre", CENTER);
        l.list_add_int("Bas", END);
    }
    p
}

/// Réglages lus comme `scale_to_sound_update`.
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub source: String,
    pub min: i64,
    pub max: i64,
    pub invert: bool,
    pub smooth: f64,
    pub scale_w: bool,
    pub scale_h: bool,
    pub x_align: i64,
    pub y_align: i64,
    pub min_level: f64,
    pub max_level: f64,
    pub range: f64,
}

impl Params {
    pub fn read(settings: &Data) -> Self {
        let mut s = settings.clone();
        defaults(&mut s);
        let (min, max) = (s.get_int(MINPER), s.get_int(MAXPER));
        let min_level = s.get_double(MINLVL);
        let max_level = s.get_double(MAXLVL);
        // `minimum_audio_level + 0.5f` : le `float` 0,5 est exact.
        let (max_level, range) =
            if max_level > min_level { (max_level, max_level - min_level) } else { (min_level + 0.5, 0.5) };
        Self {
            source: s.get_string(AUDSRC).to_owned(),
            min,
            max: if max <= min { min + 1 } else { max },
            invert: s.get_bool(INVSCL),
            smooth: 1.0 - s.get_double(SMOOTH),
            scale_w: s.get_bool(SCALEW),
            scale_h: s.get_bool(SCALEH),
            x_align: s.get_int(XPOSAL),
            y_align: s.get_int(YPOSAL),
            min_level,
            max_level,
            range,
        }
    }
}

/// Niveau tenu entre les paquets de son et les images.
#[derive(Debug, Default)]
pub struct Level {
    pub level: f64,
    /// `last_update_ts` (aucun paquet : délai dépassé).
    pub last: Option<Instant>,
    /// `minimum_audio_level` et `smooth` posés par `update`.
    pub min_level: f64,
    pub smooth: f64,
}

impl Level {
    /// `audio_source_capture_callback`
    pub fn packet(&mut self, planes: &[&[f32]], frames: usize, muted: bool, now: Instant) {
        self.last = Some(now);
        let min = self.min_level;
        if muted {
            self.level = min;
            return;
        }
        let Some(samples) = planes.first().filter(|p| !p.is_empty()) else {
            self.level = min;
            return;
        };
        let n = frames.min(samples.len());
        let sum: f32 = samples[..n].iter().map(|s| s * s).sum();
        let audio = f64::from(obs_audio::mul_to_db((sum / n as f32).sqrt()));
        let smooth = self.smooth;
        if smooth < 1.0 {
            if self.level < min {
                self.level = min;
            }
            if self.level > audio {
                self.level -= smooth;
            } else if self.level < audio {
                self.level += smooth;
            }
        } else {
            self.level = if audio >= min { audio } else { min };
        }
    }
}

/// `determine_position`
fn position(i: u32, target: u32, align: i64) -> f32 {
    match align {
        BEGINNING => 0.0,
        END => i as f32 - target as f32,
        _ => (i as i64 - target as i64) as f32 / 2.0,
    }
}

/// Taille dessinée, `show` et `inputPos` de `scale_to_sound_render` (le
/// niveau retombe d'un pas sans paquet depuis 0,5 s).
pub fn frame(p: &Params, lv: &mut Level, (w, h): (u32, u32), now: Instant) -> (u32, u32, f32, [f32; 2]) {
    let (min_p, max_p) = (p.min as u32, p.max as u32);
    let (min_w, min_h) = (i64::from(w) * p.min / 100, i64::from(h) * p.min / 100);
    let (max_w, max_h) = (i64::from(w) * p.max / 100, i64::from(h) * p.max / 100);
    let mut min_audio = p.min_level;
    let audio = lv.level;
    if min_audio >= 0.0 {
        min_audio = -0.5;
    }
    let stale = lv.last.is_none_or(|t| now.duration_since(t) > Duration::from_millis(500));
    if lv.level > p.min_level && stale {
        if p.smooth < 1.0 {
            lv.level -= p.smooth;
        } else {
            lv.level = p.min_level;
        }
    }
    let mut sp = min_audio.abs() - audio.abs();
    sp = sp * f64::from(max_p.wrapping_sub(min_p)) / p.range + f64::from(min_p);
    if sp < f64::from(min_p) || audio >= 0.0 {
        sp = f64::from(min_p);
    }
    if p.invert {
        sp = f64::from(min_p) + f64::from(max_p) - sp;
    }
    let pct = sp as u32;
    let mut aw = if p.scale_w { w.wrapping_mul(pct) / 100 } else { w };
    let mut ah = if p.scale_h { h.wrapping_mul(pct) / 100 } else { h };
    if (audio < min_audio && !p.invert) || i64::from(aw) < min_w || i64::from(ah) < min_h {
        aw = if p.scale_w { min_w as u32 } else { w };
        ah = if p.scale_h { min_h as u32 } else { h };
    }
    if i64::from(aw) > max_w {
        aw = if p.scale_w { max_w as u32 } else { w };
    }
    if i64::from(ah) > max_h {
        ah = if p.scale_h { max_h as u32 } else { h };
    }
    let mut show = 1.0f32;
    if aw == 0 || ah == 0 {
        show = 0.0;
        aw = 1;
        ah = 1;
    }
    let x = position(w, aw, p.x_align);
    let y = position(h, ah, p.y_align);
    (aw, ah, show, [x / aw as f32, y / ah as f32])
}

/// `default_move.effect` du module, compilé une fois.
fn mover() -> Option<Arc<obs_video::effect::Effect>> {
    thread_local! {
        static FX: Option<Arc<obs_video::effect::Effect>> = {
            let text = include_str!("../data/scale-to-sound/default_move.effect");
            match obs_video::effect::create(text, "default_move.effect", &|_| None) {
                Ok(e) => Some(Arc::new(e)),
                Err(e) => {
                    log::error!("default_move.effect : {e}");
                    None
                }
            }
        };
    }
    FX.with(Clone::clone)
}

/// `obs_source_process_filter_end(…, mover, audio_w, audio_h)` : la cible
/// (`FILTER_INPUT`) dessinée en `w × h` par l'effet du module.
pub fn render(w: u32, h: u32, show: f32, pos: [f32; 2]) -> Vec<Node> {
    let Some(effect) = mover() else { return Vec::new() };
    let Some(technique) = effect.techniques.iter().position(|t| t.name == "Draw") else { return Vec::new() };
    let pos: Vec<u8> = pos.iter().flat_map(|f| f.to_le_bytes()).collect();
    vec![Node::Effect(Box::new(EffectNode {
        effect,
        key: KEY,
        technique,
        pass: 0,
        values: vec![("inputPos".to_owned(), pos), ("show".to_owned(), show.to_le_bytes().to_vec())],
        textures: vec![("image".to_owned(), FxTex::Tex(FILTER_INPUT), false)],
        xf: obs_scene::Affine2::IDENTITY,
        width: w as f32,
        height: h as f32,
        flip: 0,
        // Comme la fin de filtre du gel : la cible rendue est prémultipliée.
        blend: Blend::Funcs { enabled: true, src_c: 1, dst_c: 5, src_a: 1, dst_a: 5, op: 0 },
        srgb: false,
        view_proj: None,
    }))]
}

/// État du filtre : niveau partagé avec le rappel de capture, et la source
/// écoutée (le rappel vit tant que le filtre).
#[derive(Default)]
pub struct State {
    pub level: Arc<Mutex<Level>>,
    listener: Option<(String, Arc<Listener>)>,
}

impl State {
    /// `scale_to_sound_update` : seuil et lissage pour le rappel, et la
    /// source écoutée cherchée par son nom (changée : l'ancien rappel est
    /// retiré).
    pub fn update(&mut self, p: &Params) {
        {
            let mut l = self.level.lock().unwrap_or_else(|e| e.into_inner());
            l.min_level = p.min_level;
            l.smooth = p.smooth;
        }
        let id = obs_audio::filters::source_id(&p.source);
        if self.listener.as_ref().map(|(i, _)| i) == id.as_ref() {
            return;
        }
        self.listener = id.map(|id| {
            let level = self.level.clone();
            let f: Arc<Listener> = Arc::new(move |planes: &[&[f32]], frames: usize, muted: bool| {
                level.lock().unwrap_or_else(|e| e.into_inner()).packet(planes, frames, muted, Instant::now());
            });
            obs_audio::filters::listen(&id, &f);
            (id, f)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(s: &str) -> Params {
        Params::read(&Data::from_json(s).unwrap())
    }

    /// Silence : taille minimale (90 %) ; son au plafond : 100 % ; à
    /// mi-chemin (-20 dB) : 95 %.
    #[test]
    fn taille_selon_le_niveau() {
        let p = params("{}");
        assert_eq!((p.min, p.max, p.min_level, p.range, p.smooth), (90, 100, -40.0, 40.0, 1.0));
        let now = Instant::now();
        let mut lv = Level { min_level: p.min_level, smooth: p.smooth, ..Default::default() };
        lv.packet(&[&[0.0; 480]], 480, false, now);
        assert_eq!(lv.level, -40.0);
        assert_eq!(frame(&p, &mut lv, (200, 100), now).0, 180);
        // Sinus d'amplitude 1 : RMS 1/√2, -3 dB.
        let sine: Vec<f32> = (0..480).map(|i| (i as f32 * 0.1).sin()).collect();
        lv.packet(&[&sine], 480, false, now);
        assert!((lv.level + 3.0).abs() < 0.1, "{}", lv.level);
        let (w, h, show, pos) = frame(&p, &mut lv, (200, 100), now);
        assert_eq!((w, h, show), (198, 99, 1.0));
        // Centré : un pixel de marge, divisé par la taille (comme le module).
        assert!((pos[0] - 1.0 / 198.0).abs() < 1e-6, "{pos:?}");
        // -20 dB pile : 95 %.
        let quiet: Vec<f32> = vec![0.1; 480];
        lv.packet(&[&quiet], 480, false, now);
        assert_eq!(frame(&p, &mut lv, (200, 100), now).0, 190);
        // Coupé : le seuil.
        lv.packet(&[&quiet], 480, true, now);
        assert_eq!(lv.level, -40.0);
    }

    /// Plus de paquet depuis 0,5 s : le niveau retombe au seuil (sans
    /// lissage) ; avec lissage, il descend d'un pas par image et monte
    /// d'un pas par paquet.
    #[test]
    fn retombee_et_lissage() {
        let p = params("{}");
        let t0 = Instant::now();
        let mut lv = Level { min_level: p.min_level, smooth: p.smooth, ..Default::default() };
        lv.packet(&[&[0.1; 480]], 480, false, t0);
        frame(&p, &mut lv, (200, 100), t0 + Duration::from_millis(600));
        assert_eq!(lv.level, -40.0);
        let p = params(r#"{"STS_SMOOTH": 0.75}"#);
        // Le niveau part de 0 (`bzalloc`) : posé au seuil pour le test.
        let mut lv = Level { level: -40.0, min_level: p.min_level, smooth: p.smooth, ..Default::default() };
        lv.packet(&[&[0.1; 480]], 480, false, t0);
        assert_eq!(lv.level, -39.75);
        lv.packet(&[&[0.1; 480]], 480, false, t0);
        assert_eq!(lv.level, -39.5);
        frame(&p, &mut lv, (200, 100), t0 + Duration::from_secs(1));
        assert_eq!(lv.level, -39.75);
    }

    /// Inversion, largeur seule, plafond corrigé, propriétés.
    #[test]
    fn inversion_et_reglages() {
        let p = params(r#"{"STS_INVSCL": true, "STS_SCALEH": false, "STS_MAXLVL": -50.0, "STS_MAXPER": 50}"#);
        assert_eq!((p.max_level, p.range, p.max), (-39.5, 0.5, 91));
        let now = Instant::now();
        let mut lv = Level { min_level: p.min_level, smooth: p.smooth, ..Default::default() };
        lv.packet(&[&[0.0; 480]], 480, false, now);
        // Silence inversé : la plus grande taille, hauteur intacte.
        assert_eq!(frame(&p, &mut lv, (200, 100), now).0, 182);
        assert_eq!(frame(&p, &mut lv, (200, 100), now).1, 100);
        let props = properties(&["Micro".to_owned()]);
        for k in [AUDSRC, MINLVL, MAXLVL, MINPER, MAXPER, INVSCL, SMOOTH, SCALEW, SCALEH, XPOSAL, YPOSAL] {
            assert!(props.get(k).is_some(), "{k}");
        }
    }
}
