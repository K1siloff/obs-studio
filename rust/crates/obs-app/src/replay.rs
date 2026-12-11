//! Tampon de relecture (`replay_buffer` d'`obs-ffmpeg-mux.c`, réglages de
//! `SimpleOutput` et `AdvancedOutput`) :
//!
//! - les paquets encodés restent en mémoire, purgés image clé par image
//!   clé au-delà de `RecRBTime` secondes et, selon le mode, de `RecRBSize`
//!   Mo (`replay_buffer_purge`, toujours plus de deux images clés gardées) ;
//! - « Sauvegarder la relecture » écrit tout ce qui précède l'instant du
//!   clic, horodatages ramenés à zéro piste par piste
//!   (`replay_buffer_save`), dans un fichier nommé par le format des
//!   enregistrements entouré de `RecRBPrefix` / `RecRBSuffix`, écrasé s'il
//!   existe, pendant que le tampon continue ;
//! - mêmes encodeurs, pistes et conteneur que l'enregistrement du profil.
//!   Dans OBS les deux sorties partagent leurs encodeurs ; ici le tampon a
//!   les siens (une pause de l'enregistrement ne l'arrête donc pas).

use crate::mixbus::AUDIO_BLOCK;
use crate::outputs::{FramePump, Img, RecPlan};
use crate::rec_names::NameInfo;
use obs_platform::encode::{Encoder, Muxer, Packet, Streams};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

/// Ce que le tampon garde et où il écrit.
#[derive(Clone, Debug)]
pub struct ReplayPlan {
    /// Encodeurs, pistes, taille : ceux de l'enregistrement.
    pub rec: RecPlan,
    /// Dossier (`directory`).
    pub dir: String,
    /// Format du nom, préfixe et suffixe compris (`format`).
    pub format: String,
    /// Extension (`GetFormatExt`).
    pub ext: String,
    pub no_space: bool,
    /// Conteneur FFmpeg et options du multiplexeur.
    pub container: Option<String>,
    pub muxer: String,
    /// `max_time_sec`, en microsecondes.
    pub max_time: i64,
    /// `max_size_mb`, en octets (0 : pas de limite).
    pub max_size: i64,
    pub info: NameInfo,
}

/// `StartReplayBuffer` : `None` si le profil n'a pas de tampon de
/// relecture (`RecRB` décoché, enregistrement sans perte, sortie FFmpeg).
pub fn plan(
    c: &obs_config::Config,
    profile_dir: &Path,
    obs_dir: Option<&Path>,
    fps: (u32, u32),
) -> Result<Option<ReplayPlan>, String> {
    let advanced = c.get_string("Output", "Mode").is_some_and(|m| m.eq_ignore_ascii_case("Advanced"));
    let int = |s: &str, k: &str, d: i64| if c.get_string(s, k).is_some() { c.get_int(s, k) } else { d };
    let st = |s: &str, k: &str, d: &str| c.get_string(s, k).unwrap_or(d).to_owned();
    let (section, enabled) = if advanced {
        ("AdvOut", c.get_bool("AdvOut", "RecRB") && !st("AdvOut", "RecType", "Standard").eq_ignore_ascii_case("FFmpeg"))
    } else {
        (
            "SimpleOutput",
            c.get_bool("SimpleOutput", "RecRB") && st("SimpleOutput", "RecQuality", "Stream") != "Lossless",
        )
    };
    if !enabled {
        return Ok(None);
    }
    let rec = crate::outputs::plan(c, profile_dir, obs_dir, fps)?;
    let Some((dir, _, no_space, _, _)) = rec.naming.clone() else { return Ok(None) };
    let rb_time = int(section, "RecRBTime", 20);
    let rb_size = int(section, "RecRBSize", 512);
    // `usingRecordingPreset ? rbSize : 0` en simple, `usesBitrate ? 0 :
    // rbSize` en avancé (débit fixe : la durée suffit).
    let max_size = if advanced {
        let shared = st("AdvOut", "RecEncoder", "none") == "none";
        let (id, file) = if shared {
            (st("AdvOut", "Encoder", "obs_x264"), "streamEncoder.json")
        } else {
            (st("AdvOut", "RecEncoder", "obs_x264"), "recordEncoder.json")
        };
        let caps = crate::encoder_props::nvenc_caps().unwrap_or_default();
        let d = crate::outputs::effective(&id, Some(&profile_dir.join(file)), &caps);
        let rc = d.get_string("rate_control");
        let uses_bitrate = ["CBR", "VBR", "ABR"].iter().any(|r| rc.eq_ignore_ascii_case(r));
        if uses_bitrate { 0 } else { rb_size }
    } else if st("SimpleOutput", "RecQuality", "Stream") != "Stream" {
        rb_size
    } else {
        0
    };
    // Préfixe et suffixe : ceux du mode simple, dans les deux modes.
    let format = crate::rec_names::format_string(
        &st("Output", "FilenameFormatting", "%CCYY-%MM-%DD %hh-%mm-%ss"),
        &st("SimpleOutput", "RecRBPrefix", "Replay"),
        &st("SimpleOutput", "RecRBSuffix", ""),
    );
    let rec_format = st(section, "RecFormat2", "hybrid_mp4");
    let mux = st(section, if advanced { "RecMuxerCustom" } else { "MuxerCustom" }, "");
    // Le tampon écrit un fichier ordinaire : un MP4 / MOV hybride devient
    // un MP4 / MOV classique.
    let plain = match rec_format.as_str() {
        "hybrid_mp4" => "mp4",
        "hybrid_mov" => "mov",
        f => f,
    };
    let (container, muxer) = crate::outputs::container(plain, &mux);
    let info = rec.canvas.names();
    Ok(Some(ReplayPlan {
        ext: crate::rec_names::format_ext(&rec_format),
        rec,
        dir,
        format,
        no_space,
        container,
        muxer,
        max_time: rb_time * 1_000_000,
        max_size: max_size.max(0) * 1024 * 1024,
        info,
    }))
}

/// Paquets gardés (`packets`, `cur_size`, `cur_time`, `keyframes`).
#[derive(Default)]
struct Buffer {
    packets: VecDeque<Packet>,
    cur_size: i64,
    cur_time: i64,
    keyframes: usize,
    max_time: i64,
    max_size: i64,
}

impl Buffer {
    /// `purge_front` : vrai si le paquet retiré était une image clé.
    fn purge_front(&mut self) -> bool {
        let Some(p) = self.packets.pop_front() else { return false };
        let key = p.video && p.key;
        if key {
            self.keyframes -= 1;
        }
        match self.packets.front() {
            None => {
                self.cur_size = 0;
                self.cur_time = 0;
            }
            Some(first) => {
                self.cur_time = first.dts_usec();
                self.cur_size -= p.data.len() as i64;
            }
        }
        key
    }

    /// `purge` : jusqu'à la prochaine image clé.
    fn purge(&mut self) {
        if self.purge_front() {
            while let Some(p) = self.packets.front() {
                if p.video && p.key {
                    return;
                }
                self.purge_front();
            }
        }
    }

    /// `replay_buffer_purge` puis mise en file.
    fn push(&mut self, p: Packet) {
        let size = p.data.len() as i64;
        let keep = self.packets.is_empty() || self.keyframes <= 2;
        if !keep {
            let mut skip_time = false;
            if self.max_size > 0 {
                while self.cur_size + size > self.max_size && !self.packets.is_empty() {
                    self.purge();
                }
                // Comme le C : la purge par la durée suit seulement si
                // la file garde encore plus de deux images clés.
                skip_time = self.packets.is_empty() || self.keyframes <= 2;
            }
            if !skip_time {
                while p.dts_usec() - self.cur_time > self.max_time && !self.packets.is_empty() {
                    self.purge();
                }
            }
        }
        if self.packets.is_empty() {
            self.cur_time = p.dts_usec();
        }
        self.cur_size += size;
        if p.video && p.key {
            self.keyframes += 1;
        }
        self.packets.push_back(p);
    }

    /// `replay_buffer_save` : horodatages ramenés à zéro (vidéo par son
    /// premier `pts`, chaque piste audio par son premier `dts`), paquets
    /// rangés par `dts` (`insert_packet`).
    fn snapshot(&self) -> Vec<Packet> {
        let mut video_pts: Option<i64> = None;
        let mut audio_dts: Vec<Option<i64>> = Vec::new();
        let mut out: Vec<Packet> = Vec::with_capacity(self.packets.len());
        for p in &self.packets {
            let mut q = p.clone();
            if q.video {
                let off = *video_pts.get_or_insert(q.pts);
                q.pts -= off;
                q.dts -= off;
            } else {
                if audio_dts.len() <= q.stream {
                    audio_dts.resize(q.stream + 1, None);
                }
                let off = *audio_dts[q.stream].get_or_insert(q.dts);
                q.pts -= off;
                q.dts -= off;
            }
            let at = q.dts_usec();
            let idx = out.iter().rposition(|x| x.dts_usec() < at).map_or(0, |i| i + 1);
            out.insert(idx, q);
        }
        out
    }
}

enum Msg {
    Video(Img, u32, u32, i64),
    Audio(Vec<Vec<Vec<f32>>>, i64),
    /// Sauvegarde demandée à cet instant (µs depuis le début).
    Save(i64),
    /// Nouveau format du nom (`obs_output_update`).
    Format(String),
    Stop,
}

/// Mesures partagées avec le fil.
#[derive(Default)]
pub struct ReplayStats {
    /// Octets gardés en mémoire.
    pub bytes: AtomicU64,
    pub frames: AtomicU64,
    pub lagged: AtomicU64,
    pub skipped: AtomicU64,
    pub error: Mutex<Option<String>>,
    /// Fichiers écrits, pas encore annoncés.
    pub saved: Mutex<Vec<String>>,
    /// Une écriture est en cours.
    pub muxing: AtomicBool,
    pub finished: AtomicBool,
}

/// Tampon de relecture en marche.
pub struct ReplayBuffer {
    pub plan: ReplayPlan,
    tx: SyncSender<Msg>,
    thread: Option<JoinHandle<()>>,
    audio: Option<u64>,
    pub stats: Arc<ReplayStats>,
    pub started: Instant,
    pump: FramePump<Img>,
    /// L'encodeur vidéo prend ses images sur le GPU.
    pub gpu: bool,
}

impl ReplayBuffer {
    pub fn start(plan: ReplayPlan, bin_dir: &Path) -> Result<Self, String> {
        let mut spec = plan.rec.spec.clone();
        // Le conteneur décide des en-têtes globaux des encodeurs.
        spec.url = format!("relecture.{}", plan.ext);
        spec.format = plan.container.clone();
        let (enc, streams) = Encoder::open(bin_dir, &spec)?;
        let gpu = enc.gpu_input();
        let stats = Arc::new(ReplayStats::default());
        let (tx, rx) = sync_channel::<Msg>(256);
        let started = Instant::now();
        let thread = {
            let (st, p, bin) = (stats.clone(), plan.clone(), bin_dir.to_owned());
            let streams = Arc::new(Mutex::new(streams));
            std::thread::Builder::new()
                .name("obs-rs tampon de relecture".into())
                .spawn(move || buffer_loop(enc, &streams, &rx, &st, &p, &bin))
                .map_err(|e| e.to_string())?
        };
        let audio = (!plan.rec.mixes.is_empty()).then(|| {
            let sub = audio_subscriber(tx.clone(), plan.rec.mixes.clone(), started, plan.rec.canvas.sample_rate);
            crate::mixbus::hub().subscribe(
                plan.rec.canvas.sample_rate,
                plan.rec.canvas.channels as usize,
                Some(bin_dir.to_owned()),
                sub,
            )
        });
        Ok(Self { plan, tx, thread: Some(thread), audio, stats, started, pump: FramePump::default(), gpu })
    }

    pub fn frame_due(&mut self) -> Option<i64> {
        let elapsed = self.started.elapsed();
        self.pump.due(elapsed, self.plan.rec.canvas.fps, &self.stats.lagged)
    }

    pub fn push_frame(&mut self, r: obs_video::Readback, pts: i64) {
        self.pump.push(r, pts);
    }

    pub fn flush(&mut self, read: impl Fn(&obs_video::Readback, bool) -> Option<Img>, wait: bool) {
        let (w, h) = self.plan.rec.size;
        let tx = &self.tx;
        self.pump.flush(read, wait, |img, pts| tx.try_send(Msg::Video(img, w, h, pts)).is_ok(), &self.stats.skipped);
    }

    /// `save_replay_proc` : ce qui précède maintenant sera écrit.
    pub fn save(&self) {
        let at = self.started.elapsed().as_micros() as i64;
        let _ = self.tx.send(Msg::Save(at));
    }

    /// Format du nom des prochaines relectures.
    pub fn set_format(&mut self, format: &str) {
        self.plan.format = format.to_owned();
        let _ = self.tx.send(Msg::Format(format.to_owned()));
    }

    pub fn finished(&self) -> bool {
        self.stats.finished.load(Ordering::Acquire)
    }

    /// Arrêt : le fil se termine après une écriture en cours ; l'erreur
    /// éventuelle.
    pub fn stop(mut self) -> Option<String> {
        if let Some(id) = self.audio.take() {
            crate::mixbus::hub().unsubscribe(id);
        }
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.stats.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for ReplayBuffer {
    fn drop(&mut self) {
        if let Some(id) = self.audio.take() {
            crate::mixbus::hub().unsubscribe(id);
        }
        let _ = self.tx.try_send(Msg::Stop);
    }
}

/// Son du tampon : ses pistes, depuis son début.
fn audio_subscriber(tx: SyncSender<Msg>, mixes: Vec<usize>, started: Instant, rate: u32) -> crate::mixbus::Subscriber {
    let mut written: Option<i64> = None;
    Box::new(move |tracks, at| {
        if at < started {
            return true;
        }
        let w = written.get_or_insert_with(|| (at.duration_since(started).as_secs_f64() * f64::from(rate)) as i64);
        let out: Vec<Vec<Vec<f32>>> = mixes.iter().map(|&m| tracks[m].clone()).collect();
        match tx.try_send(Msg::Audio(out, *w)) {
            Err(TrySendError::Disconnected(_)) => return false,
            _ => *w += AUDIO_BLOCK as i64,
        }
        true
    })
}

/// `generate_filename(…, overwrite = true)`.
fn replay_path(plan: &ReplayPlan) -> String {
    let mut dst = plan.dir.replace('\\', "/");
    if !dst.ends_with('/') {
        dst.push('/');
    }
    dst.push_str(&crate::rec_names::generate(
        &plan.ext,
        !plan.no_space,
        &plan.format,
        &chrono::Local::now(),
        &obs_platform::system::time_zone_name(),
        &plan.info,
    ));
    if let Some(parent) = Path::new(&dst).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    dst
}

/// `replay_buffer_mux_thread`.
fn write_replay(
    bin: &Path,
    streams: &Mutex<Streams>,
    plan: &ReplayPlan,
    packets: &[Packet],
    path: &str,
) -> Result<(), String> {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut mux = {
        let s = streams.lock().unwrap_or_else(|e| e.into_inner());
        Muxer::open(bin, &s, path, plan.container.as_deref(), &plan.muxer, &[], cancel)?
    };
    for p in packets {
        mux.write(p)?;
    }
    mux.finish()
}

fn buffer_loop(
    mut enc: Encoder,
    streams: &Arc<Mutex<Streams>>,
    rx: &Receiver<Msg>,
    stats: &Arc<ReplayStats>,
    plan: &ReplayPlan,
    bin: &Path,
) {
    let mut plan = plan.clone();
    let mut buf = Buffer { max_time: plan.max_time, max_size: plan.max_size, ..Buffer::default() };
    let mut save_at: Option<i64> = None;
    let mut writer: Option<JoinHandle<()>> = None;
    let mut v0: Option<i64> = None;
    while let Ok(msg) = rx.recv() {
        let r = match msg {
            Msg::Video(img, w, h, pts) => {
                let base = *v0.get_or_insert(pts);
                stats.frames.fetch_add(1, Ordering::Relaxed);
                img.encode(&mut enc, w, h, pts - base)
            }
            Msg::Audio(tracks, pts) => tracks.iter().enumerate().try_for_each(|(i, planes)| {
                let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
                enc.audio(i, &refs, pts)
            }),
            Msg::Save(at) => {
                save_at = Some(at);
                Ok(())
            }
            Msg::Format(f) => {
                plan.format = f;
                Ok(())
            }
            Msg::Stop => break,
        };
        if let Err(e) = r {
            log::warn!("Replay buffer encoder error: {e}");
            stats.error.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
            break;
        }
        for p in enc.take() {
            let t = p.dts_usec();
            buf.push(p);
            stats.bytes.store(buf.cur_size.max(0) as u64, Ordering::Relaxed);
            let Some(at) = save_at else { continue };
            // Une écriture en cours retarde la suivante.
            if t < at || stats.muxing.load(Ordering::Acquire) {
                continue;
            }
            if let Some(w) = writer.take() {
                let _ = w.join();
            }
            save_at = None;
            let packets = buf.snapshot();
            let path = replay_path(&plan);
            stats.muxing.store(true, Ordering::Release);
            let (st, p, b, s) = (stats.clone(), plan.clone(), bin.to_owned(), streams.clone());
            writer = std::thread::Builder::new()
                .name("obs-rs écriture de relecture".into())
                .spawn(move || {
                    match write_replay(&b, &s, &p, &packets, &path) {
                        Ok(()) => {
                            log::info!("Wrote replay buffer to '{path}'");
                            st.saved.lock().unwrap_or_else(|e| e.into_inner()).push(path);
                        }
                        Err(e) => log::warn!("Could not write replay buffer to '{path}': {e}"),
                    }
                    st.muxing.store(false, Ordering::Release);
                })
                .ok();
            if writer.is_none() {
                stats.muxing.store(false, Ordering::Release);
            }
        }
    }
    if let Some(w) = writer.take() {
        let _ = w.join();
    }
    drop(enc);
    stats.finished.store(true, Ordering::Release);
}

/// Dossier des DLL d'OBS.
pub fn bin_dir() -> Option<PathBuf> {
    crate::outputs::bin_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(video: bool, key: bool, dts_ms: i64, size: usize) -> Packet {
        Packet {
            stream: usize::from(!video),
            data: vec![0; size],
            pts: dts_ms,
            dts: dts_ms,
            duration: 0,
            key,
            video,
            priority: 0,
            tb: (1, 1000),
        }
    }

    /// Purge par la durée : image clé par image clé, au moins trois images
    /// clés gardées avant de purger (`keyframes <= 2`).
    #[test]
    fn purge_par_duree() {
        let mut b = Buffer { max_time: 2_000_000, ..Buffer::default() };
        // Une image clé par seconde, une image par 500 ms.
        for i in 0..20 {
            b.push(pkt(true, i % 2 == 0, i * 500, 10));
        }
        let first = b.packets.front().unwrap().dts_usec();
        let last = b.packets.back().unwrap().dts_usec();
        assert!(b.packets.front().unwrap().key, "commence par une image clé");
        assert!(last - first <= 2_000_000, "{first} → {last}");
        assert!(b.keyframes >= 2);
    }

    /// Purge par la taille.
    #[test]
    fn purge_par_taille() {
        let mut b = Buffer { max_time: i64::MAX / 2, max_size: 1000, ..Buffer::default() };
        for i in 0..40 {
            b.push(pkt(true, i % 4 == 0, i * 100, 100));
        }
        assert!(b.cur_size <= 1000 + 100, "{}", b.cur_size);
        assert!(b.packets.front().unwrap().key);
        assert_eq!(b.cur_size, b.packets.iter().map(|p| p.data.len() as i64).sum::<i64>());
    }

    /// Sauvegarde : vidéo et audio ramenés à zéro, rangés par `dts`.
    #[test]
    fn instantane_range() {
        let mut b = Buffer { max_time: i64::MAX / 2, ..Buffer::default() };
        b.push(pkt(true, true, 1000, 1));
        b.push(pkt(false, true, 980, 1));
        b.push(pkt(true, false, 1033, 1));
        b.push(pkt(false, true, 1001, 1));
        let s = b.snapshot();
        let order: Vec<(bool, i64)> = s.iter().map(|p| (p.video, p.dts)).collect();
        // À `dts` égal, `insert_packet` place le dernier venu devant.
        assert_eq!(order, [(false, 0), (true, 0), (false, 21), (true, 33)]);
    }
}
