//! Mélange des sources audio vers les six pistes des sorties (le rôle de
//! `audio_callback` / `mix_audio` de libobs pour les sorties) : chaque
//! capture dépose ses échantillons, déjà filtrés, à la fréquence du
//! profil ; les sorties retirent des blocs de chaque piste.
//!
//! Volume, sourdine, pistes (`mixers`) et décalage de synchronisation
//! d'une source sont ceux de sa tranche, relus à chaque image. Fréquence et
//! canaux sont convertis par swresample comme dans libobs
//! (`obs_platform::resample`) ; sans les DLL de FFmpeg, une conversion
//! linéaire prend le relais (mono sur tous les canaux).

use obs_platform::resample::Resampler;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Marge laissée aux captures avant de retirer le son (comme le tampon
/// audio de libobs).
pub const AUDIO_DELAY: Duration = Duration::from_millis(200);
/// Taille d'un bloc retiré (`AUDIO_OUTPUT_FRAMES`).
pub const AUDIO_BLOCK: usize = 1024;

/// Une sortie abonnée au son : reçoit chaque bloc des six pistes et
/// l'instant de capture de son premier échantillon ; rend faux pour se
/// désabonner.
pub type Subscriber = Box<dyn FnMut(&[Vec<Vec<f32>>], Instant) -> bool + Send>;

#[derive(Default)]
struct HubInner {
    subs: Vec<(u64, Subscriber)>,
    next: u64,
    run: Option<(JoinHandle<()>, Arc<AtomicBool>)>,
}

/// Distributeur du bus (`audio_output` de libobs et ses connexions) : un
/// seul fil retire le son au rythme de l'horloge et le donne à chaque
/// sortie active (enregistrement, diffusion…).
#[derive(Default)]
pub struct Hub(Mutex<HubInner>);

pub fn hub() -> &'static Arc<Hub> {
    static HUB: std::sync::OnceLock<Arc<Hub>> = std::sync::OnceLock::new();
    HUB.get_or_init(|| Arc::new(Hub::default()))
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, HubInner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Abonne une sortie ; le premier abonné démarre le bus au format du
    /// profil.
    pub fn subscribe(self: &Arc<Self>, rate: u32, channels: usize, bin: Option<PathBuf>, f: Subscriber) -> u64 {
        let mut h = self.lock();
        let id = h.next;
        h.next += 1;
        h.subs.push((id, f));
        if h.run.is_none() {
            global().start(rate, channels, 1000, bin);
            let stop = Arc::new(AtomicBool::new(false));
            let (me, st) = (self.clone(), stop.clone());
            if let Ok(j) = std::thread::Builder::new()
                .name("obs-rs son des sorties".into())
                .spawn(move || hub_loop(&me, rate, &st))
            {
                h.run = Some((j, stop));
            }
        }
        id
    }

    /// Désabonne ; le dernier arrête le fil et le bus.
    pub fn unsubscribe(&self, id: u64) {
        let run = {
            let mut h = self.lock();
            h.subs.retain(|(i, _)| *i != id);
            if h.subs.is_empty() { h.run.take() } else { None }
        };
        if let Some((j, stop)) = run {
            stop.store(true, Ordering::Release);
            let _ = j.join();
            global().stop();
        }
    }
}

/// Retire le bus par blocs, avec [`AUDIO_DELAY`] de marge.
fn hub_loop(hub: &Hub, rate: u32, stop: &AtomicBool) {
    let started = Instant::now();
    let mut pulled: u64 = 0;
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(10));
        let elapsed = started.elapsed().saturating_sub(AUDIO_DELAY);
        let target = (elapsed.as_secs_f64() * f64::from(rate)) as u64;
        while pulled + AUDIO_BLOCK as u64 <= target {
            let tracks = global().pull(AUDIO_BLOCK);
            let at = started + Duration::from_secs_f64(pulled as f64 / f64::from(rate.max(1)));
            pulled += AUDIO_BLOCK as u64;
            hub.lock().subs.retain_mut(|(_, f)| f(&tracks, at));
        }
    }
}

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
    solo: f32,
    mixers: u32,
    /// Dans les pistes.
    to_outputs: bool,
    /// Écoutée (`monitoring_enabled`) : sujette à la déduplication.
    monitored: bool,
    /// Décalage voulu et décalage appliqué, en échantillons du bus.
    sync: i64,
    sync_applied: i64,
    /// swresample, pour `(fréquence, canaux)` de la source.
    rs: Option<(u32, usize, Resampler)>,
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
    /// Dossier des DLL de FFmpeg d'OBS (swresample).
    bin: Option<PathBuf>,
    /// Bus d'écoute : seules les sources déclarées par `set_input` y entrent.
    known_only: bool,
    /// Capture de sortie audio sur le périphérique d'écoute (uuid, pistes),
    /// active et non coupée : `should_silence_monitored_source`.
    dedup: Option<(String, u32)>,
    /// Pistes de plus, après les six : les sources (uuid) que chacune fait
    /// entendre, `None` si elle est libre.
    lanes: Vec<Option<HashSet<String>>>,
}

/// Réglages d'une source dans le bus, relus à chaque image.
#[derive(Clone, Copy, Debug)]
pub struct InputCfg {
    /// Volume du curseur (0 si coupée, pour les pistes).
    pub gain: f32,
    /// Volume du curseur seul, sans le fondu du programme : celui des
    /// pistes de plus ([`Bus::set_lane`]).
    pub solo: f32,
    /// Pistes 1 à 6 (bits 0 à 5).
    pub mixers: u32,
    pub to_outputs: bool,
    /// Décalage de synchronisation en nanosecondes (positif : retard).
    pub sync_ns: i64,
    pub monitored: bool,
}

impl Default for InputCfg {
    fn default() -> Self {
        Self { gain: 1.0, solo: 1.0, mixers: 0x3F, to_outputs: true, sync_ns: 0, monitored: false }
    }
}

/// Bus partagé entre les captures (fils audio) et les sorties.
pub struct Bus(Mutex<Inner>);

/// Le bus du programme : les captures y déposent, les sorties y puisent.
pub fn global() -> &'static Arc<Bus> {
    static BUS: std::sync::OnceLock<Arc<Bus>> = std::sync::OnceLock::new();
    BUS.get_or_init(Bus::new)
}

/// Le mélange d'écoute (`monitoring-mix.c`) : les sources écoutées, vers le
/// périphérique d'écoute.
pub fn monitor() -> &'static Arc<Bus> {
    static BUS: std::sync::OnceLock<Arc<Bus>> = std::sync::OnceLock::new();
    BUS.get_or_init(|| {
        let b = Bus::new();
        b.lock().known_only = true;
        b
    })
}

impl Bus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Inner {
            rate: 48000,
            channels: 2,
            active: false,
            max_queue: 48000,
            inputs: HashMap::new(),
            bin: None,
            known_only: false,
            dedup: None,
            lanes: Vec::new(),
        })))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Une sortie commence à écouter : fréquence et canaux du profil, file
    /// vidée.
    pub fn start(&self, rate: u32, channels: usize, max_delay_ms: u32, bin: Option<PathBuf>) {
        let mut b = self.lock();
        b.bin = bin;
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

    /// Réglages d'une source, relus à chaque image.
    pub fn set_input(&self, uuid: &str, cfg: InputCfg) {
        let mut b = self.lock();
        if !b.active {
            return;
        }
        let (ch, rate) = (b.channels, b.rate);
        let i = b.inputs.entry(uuid.to_owned()).or_insert_with(|| Input::new(ch));
        i.gain = cfg.gain;
        i.solo = cfg.solo;
        i.mixers = cfg.mixers;
        i.to_outputs = cfg.to_outputs;
        i.monitored = cfg.monitored;
        i.sync = (i128::from(cfg.sync_ns) * i128::from(rate) / 1_000_000_000) as i64;
    }

    /// Source qui capte déjà le périphérique d'écoute : les sources
    /// écoutées sont retirées des pistes qu'elle alimente
    /// (`clear_audio_output_buf`), pour ne pas être entendues deux fois.
    pub fn set_dedup(&self, dup: Option<(String, u32)>) {
        self.lock().dedup = dup;
    }

    /// Réserve une piste de plus (« Source Record ») ; son numéro parmi
    /// celles de [`Self::pull`].
    pub fn take_lane(&self) -> usize {
        let mut b = self.lock();
        let k = match b.lanes.iter().position(Option::is_none) {
            Some(k) => k,
            None => {
                b.lanes.push(None);
                b.lanes.len() - 1
            }
        };
        b.lanes[k] = Some(HashSet::new());
        TRACKS + k
    }

    /// Sources que fait entendre une piste de plus.
    pub fn set_lane(&self, lane: usize, sources: HashSet<String>) {
        let mut b = self.lock();
        if let Some(Some(s)) = lane.checked_sub(TRACKS).and_then(|k| b.lanes.get_mut(k)) {
            *s = sources;
        }
    }

    /// Rend une piste de plus : elle reste, muette, pour les sorties qui
    /// finissent.
    pub fn free_lane(&self, lane: usize) {
        let mut b = self.lock();
        if let Some(s) = lane.checked_sub(TRACKS).and_then(|k| b.lanes.get_mut(k)) {
            *s = None;
        }
    }

    /// Plus longue file d'attente d'une source, en échantillons.
    pub fn max_queued(&self) -> usize {
        self.lock().inputs.values().map(|i| i.queue[0].len()).max().unwrap_or(0)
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
        if b.known_only && !b.inputs.contains_key(uuid) {
            return;
        }
        let (out_rate, ch, max) = (b.rate, b.channels, b.max_queue);
        let bin = b.bin.clone();
        let i = b.inputs.entry(uuid.to_owned()).or_insert_with(|| Input::new(ch));
        // Décalage changé : silence ajouté (retard) ou son en attente
        // retiré (avance), avant le nouveau paquet.
        let d = i.sync - i.sync_applied;
        if d > 0 {
            for q in &mut i.queue {
                q.extend(std::iter::repeat_n(0.0, d as usize));
            }
        } else if d < 0 {
            let n = (d.unsigned_abs() as usize).min(i.queue[0].len());
            for q in &mut i.queue {
                q.drain(..n);
            }
        }
        i.sync_applied = i.sync;
        let in_ch = planes.len().min(8);
        let direct = rate == out_rate && (in_ch == ch || in_ch == 1);
        if !direct && let Some(bin) = bin {
            if i.rs.as_ref().is_none_or(|(r, c, _)| (*r, *c) != (rate, in_ch)) {
                i.rs = Resampler::new(&bin, rate, in_ch, out_rate, ch).map(|r| (rate, in_ch, r));
            }
            if let Some((_, _, r)) = i.rs.as_mut() {
                let refs: Vec<&[f32]> = planes[..in_ch].iter().map(|p| &p[..frames.min(p.len())]).collect();
                let out = r.convert(&refs, frames);
                for (q, o) in i.queue.iter_mut().zip(&out) {
                    q.extend(o.iter().map(|&v| if silenced { 0.0 } else { v }));
                }
                trim(i, max);
                return;
            }
        }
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
        trim(i, max);
    }

    /// Échantillons en attente d'une source (tests).
    #[cfg(test)]
    pub fn queued(&self, uuid: &str) -> usize {
        self.lock().inputs.get(uuid).map_or(0, |i| i.queue[0].len())
    }

    /// Retire `frames` échantillons et rend les six pistes, puis celles
    /// de [`Self::take_lane`]
    /// (`[piste][canal][échantillon]`) : somme des sources de chaque piste
    /// multipliées par leur gain, silence là où une source n'a rien.
    pub fn pull(&self, frames: usize) -> Vec<Vec<Vec<f32>>> {
        let mut b = self.lock();
        let ch = b.channels;
        let dedup = b.dedup.clone();
        let b = &mut *b;
        let mut out = vec![vec![vec![0.0f32; frames]; ch]; TRACKS + b.lanes.len()];
        for (uuid, i) in &mut b.inputs {
            let mixers = match &dedup {
                Some((d, dm)) if i.monitored && d != uuid => i.mixers & !dm,
                _ => i.mixers,
            };
            let have = i.queue[0].len().min(frames);
            for c in 0..ch {
                let taken: Vec<f32> = i.queue[c].drain(..have).collect();
                if !i.to_outputs {
                    continue;
                }
                for (t, track) in out.iter_mut().enumerate() {
                    // Une piste de plus prend ce que la source envoie à la
                    // première piste, qu'elle soit au programme ou non.
                    let gain = match t.checked_sub(TRACKS) {
                        None if mixers & (1 << t) != 0 => i.gain,
                        Some(k) if i.mixers & 1 != 0 && b.lanes[k].as_ref().is_some_and(|s| s.contains(uuid)) => i.solo,
                        _ => 0.0,
                    };
                    if gain == 0.0 {
                        continue;
                    }
                    for (o, s) in track[c].iter_mut().zip(&taken) {
                        *o += s * gain;
                    }
                }
            }
        }
        out
    }
}

/// Retard borné : au-delà de `max`, les plus anciens partent.
fn trim(i: &mut Input, max: usize) {
    let len = i.queue[0].len();
    if max > 0 && len > max {
        for q in &mut i.queue {
            q.drain(..len - max / 2);
        }
    }
}

impl Input {
    fn new(ch: usize) -> Self {
        Self {
            queue: vec![VecDeque::new(); ch],
            pos: 0.0,
            last: vec![0.0; ch],
            gain: 1.0,
            solo: 1.0,
            mixers: 0x3F,
            to_outputs: true,
            monitored: false,
            sync: 0,
            sync_applied: 0,
            rs: None,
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
        b.start(48000, 2, 1000, None);
        b.set_input("micro", InputCfg { gain: 0.5, mixers: 0b01, ..InputCfg::default() });
        b.set_input("bureau", InputCfg { mixers: 0b11, ..InputCfg::default() });
        b.set_input("ecoute", InputCfg { mixers: 0b11, to_outputs: false, ..InputCfg::default() });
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
    fn pistes_de_plus() {
        let b = Bus::new();
        b.start(48000, 2, 1000, None);
        let lane = b.take_lane();
        assert_eq!(lane, TRACKS);
        b.set_lane(lane, HashSet::from(["jeu".to_owned(), "muet".to_owned()]));
        // Hors du programme (gain 0), le jeu s'entend dans sa piste à son
        // volume ; le micro n'y est pas, « muet » n'a pas la piste 1.
        b.set_input("jeu", InputCfg { gain: 0.0, solo: 0.5, ..InputCfg::default() });
        b.set_input("micro", InputCfg::default());
        b.set_input("muet", InputCfg { mixers: 0b10, ..InputCfg::default() });
        for u in ["jeu", "micro", "muet"] {
            b.push(u, &[vec![0.4; 8]], 8, 48000, false);
        }
        let out = b.pull(8);
        assert_eq!(out.len(), TRACKS + 1);
        assert!((out[lane][0][3] - 0.2).abs() < 1e-6 && (out[0][1][3] - 0.4).abs() < 1e-6);
        assert!((out[1][0][3] - 0.8).abs() < 1e-6);
        // Rendue, elle reste muette ; la suivante la reprend.
        b.free_lane(lane);
        b.push("jeu", &[vec![0.4; 8]], 8, 48000, false);
        let out = b.pull(8);
        assert_eq!((out.len(), out[lane][0][3]), (TRACKS + 1, 0.0));
        assert_eq!(b.take_lane(), lane);
    }

    #[test]
    fn sourdine_et_reechantillonnage() {
        let b = Bus::new();
        b.start(48000, 1, 1000, None);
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
    fn decalage_de_synchronisation() {
        let b = Bus::new();
        b.start(1000, 1, 10_000, None);
        // +50 ms à 1 kHz : 50 échantillons de silence devant le son.
        b.set_input("a", InputCfg { mixers: 1, sync_ns: 50_000_000, ..InputCfg::default() });
        b.push("a", &[vec![1.0; 100]], 100, 1000, false);
        let t = b.pull(150);
        assert!(t[0][0][..50].iter().all(|&s| s == 0.0));
        assert!(t[0][0][50..].iter().all(|&s| s == 1.0));
        // Retour à 20 ms : 30 échantillons en attente retirés.
        b.push("a", &[vec![0.5; 100]], 100, 1000, false);
        b.set_input("a", InputCfg { mixers: 1, sync_ns: 20_000_000, ..InputCfg::default() });
        b.push("a", &[vec![0.25; 10]], 10, 1000, false);
        assert_eq!(b.queued("a"), 80);
    }

    /// Avec les DLL d'OBS : 44,1 kHz mono vers 48 kHz stéréo par
    /// swresample, gain 1 sur chaque canal comme libobs.
    #[test]
    fn swresample_si_disponible() {
        let Some(bin) = crate::encoder_props::obs_bin_dir() else { return };
        let b = Bus::new();
        b.start(48000, 2, 1000, Some(bin));
        b.push("a", &[vec![0.5; 4410]], 4410, 44100, false);
        let n = b.queued("a");
        assert!((4700..=4800).contains(&n), "{n}");
        let t = b.pull(n);
        assert!((t[0][0][n / 2] - 0.5).abs() < 1e-3 && (t[0][1][n / 2] - 0.5).abs() < 1e-3);
    }

    /// `should_silence_monitored_source` : une source écoutée quitte les
    /// pistes de la capture du périphérique d'écoute ; le bus d'écoute
    /// n'accepte que les sources déclarées.
    #[test]
    fn deduplication_et_bus_d_ecoute() {
        let b = Bus::new();
        b.start(1000, 1, 10_000, None);
        let ecoute = InputCfg { mixers: 0b11, monitored: true, ..InputCfg::default() };
        b.set_input("micro", ecoute);
        b.set_input("bureau", InputCfg { mixers: 0b01, monitored: true, ..InputCfg::default() });
        b.set_dedup(Some(("bureau".into(), 0b01)));
        b.push("micro", &[vec![0.25; 10]], 10, 1000, false);
        b.push("bureau", &[vec![0.5; 10]], 10, 1000, false);
        let t = b.pull(10);
        assert_eq!(t[0][0][5], 0.5, "piste 1 : le micro y est déjà par la capture");
        assert_eq!(t[1][0][5], 0.25, "piste 2 : la capture n'y est pas");
        let m = Bus::new();
        m.lock().known_only = true;
        m.start(1000, 1, 10_000, None);
        m.push("inconnue", &[vec![1.0; 10]], 10, 1000, false);
        assert_eq!(m.max_queued(), 0);
        m.set_input("micro", InputCfg { mixers: 1, ..InputCfg::default() });
        m.push("micro", &[vec![1.0; 10]], 10, 1000, false);
        assert_eq!(m.max_queued(), 10);
    }

    #[test]
    fn retard_borne() {
        let b = Bus::new();
        b.start(1000, 1, 1000, None);
        b.push("a", &[vec![0.0; 1500]], 1500, 1000, false);
        assert_eq!(b.queued("a"), 500);
    }
}
