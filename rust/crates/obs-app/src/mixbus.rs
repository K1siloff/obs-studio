//! Mélange des sources audio vers les six pistes des sorties (le rôle de
//! `audio_callback` / `mix_audio` de libobs pour les sorties) : chaque
//! capture dépose ses échantillons, déjà filtrés, à la fréquence du
//! profil ; les sorties retirent des blocs de chaque piste.
//!
//! Volume, sourdine et pistes (`mixers`) d'une source sont ceux de sa
//! tranche, relus à chaque image ; une source en « écoute seulement » ne
//! part pas dans les pistes, comme dans OBS. Le changement de fréquence
//! est linéaire ; une source mono va sur tous les canaux.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

/// Pistes des sorties (`MAX_AUDIO_MIXES`).
pub const TRACKS: usize = 6;

/// Une source déposée dans le bus.
struct Input {
    /// Échantillons à la fréquence du bus, un tampon par canal du bus.
    queue: Vec<VecDeque<f32>>,
    /// Rééchantillonnage : position du prochain échantillon de sortie dans
    /// le paquet reçu (−1 : dernier échantillon du paquet précédent).
    pos: f64,
    last: Vec<f32>,
    gain: f32,
    mixers: u32,
    /// Dans les pistes (pas « écoute seulement »).
    to_outputs: bool,
}

struct Inner {
    rate: u32,
    channels: usize,
    /// Le bus ne garde rien tant qu'aucune sortie ne l'écoute.
    active: bool,
    /// Retard maximal d'une source, en échantillons : au-delà, les plus
    /// anciens sont jetés (horloge du périphérique plus rapide).
    max_queue: usize,
    inputs: HashMap<String, Input>,
}

/// Bus partagé entre les captures (fils audio) et les sorties.
pub struct Bus(Mutex<Inner>);

/// Le bus du programme : les captures y déposent, les sorties y puisent.
pub fn global() -> &'static Arc<Bus> {
    static BUS: std::sync::OnceLock<Arc<Bus>> = std::sync::OnceLock::new();
    BUS.get_or_init(Bus::new)
}

impl Bus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Inner {
            rate: 48000,
            channels: 2,
            active: false,
            max_queue: 48000,
            inputs: HashMap::new(),
        })))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Une sortie commence à écouter : fréquence et canaux du profil, file
    /// vidée.
    pub fn start(&self, rate: u32, channels: usize, max_delay_ms: u32) {
        let mut b = self.lock();
        b.rate = rate.max(1);
        b.channels = channels.clamp(1, 8);
        b.max_queue = (u64::from(b.rate) * u64::from(max_delay_ms) / 1000) as usize;
        b.active = true;
        b.inputs.clear();
    }

    pub fn stop(&self) {
        let mut b = self.lock();
        b.active = false;
        b.inputs.clear();
    }

    /// Réglages d'une source, relus à chaque image : gain (volume du
    /// curseur, 0 si coupée), pistes, envoi aux sorties.
    pub fn set_input(&self, uuid: &str, gain: f32, mixers: u32, to_outputs: bool) {
        let mut b = self.lock();
        if !b.active {
            return;
        }
        let ch = b.channels;
        let i = b.inputs.entry(uuid.to_owned()).or_insert_with(|| Input::new(ch));
        i.gain = gain;
        i.mixers = mixers;
        i.to_outputs = to_outputs;
    }

    /// Retire les sources absentes de `keep`.
    pub fn retain(&self, keep: impl Fn(&str) -> bool) {
        self.lock().inputs.retain(|k, _| keep(k));
    }

    /// Dépose un paquet d'une capture (`frames` échantillons par plan, à
    /// `rate`). `silenced` : sourdine ou appuyer-pour-parler relâché.
    pub fn push(&self, uuid: &str, planes: &[Vec<f32>], frames: usize, rate: u32, silenced: bool) {
        let mut b = self.lock();
        if !b.active || frames == 0 || planes.is_empty() {
            return;
        }
        let (out_rate, ch, max) = (b.rate, b.channels, b.max_queue);
        let i = b.inputs.entry(uuid.to_owned()).or_insert_with(|| Input::new(ch));
        // Canaux de la source vers ceux du bus : mono partout, sinon un pour un.
        let src = |c: usize| -> &[f32] {
            let p = if planes.len() == 1 { &planes[0] } else { planes.get(c).unwrap_or(&planes[0]) };
            &p[..frames.min(p.len())]
        };
        let step = f64::from(rate.max(1)) / f64::from(out_rate);
        let n = frames as f64;
        let mut pos = i.pos;
        while pos <= n - 1.0 {
            let k = pos.floor();
            let frac = (pos - k) as f32;
            let k = k as isize;
            for c in 0..ch {
                let x = src(c);
                let a = if k < 0 { i.last[c] } else { x[k as usize] };
                let v =
                    if frac == 0.0 || (k + 1) as usize >= x.len() { a } else { a + (x[(k + 1) as usize] - a) * frac };
                i.queue[c].push_back(if silenced { 0.0 } else { v });
            }
            pos += step;
        }
        i.pos = pos - n;
        for c in 0..ch {
            i.last[c] = *src(c).last().unwrap_or(&0.0);
        }
        // Retard borné : les plus anciens partent.
        let len = i.queue[0].len();
        if max > 0 && len > max {
            for q in &mut i.queue {
                q.drain(..len - max / 2);
            }
        }
    }

    /// Échantillons en attente d'une source (tests).
    #[cfg(test)]
    pub fn queued(&self, uuid: &str) -> usize {
        self.lock().inputs.get(uuid).map_or(0, |i| i.queue[0].len())
    }

    /// Retire `frames` échantillons et rend les six pistes
    /// (`[piste][canal][échantillon]`) : somme des sources de chaque piste
    /// multipliées par leur gain, silence là où une source n'a rien.
    pub fn pull(&self, frames: usize) -> Vec<Vec<Vec<f32>>> {
        let mut b = self.lock();
        let ch = b.channels;
        let mut out = vec![vec![vec![0.0f32; frames]; ch]; TRACKS];
        for i in b.inputs.values_mut() {
            let have = i.queue[0].len().min(frames);
            for c in 0..ch {
                let taken: Vec<f32> = i.queue[c].drain(..have).collect();
                if !i.to_outputs || i.gain == 0.0 {
                    continue;
                }
                for (t, track) in out.iter_mut().enumerate() {
                    if i.mixers & (1 << t) == 0 {
                        continue;
                    }
                    for (o, s) in track[c].iter_mut().zip(&taken) {
                        *o += s * i.gain;
                    }
                }
            }
        }
        out
    }
}

impl Input {
    fn new(ch: usize) -> Self {
        Self {
            queue: vec![VecDeque::new(); ch],
            pos: 0.0,
            last: vec![0.0; ch],
            gain: 1.0,
            mixers: 0x3F,
            to_outputs: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rien_tant_qu_aucune_sortie() {
        let b = Bus::new();
        b.push("a", &[vec![1.0; 10]], 10, 48000, false);
        assert_eq!(b.queued("a"), 0);
    }

    #[test]
    fn melange_par_piste_avec_gain() {
        let b = Bus::new();
        b.start(48000, 2, 1000);
        b.set_input("micro", 0.5, 0b01, true);
        b.set_input("bureau", 1.0, 0b11, true);
        b.set_input("ecoute", 1.0, 0b11, false);
        b.push("micro", &[vec![0.4; 100]], 100, 48000, false);
        b.push("bureau", &[vec![0.1; 100], vec![-0.1; 100]], 100, 48000, false);
        b.push("ecoute", &[vec![0.9; 100]], 100, 48000, false);
        let t = b.pull(100);
        // Piste 1 : micro (mono partout, ×0,5) + bureau.
        assert!((t[0][0][50] - 0.3).abs() < 1e-6);
        assert!((t[0][1][50] - 0.1).abs() < 1e-6);
        // Piste 2 : bureau seul ; piste 3 : rien.
        assert!((t[1][0][50] - 0.1).abs() < 1e-6);
        assert_eq!(t[2][0][50], 0.0);
        // Ce qui manque est du silence.
        b.push("micro", &[vec![0.4; 10]], 10, 48000, false);
        let t = b.pull(20);
        assert!((t[0][0][5] - 0.2).abs() < 1e-6);
        assert_eq!(t[0][0][15], 0.0);
    }

    #[test]
    fn sourdine_et_reechantillonnage() {
        let b = Bus::new();
        b.start(48000, 1, 1000);
        b.push("a", &[vec![1.0; 441]], 441, 44100, true);
        // 441 échantillons à 44,1 kHz donnent 480 à 48 kHz ; le dernier
        // attend le paquet suivant pour son interpolation.
        assert_eq!(b.queued("a"), 479);
        let t = b.pull(479);
        assert!(t[0][0].iter().all(|&s| s == 0.0));
        // Rampe : interpolation linéaire, continue d'un paquet à l'autre.
        let ramp: Vec<f32> = (0..24000).map(|i| i as f32).collect();
        b.push("b", &[ramp[..12000].to_vec()], 12000, 24000, false);
        b.push("b", &[ramp[12000..].to_vec()], 12000, 24000, false);
        let t = b.pull(47998);
        for (k, s) in t[0][0].iter().enumerate() {
            assert!((s - k as f32 / 2.0).abs() < 1e-3, "{k} {s}");
        }
    }

    #[test]
    fn retard_borne() {
        let b = Bus::new();
        b.start(1000, 1, 1000);
        b.push("a", &[vec![0.0; 1500]], 1500, 1000, false);
        assert_eq!(b.queued("a"), 500);
    }
}
