//! Mixeur lié à la scène : une scène peut retenir le volume de certaines
//! sources ; quand elle passe au programme, ces sources glissent vers leur
//! volume en fondu (par exemple la musique à 0 dB pour le début, puis à
//! -25 dB dans la scène « Discussion »). Les niveaux sont rangés dans
//! « private_settings » de la scène, qu'OBS garde sans les lire.

use crate::App;
use obs_audio::FaderType;
use obs_data::{Data, DataArray};
use obs_scene::Source;
use std::time::Instant;

const KEY: &str = "obs_rs_mixer";

/// Niveaux retenus par une scène.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SceneMix {
    /// Durée du fondu ; `None` : celle de la transition.
    pub fade_ms: Option<u32>,
    /// (source, volume en multiplicateur, comme « volume » d'une source).
    pub levels: Vec<(String, f32)>,
}

impl SceneMix {
    pub fn of(scene: &Source) -> Self {
        let Some(d) = scene.private_settings.get_obj(KEY) else { return Self::default() };
        let fade_ms = d.has_user_value("fade_ms").then(|| d.get_int("fade_ms").clamp(0, 60_000) as u32);
        let levels = d
            .get_array("levels")
            .into_iter()
            .flatten()
            .filter_map(|l| {
                let uuid = l.get_string("uuid");
                (!uuid.is_empty()).then(|| (uuid.to_owned(), l.get_double("volume").clamp(0.0, 1.0) as f32))
            })
            .collect();
        Self { fade_ms, levels }
    }

    pub fn save_into(&self, scene: &mut Source) {
        if self.levels.is_empty() && self.fade_ms.is_none() {
            scene.private_settings.erase(KEY);
            return;
        }
        let mut d = Data::new();
        if let Some(ms) = self.fade_ms {
            d.set_int("fade_ms", ms as i64);
        }
        let mut arr = DataArray::new();
        for (uuid, vol) in &self.levels {
            let mut l = Data::new();
            l.set_string("uuid", uuid);
            l.set_double("volume", *vol as f64);
            arr.push(l);
        }
        d.set_array("levels", arr);
        scene.private_settings.set_obj(KEY, d);
    }

    pub fn level(&self, uuid: &str) -> Option<f32> {
        self.levels.iter().find(|(u, _)| u == uuid).map(|(_, v)| *v)
    }

    /// Retient (`Some`) ou oublie (`None`) le volume d'une source.
    pub fn set(&mut self, uuid: &str, volume: Option<f32>) {
        match (self.levels.iter_mut().find(|(u, _)| u == uuid), volume) {
            (Some(l), Some(v)) => l.1 = v,
            (None, Some(v)) => self.levels.push((uuid.to_owned(), v)),
            (_, None) => self.levels.retain(|(u, _)| u != uuid),
        }
    }
}

/// Un volume qui glisse d'une valeur à l'autre, sur la position du curseur
/// (courbe logarithmique d'OBS) : le fondu s'entend régulier.
#[derive(Clone, Debug)]
pub(crate) struct Fade {
    pub uuid: String,
    from: f32,
    to: f32,
    start: Instant,
    ms: u32,
}

/// Accélère puis ralentit (ease-in-out cubique).
fn ease(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

fn deflection(mul: f32) -> f32 {
    FaderType::Log.db_to_def(obs_audio::mul_to_db(mul))
}

fn mul_of(def: f32) -> f32 {
    obs_audio::db_to_mul(FaderType::Log.def_to_db(def))
}

impl Fade {
    pub fn new(uuid: &str, from_mul: f32, to_mul: f32, start: Instant, ms: u32) -> Self {
        Self { uuid: uuid.to_owned(), from: deflection(from_mul), to: deflection(to_mul), start, ms }
    }

    /// Volume (multiplicateur) à cet instant, et fin du fondu.
    pub fn at(&self, now: Instant) -> (f32, bool) {
        let t = if self.ms == 0 {
            1.0
        } else {
            (now.saturating_duration_since(self.start).as_secs_f32() * 1000.0 / self.ms as f32).min(1.0)
        };
        if t >= 1.0 {
            return (mul_of(self.to), true);
        }
        (mul_of(self.from + (self.to - self.from) * ease(t)), false)
    }
}

impl App {
    /// Niveaux de la scène au programme, si elle en retient.
    pub(crate) fn program_mix(&self) -> SceneMix {
        let Ok(l) = &self.loaded else { return SceneMix::default() };
        l.scene(&self.program).map(|(s, _)| SceneMix::of(s)).unwrap_or_default()
    }

    /// Volume actuel d'une source (tranche ouverte, sinon la collection).
    fn current_volume(&self, uuid: &str) -> Option<f32> {
        if let Some(s) = self.strips.iter().find(|s| s.uuid == uuid) {
            return Some(s.fader.mul());
        }
        let l = self.loaded.as_ref().ok()?;
        l.source(uuid).or_else(|| l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == uuid)).map(|s| s.volume)
    }

    /// Une autre scène passe au programme : ses sources liées partent en
    /// fondu vers leur volume.
    pub(crate) fn follow_program_mix(&mut self) {
        if self.mix_program == self.program {
            return;
        }
        self.mix_program = self.program.clone();
        let mix = self.program_mix();
        let ms = mix.fade_ms.unwrap_or_else(|| self.loaded.as_ref().map_or(300, |l| l.transition_ms.max(0) as u32));
        let now = Instant::now();
        for (uuid, to) in mix.levels {
            let Some(from) = self.current_volume(&uuid) else { continue };
            self.fades.retain(|f| f.uuid != uuid);
            if (from - to).abs() > f32::EPSILON {
                self.fades.push(Fade::new(&uuid, from, to, now, ms));
            }
        }
    }

    /// Avance les fondus : tranches et vumètres suivent ; à la fin, le
    /// volume est écrit dans la source, sans étape d'annulation. Un
    /// curseur touché pendant un fondu l'arrête.
    pub(crate) fn run_fades(&mut self, now: Instant) {
        let fades = std::mem::take(&mut self.fades);
        // Touché à l'image précédente : le fondu s'arrête ; puis on oublie.
        let touched: Vec<String> =
            self.strips.iter_mut().filter_map(|s| std::mem::take(&mut s.touched).then(|| s.uuid.clone())).collect();
        for f in fades {
            if touched.contains(&f.uuid) {
                continue;
            }
            let (mul, done) = f.at(now);
            match self.strips.iter_mut().find(|s| s.uuid == f.uuid) {
                Some(s) => s.fade_to(mul),
                None => {
                    if let Some(c) = self.audio_ctl.iter().find(|c| c.uuid == f.uuid) {
                        c.meter.lock().unwrap_or_else(|e| e.into_inner()).volmeter.set_volume(mul);
                    }
                }
            }
            if done {
                if let Some(doc) = self.doc.as_mut() {
                    doc.edit_source_quiet(&f.uuid, |src| src.volume = mul);
                }
                if let Some(s) = self.strips.iter_mut().find(|s| s.uuid == f.uuid) {
                    s.saved.0 = mul;
                }
            } else {
                self.fades.push(f);
            }
        }
    }

    /// Lie ou délie une source au mixeur de la scène au programme : liée,
    /// elle retient son volume actuel.
    pub(crate) fn toggle_link(&mut self, uuid: &str) {
        let Ok(l) = &self.loaded else { return };
        let Some((scene, _)) = l.scene(&self.program) else { return };
        let scene_uuid = scene.uuid.clone();
        let mut mix = SceneMix::of(scene);
        let linked = mix.level(uuid).is_some();
        let volume = if linked { None } else { self.current_volume(uuid) };
        mix.set(uuid, volume);
        let label = if linked { "Délier du mixeur de la scène" } else { "Lier au mixeur de la scène" };
        if let Some(doc) = self.doc.as_mut()
            && doc.edit_source(label, &scene_uuid, |s| mix.save_into(s))
        {
            self.refresh();
        }
    }

    /// Durée du fondu de la scène au programme (`None` : la transition).
    pub(crate) fn set_mix_fade(&mut self, ms: Option<u32>) {
        let Ok(l) = &self.loaded else { return };
        let Some((scene, _)) = l.scene(&self.program) else { return };
        let scene_uuid = scene.uuid.clone();
        let mut mix = SceneMix::of(scene);
        if mix.fade_ms == ms {
            return;
        }
        mix.fade_ms = ms;
        if let Some(doc) = self.doc.as_mut()
            && doc.edit_source("Durée du fondu du mixeur", &scene_uuid, |s| mix.save_into(s))
        {
            self.refresh();
        }
    }

    /// Le volume d'une source liée a changé à la main : la scène au
    /// programme retient le nouveau (même étape d'annulation).
    pub(crate) fn relink_volume(&mut self, uuid: &str, volume: f32) {
        let Ok(l) = &self.loaded else { return };
        let Some((scene, _)) = l.scene(&self.program) else { return };
        let mut mix = SceneMix::of(scene);
        if mix.level(uuid).is_none_or(|v| v == volume) {
            return;
        }
        let scene_uuid = scene.uuid.clone();
        mix.set(uuid, Some(volume));
        if let Some(doc) = self.doc.as_mut() {
            doc.edit_source_quiet(&scene_uuid, |s| mix.save_into(s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn niveaux_rangés_dans_la_scene() {
        let mut s = Source::from_data(&Data::new());
        let mut mix = SceneMix::default();
        mix.set("m", Some(0.056));
        mix.set("v", Some(1.0));
        mix.set("v", None);
        mix.fade_ms = Some(1500);
        mix.save_into(&mut s);
        assert_eq!(SceneMix::of(&s), mix);
        assert_eq!(SceneMix::of(&s).level("m"), Some(0.056));
        // Plus rien de retenu : la clé disparaît.
        SceneMix::default().save_into(&mut s);
        assert!(s.private_settings.get_obj(KEY).is_none());
    }

    #[test]
    fn fondu_regulier_et_fin_exacte() {
        let t0 = Instant::now();
        // 0 dB vers -25 dB en une seconde.
        let to = obs_audio::db_to_mul(-25.0);
        let f = Fade::new("m", 1.0, to, t0, 1000);
        assert_eq!(f.at(t0), (1.0, false));
        let (mid, done) = f.at(t0 + Duration::from_millis(500));
        assert!(!done);
        // À mi-chemin sur le curseur : entre les deux, ni l'un ni l'autre.
        let d = deflection(mid);
        assert!((d - (deflection(1.0) + deflection(to)) / 2.0).abs() < 1e-3);
        let (end, done) = f.at(t0 + Duration::from_millis(1200));
        assert!(done);
        assert!((obs_audio::mul_to_db(end) + 25.0).abs() < 1e-3);
        // Durée nulle : tout de suite.
        assert!(Fade::new("m", 1.0, to, t0, 0).at(t0).1);
        // Montée : toujours croissante.
        let up = Fade::new("m", to, 1.0, t0, 800);
        let mut last = 0.0;
        for ms in (0..=800).step_by(40) {
            let (v, _) = up.at(t0 + Duration::from_millis(ms));
            assert!(v >= last);
            last = v;
        }
    }
}
