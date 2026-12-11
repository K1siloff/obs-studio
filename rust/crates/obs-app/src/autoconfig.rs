//! Assistant de configuration automatique (`frontend/wizards/AutoConfig*.cpp`,
//! menu Outils) : usage, vidéo, informations de flux, puis une série
//! d'essais réels avant d'écrire les réglages du profil.
//!
//! - Test de bande passante : une diffusion d'essai de 128x128 à 60 images
//!   par seconde (x264 « veryfast » CBR, AAC 32 kbps, image de bruit et
//!   silence comme `TestMode`) vers chaque serveur retenu ; 2,5 s ignorées
//!   puis 10 s mesurées, sans reconnexion. La clé de Twitch et d'Amazon IVS
//!   reçoit `?bandwidthtest`, celle de Restream `?test=true`.
//! - Essai logiciel : x264 encode du bruit à chaque résolution de l'échelle
//!   pendant 5 s ; plus de 10 images perdues (file de 6 images de
//!   `video_output`, encodeur trop lent) écartent la résolution.
//! - Encodeur matériel préféré : la résolution est estimée sans essai,
//!   comme `FindIdealHardwareResolution`.
//!
//! Les calculs sont dans [`crate::autoconfig_calc`], comparés au C d'OBS.
//! Vidéo multipiste de Twitch : la case envoie la description de
//! l'ordinateur au service, qui répond par les qualités à encoder ; leur
//! débit total est celui que le test de bande passante essaie.

use crate::App;
use crate::autoconfig_calc::{self as ac, Res, ServerInfo};
use crate::outputs::Canvas;
use crate::services::{CUSTOM_SERVER, Catalog};
use crate::streaming::{State, StreamPlan, Streaming};
use crate::theme::*;
use eframe::egui::{self, RichText, Stroke, Vec2};
use obs_config::{Config, OpenType};
use obs_data::Data;
use obs_platform::encode::{AudioSpec, Encoder, Spec, VideoSpec};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TrySendError, channel, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const TITLE_TEXT: &str = "Assistant de Configuration automatique";
const TEST_BW: &str = "Test de la bande passante en cours, cela peut prendre quelques minutes...";
const TEST_SE: &str = "Test de l'encodeur de streaming, veuillez patienter un instant...";
const TEST_RE: &str = "Test de l'encodeur d'enregistrement, veuillez patienter un instant...";
const TEST_RES_FAIL: &str = "L'encodeur n'a pas pu être démarré";
const TEST_BW_NO_OUTPUT: &str = "Aucune sortie pour le protocole de ce service n'a été trouvé";
const TEST_BW_CONNECT_FAIL: &str =
    "Impossible de se connecter aux serveurs, veuillez vérifier votre connexion internet et réessayez.";
const STARTING_SEPARATOR: &str = "\n==== Auto-config wizard testing commencing ======\n";
const STOPPING_SEPARATOR: &str = "\n==== Auto-config wizard testing stopping ========\n";
const SHOW_ALL: &str = "Afficher tout...";
const CUSTOM: &str = "Personnalisé...";
const KEY_TOOLTIP: &str = "RIST : entrez la clé de chiffrement.\nRTMP : entrez la clé fournie par le service.\nSRT : entrez le streamid si le service en utilise un.";

/// `AutoConfig::Type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Streaming,
    Recording,
    VirtualCam,
}

/// `AutoConfig::Encoder`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Enc {
    X264,
    Nvenc,
    Qsv,
    Amd,
    Apple,
    Stream,
}

impl Enc {
    /// `GetEncoderId` : valeur de `[SimpleOutput]`.
    fn id(self) -> &'static str {
        match self {
            Enc::Nvenc => "nvenc",
            Enc::Qsv => "qsv",
            Enc::Amd => "amd",
            Enc::Apple => "apple_h264",
            _ => "x264",
        }
    }

    /// `encName` de `FinalizeResults`.
    fn name(self) -> &'static str {
        match self {
            Enc::X264 => "Logiciel (x264)",
            Enc::Nvenc => "Matériel (NVENC, H.264)",
            Enc::Qsv => "Matériel (QSV, H.264)",
            Enc::Amd => "Matériel (AMD, H.264)",
            Enc::Apple => "Matériel (Apple, H.264)",
            Enc::Stream => "Identique au stream",
        }
    }
}

/// `AutoConfig::Quality`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quality {
    Stream,
    High,
}

/// `AutoConfig::FPSType`, dans l'ordre de la liste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FpsType {
    PreferHighFps,
    PreferHighRes,
    UseCurrent,
    Fps30,
    Fps60,
}

const FPS_TYPES: [FpsType; 5] =
    [FpsType::PreferHighFps, FpsType::PreferHighRes, FpsType::UseCurrent, FpsType::Fps30, FpsType::Fps60];

/// Vidéo multipiste (`multitrackVideo`, `testMultitrackVideo`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Multitrack {
    /// Case cochée, pour Twitch.
    pub test: bool,
    /// Le service a donné une configuration.
    pub ok: bool,
    pub target: Option<i32>,
    pub bitrate: Option<i32>,
    /// Serveurs de la configuration (`serviceConfigServers`).
    pub servers: Vec<String>,
    /// Case pas proposée (page d'accueil) : réglages du profil gardés.
    pub unasked: bool,
}

impl Multitrack {
    /// Débit que la connexion permet, une fois mesuré.
    fn measured(&mut self, ideal: i32) {
        if self.test && self.ok && self.bitrate.is_none() {
            self.bitrate = Some(ideal);
        }
    }
}

/// État de l'assistant (membres d'`AutoConfig`), aux mêmes valeurs de départ.
#[derive(Clone, Debug)]
pub(crate) struct Wiz {
    pub kind: Kind,
    pub service: ac::Service,
    pub recording_quality: Quality,
    pub recording_encoder: Enc,
    pub streaming_encoder: Enc,
    pub fps_type: FpsType,
    pub ideal_bitrate: i32,
    pub base: (i32, i32),
    pub ideal_res: (i32, i32),
    pub ideal_fps: (i32, i32),
    pub service_name: String,
    pub server_name: String,
    pub server: String,
    pub key: String,
    pub hardware: bool,
    pub nvenc: bool,
    pub qsv: bool,
    pub amd: bool,
    pub apple: bool,
    pub starting_bitrate: i32,
    pub custom_server: bool,
    pub bandwidth_test: bool,
    /// `testRegions` et les régions cochées.
    pub regions: ac::Regions,
    pub twitch_auto: bool,
    pub ivs_auto: bool,
    pub prefer_high_fps: bool,
    pub prefer_hardware: bool,
    pub specific_fps: (i32, i32),
    pub mt: Multitrack,
}

impl Default for Wiz {
    fn default() -> Self {
        Self {
            kind: Kind::Streaming,
            service: ac::Service::Other,
            recording_quality: Quality::Stream,
            recording_encoder: Enc::Stream,
            streaming_encoder: Enc::X264,
            fps_type: FpsType::PreferHighFps,
            ideal_bitrate: 2500,
            base: (1920, 1080),
            ideal_res: (1280, 720),
            ideal_fps: (60, 1),
            service_name: String::new(),
            server_name: String::new(),
            server: String::new(),
            key: String::new(),
            hardware: false,
            nvenc: false,
            qsv: false,
            amd: false,
            apple: false,
            starting_bitrate: 2500,
            custom_server: false,
            bandwidth_test: false,
            regions: ac::Regions { test: true, us: true, eu: true, asia: true, other: true },
            twitch_auto: false,
            ivs_auto: false,
            prefer_high_fps: false,
            prefer_hardware: false,
            specific_fps: (0, 0),
            mt: Multitrack::default(),
        }
    }
}

/// Ce que les essais lisent de l'ordinateur et du profil.
#[derive(Clone)]
pub(crate) struct Env {
    /// DLL FFmpeg d'OBS (encodeurs, sorties).
    pub bin: Option<PathBuf>,
    /// `plugin_config/rtmp-services` d'OBS.
    pub plugin_config: Option<PathBuf>,
    /// Dossier d'OBS (encodeurs chargés).
    pub obs_dir: Option<PathBuf>,
    /// `[Video] AdapterIdx`, `[Audio] LowLatencyAudioBuffering`.
    pub adapter: i64,
    pub low_latency: bool,
    /// Vidéo et son du profil (sortie et fréquence actuelles).
    pub canvas: Canvas,
    pub pcores: i32,
    pub lcores: i32,
    /// Durée d'un essai d'encodage (5 s).
    pub encode: Duration,
    /// Début ignoré du test de bande passante (2,5 s), puis mesure (10 s).
    pub warmup: Duration,
    pub measure: Duration,
}

impl Env {
    fn catalog(&self) -> Catalog {
        Catalog::load(self.plugin_config.as_deref())
    }

    fn output_fps(&self) -> f64 {
        f64::from(self.canvas.fps.0) / f64::from(self.canvas.fps.1.max(1))
    }
}

/// Messages du fil des essais vers la page.
enum Ev {
    Label(&'static str),
    Sub(String),
    Progress(i32),
    Fail(String),
    Done(Box<Wiz>, Vec<(String, String)>),
}

/// `rand()` de la bibliothèque C de Microsoft (graine 1), pour
/// `rand_float` de `TestMode`.
struct MsRand(u32);

impl MsRand {
    fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.0 >> 16) & 0x7fff) as i32
    }

    fn float(&mut self) -> f32 {
        (f64::from(self.next()) / 32767.0) as f32
    }
}

/// Images de `TestMode::render_rand` : la technique « Random » de
/// `solid.effect`, `0.5 + 0.5 * frac(sin(dot(pos, rv.xy)) * rv.z)` par
/// canal, au centre de chaque pixel.
fn noise_frames(cx: u32, cy: u32, count: usize, rng: &mut MsRand) -> Vec<Arc<Vec<u8>>> {
    (0..count)
        .map(|_| {
            let mut rv = [[0f32; 3]; 3];
            for v in &mut rv {
                *v = [rng.float() * 100.0, rng.float() * 100.0, rng.float() * 50000.0 + 10000.0];
            }
            let mut img = vec![255u8; cx as usize * cy as usize * 4];
            let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
            let rows = (cy as usize).div_ceil(threads).max(1);
            std::thread::scope(|s| {
                for (band, chunk) in img.chunks_mut(rows * cx as usize * 4).enumerate() {
                    s.spawn(move || {
                        for (i, px) in chunk.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            let x = (i % cx as usize) as f32 + 0.5;
                            let y = (band * rows + i / cx as usize) as f32 + 0.5;
                            for c in 0..3 {
                                let r = rv[c];
                                let s = (x * r[0] + y * r[1]).sin() * r[2];
                                let v = 0.5 + 0.5 * (s - s.floor());
                                px[c] = (v * 255.0 + 0.5) as u8;
                            }
                        }
                    });
                }
            });
            Arc::new(img)
        })
        .collect()
}

/// Images et silence envoyés à la diffusion d'essai, au rythme réel.
struct Feeder {
    frames: Vec<Arc<Vec<u8>>>,
    fps: (u32, u32),
    rate: u32,
    channels: usize,
    start: Instant,
    video: i64,
    audio: i64,
}

impl Feeder {
    fn pump(&mut self, s: &Streaming) {
        let el = self.start.elapsed().as_secs_f64();
        let due = (el * f64::from(self.fps.0) / f64::from(self.fps.1.max(1))) as i64;
        while self.video <= due {
            let img = self.frames[self.video as usize % self.frames.len()].clone();
            s.send_video(img, self.video);
            self.video += 1;
        }
        let block = crate::mixbus::AUDIO_BLOCK as i64;
        let due = (el * f64::from(self.rate)) as i64;
        while self.audio + block <= due {
            s.send_audio(vec![vec![0.0; block as usize]; self.channels], self.audio);
            self.audio += block;
        }
    }
}

/// `FindProtocol` d'une adresse personnalisée (`rtmp_custom`).
fn custom_protocol(server: &str) -> &'static str {
    if server.starts_with("rtmps://") {
        "RTMPS"
    } else if server.starts_with("srt://") {
        "SRT"
    } else if server.starts_with("rist://") {
        "RIST"
    } else {
        "RTMP"
    }
}

/// Fil des essais (`AutoConfigTestPage`).
struct Tester {
    env: Env,
    tx: Sender<Ev>,
    cancel: Arc<AtomicBool>,
    software_tested: bool,
    rng: MsRand,
}

impl Tester {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    fn sub(&self, s: impl Into<String>) {
        let _ = self.tx.send(Ev::Sub(s.into()));
    }

    fn progress(&self, p: i32) {
        let _ = self.tx.send(Ev::Progress(p));
    }

    fn fail(&self, msg: &str) -> Option<()> {
        let _ = self.tx.send(Ev::Fail(msg.to_owned()));
        None
    }

    /// Configuration de la vidéo multipiste : le débit total demandé est
    /// celui à essayer. Un service muet laisse la diffusion ordinaire.
    fn multitrack(&mut self, w: &mut Wiz) {
        use crate::multitrack as mt;
        let catalog = self.env.catalog();
        let url =
            mt::config_url(&catalog.link(&w.service_name, "multitrack_video_configuration_url").unwrap_or_default());
        let name = catalog.multitrack(&w.service_name).unwrap_or_else(|| "Vidéo multipiste".into());
        let c = &self.env.canvas;
        let canvases = [mt::CanvasInfo { uuid: None, output: c.output, base: c.base }];
        let post = mt::post_data(
            &mt::Preferences {
                key: &w.key,
                max_bitrate: None,
                max_tracks: None,
                vod: false,
                canvases: &canvases,
                fps: c.fps,
                sample_rate: c.sample_rate,
                channels: c.channels,
                adapter: self.env.adapter,
                low_latency: self.env.low_latency,
            },
            &crate::encoders::Encoders::load(self.env.obs_dir.as_deref()),
            mt::capabilities(),
        );
        match mt::fetch(&url, &post, &name) {
            Ok((config, _)) => {
                w.mt.servers = mt::addresses(&config);
                let total = mt::bitrates(&config).0 as i32;
                if total > 0 {
                    w.starting_bitrate = total;
                    w.ideal_bitrate = total;
                    w.mt.target = Some(total);
                    w.mt.ok = true;
                }
            }
            Err(mt::Error::Warning(e) | mt::Error::Critical(e)) => log::warn!("Multitrack video test: {e}"),
        }
    }

    /// `TestBandwidthThread`.
    fn bandwidth(&mut self, w: &mut Wiz) -> Option<()> {
        self.progress(0);
        self.sub("");
        let catalog = self.env.catalog();
        let Some(bin) = self.env.bin.clone() else { return self.fail(TEST_BW_CONNECT_FAIL) };
        let key = ac::test_key(&w.key, w.service, &w.service_name);

        // x264 « veryfast » CBR au débit de départ, image clé toutes les
        // 2 s ; AAC à 32 kbps ; puis les réglages du service (débit maximal
        // pour du 128x128 à 60).
        let mut vd = Data::new();
        crate::encoder_props::defaults("obs_x264", &crate::encoder_props::NvCaps::default(), &mut vd);
        vd.set_int("bitrate", i64::from(w.starting_bitrate));
        vd.set_string("rate_control", "CBR");
        vd.set_string("preset", "veryfast");
        vd.set_int("keyint_sec", 2);
        let mut akbps = 32i64;
        let protocol = if w.custom_server {
            custom_protocol(&w.server).to_owned()
        } else {
            if let Some(rec) = catalog.find(&w.service_name).and_then(|(v, _)| v.get("recommended").cloned()) {
                let max = catalog.recommended(&w.service_name, (128, 128), 60.0).video_bitrate;
                crate::streaming::apply_service(&rec, max, &mut vd, &mut akbps);
            }
            catalog.protocol(&w.service_name)
        };

        // Serveurs : l'adresse personnalisée, sinon ceux du service que les
        // régions cochées laissent passer.
        let servers = if w.custom_server {
            vec![ServerInfo::new(&w.server, &w.server)]
        } else {
            catalog
                .servers(&w.service_name)
                .into_iter()
                .filter(|(_, u)| u != CUSTOM_SERVER)
                .filter(|(n, _)| ac::can_test_server(n, w.service, &w.regions))
                .map(|(n, u)| ServerInfo::new(&n, &u))
                .collect()
        };
        let servers = ac::servers_to_test(servers, w.service, &w.service_name, w.twitch_auto, w.ivs_auto);
        let mut servers =
            ac::with_config_servers(servers, &w.mt.servers, w.service == ac::Service::Twitch && w.twitch_auto);
        if w.mt.ok {
            vd.set_int("bitrate", i64::from(w.starting_bitrate));
        }

        // Sortie du protocole : RTMP(S), HLS, SRT et RIST.
        if !matches!(protocol.as_str(), "RTMP" | "RTMPS" | "HLS" | "SRT" | "RIST") {
            return self.fail(TEST_BW_NO_OUTPUT);
        }

        let fps = (60u32, 1u32);
        let (vcodec, vopts) = match crate::outputs::video_encoder("obs_x264", &vd, fps) {
            Ok(v) => v,
            Err(_) => return self.fail(TEST_BW_CONNECT_FAIL),
        };
        let mut canvas = self.env.canvas.clone();
        canvas.output = (128, 128);
        canvas.fps = fps;
        let frames = noise_frames(128, 128, 30, &mut self.rng);
        let count = servers.len();
        let mut success = false;
        for (i, server) in servers.iter_mut().enumerate() {
            self.progress(((i + 1) * 100 / count) as i32);
            self.sub(format!("Connexion à : {}...", server.name));
            let endpoint = if w.custom_server {
                Ok((server.address.clone(), key.clone(), None))
            } else {
                crate::streaming::common_server(&catalog, &w.service_name, &server.address, &key)
            };
            let Ok((url, skey, auth)) = endpoint else { continue };
            let proto = if url.starts_with("rtmps://") { "RTMPS" } else { protocol.as_str() };
            let Ok(target) =
                crate::streaming::target(proto, &url, &skey, auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str())), 2)
            else {
                continue;
            };
            let plan = StreamPlan {
                spec: Spec {
                    url: target.url.clone(),
                    format: Some(target.format.to_owned()),
                    muxer: String::new(),
                    video: Some(VideoSpec {
                        codec: vcodec.clone(),
                        width: 128,
                        height: 128,
                        fps,
                        options: vopts.clone(),
                        color: canvas.color,
                        full_range: canvas.full_range,
                        pix_fmt: canvas.pix_fmt.to_owned(),
                    }),
                    audio: vec![AudioSpec {
                        codec: "aac".into(),
                        sample_rate: canvas.sample_rate,
                        channels: canvas.channels,
                        bitrate: akbps as u32,
                        title: String::new(),
                        options: Vec::new(),
                    }],
                },
                target,
                size: (128, 128),
                scale_type: canvas.scale_type,
                encoder_priority: false,
                extras: Vec::new(),
                vertical: Vec::new(),
                mixes: vec![0],
                multitrack: None,
                own_video: None,
                canvas: canvas.clone(),
                delay: Duration::ZERO,
                preserve: false,
                reconnect: None,
                service: if w.custom_server { protocol.clone() } else { w.service_name.clone() },
            };
            // `connect_time_ms` : ici, de l'ouverture à la connexion établie
            // (librtmp ne mesure que la connexion TCP, qu'aucune sortie
            // FFmpeg ne donne à part).
            let opened = Instant::now();
            let Ok(mut s) = Streaming::start_test(plan, &bin) else { continue };
            let mut feed = Feeder {
                frames: frames.clone(),
                fps,
                rate: canvas.sample_rate,
                channels: canvas.channels as usize,
                start: Instant::now(),
                video: 0,
                audio: 0,
            };
            let stopped = |s: &Streaming| s.finished() || s.stats.error.lock().map(|e| e.is_some()).unwrap_or(true);
            let connected = |s: &Streaming| s.stats.state() == Some(State::Live);
            // Connexion.
            while !self.cancelled() && !connected(&s) && !stopped(&s) {
                feed.pump(&s);
                std::thread::sleep(Duration::from_millis(5));
            }
            if self.cancelled() {
                s.request_stop(|_, _| None, true);
                let _ = s.join();
                return None;
            }
            if !connected(&s) {
                let _ = s.join();
                continue;
            }
            let ms = opened.elapsed().as_millis() as i32;
            self.sub(format!("Test de la bande passante pour : {}", server.name));
            // 2,5 s ignorées (mise en tampon), puis 10 s mesurées.
            let run = |me: &Self, s: &Streaming, feed: &mut Feeder, d: Duration| {
                let end = Instant::now() + d;
                while Instant::now() < end && !me.cancelled() && !stopped(s) {
                    feed.pump(s);
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            run(self, &s, &mut feed, self.env.warmup);
            if stopped(&s) {
                let _ = s.join();
                continue;
            }
            if self.cancelled() {
                s.request_stop(|_, _| None, true);
                let _ = s.join();
                return None;
            }
            let start_bytes = s.stats.bytes.load(Ordering::Acquire) as i32;
            let t_start = Instant::now();
            run(self, &s, &mut feed, self.env.measure);
            if stopped(&s) {
                let _ = s.join();
                continue;
            }
            if self.cancelled() {
                s.request_stop(|_, _| None, true);
                let _ = s.join();
                return None;
            }
            s.request_stop(|_, _| None, false);
            let deadline = Instant::now() + Duration::from_secs(15);
            while !s.finished() && Instant::now() < deadline && !self.cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            let total_time = t_start.elapsed().as_nanos() as u64;
            let total_bytes = (s.stats.bytes.load(Ordering::Acquire) as i32).wrapping_sub(start_bytes);
            let dropped = s.stats.dropped.load(Ordering::Acquire) > 0;
            let _ = s.join();
            server.bitrate = ac::server_bitrate(total_bytes, total_time, dropped, w.starting_bitrate);
            server.ms = ms;
            log::info!("Bandwidth test: {} kbps, {} ms", server.bitrate, server.ms);
            success = true;
        }
        if !success {
            return self.fail(TEST_BW_CONNECT_FAIL);
        }
        let (server, name, bitrate) = ac::best_server(&servers);
        w.server = server;
        w.server_name = name;
        w.ideal_bitrate = bitrate;
        Some(())
    }

    /// Une résolution encodée par x264 pendant `encode` : nombre d'images
    /// perdues faute de place dans la file de 6 images.
    fn encode_run(&mut self, bin: &Path, r: Res, settings: &Data) -> Result<u64, String> {
        let fps = (r.fps_num as u32, r.fps_den as u32);
        let (codec, options) = crate::outputs::video_encoder("obs_x264", settings, fps)?;
        // `obs_reset_video` : largeur multiple de 4, hauteur paire.
        let (cx, cy) = (r.cx as u32 & 0xFFFF_FFFC, r.cy as u32 & 0xFFFF_FFFE);
        let c = &self.env.canvas;
        let spec = Spec {
            url: String::new(),
            format: Some("null".into()),
            muxer: String::new(),
            video: Some(VideoSpec {
                codec,
                width: cx,
                height: cy,
                fps,
                options,
                color: c.color,
                full_range: c.full_range,
                pix_fmt: c.pix_fmt.to_owned(),
            }),
            audio: Vec::new(),
        };
        let frames = noise_frames(cx, cy, 6, &mut self.rng);
        let (enc, _streams) = Encoder::open(bin, &spec)?;
        let (ftx, frx) = sync_channel::<(Arc<Vec<u8>>, i64)>(6);
        let worker = std::thread::Builder::new()
            .name("obs-rs essai d'encodage".into())
            .spawn(move || {
                let mut enc = enc;
                while let Ok((img, pts)) = frx.recv() {
                    if enc.video(&img, cx, cy, pts).is_err() {
                        return;
                    }
                    drop(enc.take());
                }
                let _ = enc.finish();
            })
            .map_err(|e| e.to_string())?;
        let start = Instant::now();
        let mut next = 0i64;
        let mut skipped = 0u64;
        while start.elapsed() < self.env.encode && !self.cancelled() {
            let due = (start.elapsed().as_secs_f64() * f64::from(fps.0) / f64::from(fps.1.max(1))) as i64;
            while next <= due {
                match ftx.try_send((frames[next as usize % frames.len()].clone(), next)) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => skipped += 1,
                    Err(TrySendError::Disconnected(_)) => return Err("encodeur arrêté".into()),
                }
                next += 1;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(ftx);
        let _ = worker.join();
        Ok(skipped)
    }

    /// `TestSoftwareEncoding`.
    fn software(&mut self, w: &mut Wiz) -> Option<()> {
        self.sub("");
        let Some(bin) = self.env.bin.clone() else { return self.fail(TEST_RES_FAIL) };
        let mut vs = Data::new();
        crate::encoder_props::defaults("obs_x264", &crate::encoder_props::NvCaps::default(), &mut vs);
        if w.kind != Kind::Recording {
            vs.set_int("keyint_sec", 2);
            vs.set_int("bitrate", i64::from(w.ideal_bitrate));
            vs.set_string("rate_control", "CBR");
            vs.set_string("profile", "main");
            vs.set_string("preset", "veryfast");
        } else {
            vs.set_int("crf", 20);
            vs.set_string("rate_control", "CRF");
            vs.set_string("profile", "high");
            vs.set_string("preset", "veryfast");
        }
        let l = ac::Limits {
            base: ac::calc_base_res(w.base.0, w.base.1),
            specific: w.specific_fps,
            recording: w.kind == Kind::Recording,
            ideal_bitrate: w.ideal_bitrate,
            max_rate: ac::software_max_rate(self.env.pcores, self.env.lcores),
        };
        let steps = ac::steps(w.specific_fps.0 != 0 && w.specific_fps.1 != 0);
        let count = steps.len();
        let mut results = Vec::new();
        for (i, step) in steps.into_iter().enumerate() {
            self.progress(((i + 1) * 100 / count) as i32);
            let Some(r) = ac::software_candidate(step, &l, results.len()) else { continue };
            self.sub(format!("Test {}x{} {} FPS...", r.cx, r.cy, ac::fps_text(r.fps_num, r.fps_den, 2)));
            if self.cancelled() {
                return None;
            }
            match self.encode_run(&bin, r, &vs) {
                Ok(skipped) => {
                    log::info!("Encoding test {}x{} {}/{}: {skipped} skipped frames", r.cx, r.cy, r.fps_num, r.fps_den);
                    if step.force || skipped <= 10 {
                        results.push(r);
                    }
                }
                Err(e) => {
                    log::warn!("Encoding test failed: {e}");
                    return self.fail(TEST_RES_FAIL);
                }
            }
            if self.cancelled() {
                return None;
            }
        }
        let Some(r) = ac::pick(&mut results, w.specific_fps.0, w.prefer_high_fps) else {
            return self.fail(TEST_RES_FAIL);
        };
        w.ideal_res = (r.cx, r.cy);
        w.ideal_fps = (r.fps_num, r.fps_den);
        let upper = ac::upper_bitrate(r, w.streaming_encoder == Enc::X264);
        w.mt.measured(w.ideal_bitrate);
        if w.ideal_bitrate > upper {
            w.ideal_bitrate = upper;
        }
        self.software_tested = true;
        Some(())
    }

    /// `FindIdealHardwareResolution`.
    fn hardware(&mut self, w: &mut Wiz) -> Option<()> {
        let l = ac::Limits {
            base: ac::calc_base_res(w.base.0, w.base.1),
            specific: w.specific_fps,
            recording: w.kind == Kind::Recording,
            ideal_bitrate: w.ideal_bitrate,
            max_rate: ac::hardware_max_rate(self.env.pcores),
        };
        let Some(r) = ac::hardware_resolution(&l, w.streaming_encoder == Enc::Nvenc, w.prefer_high_fps) else {
            return self.fail(TEST_RES_FAIL);
        };
        w.ideal_res = (r.cx, r.cy);
        w.ideal_fps = (r.fps_num, r.fps_den);
        Some(())
    }

    fn hardware_encoder(w: &Wiz) -> Enc {
        if w.nvenc {
            Enc::Nvenc
        } else if w.qsv {
            Enc::Qsv
        } else if w.apple {
            Enc::Apple
        } else {
            Enc::Amd
        }
    }

    /// `TestStreamEncoderThread`.
    fn stream_encoder(&mut self, w: &mut Wiz) -> Option<()> {
        let prefer = w.prefer_hardware;
        if !self.software_tested && (!prefer || !w.hardware) {
            self.software(w)?;
        }
        w.streaming_encoder = if self.software_tested { Enc::X264 } else { Self::hardware_encoder(w) };
        // Sous Linux, QSV ne garantit pas le CBR : retour à x264.
        if cfg!(target_os = "linux") && w.streaming_encoder == Enc::Qsv {
            w.streaming_encoder = Enc::X264;
            self.software(w)?;
        }
        if prefer && !self.software_tested && w.hardware {
            self.hardware(w)?;
        }
        Some(())
    }

    /// `TestRecordingEncoderThread`.
    fn recording_encoder(&mut self, w: &mut Wiz) -> Option<()> {
        if !w.hardware && !self.software_tested {
            self.software(w)?;
        }
        if w.kind == Kind::Recording && w.hardware {
            self.hardware(w)?;
        }
        w.recording_quality = Quality::High;
        let recording_only = w.kind == Kind::Recording;
        w.recording_encoder = if w.hardware { Self::hardware_encoder(w) } else { Enc::X264 };
        if w.recording_encoder != Enc::Nvenc && !recording_only {
            w.recording_encoder = Enc::Stream;
            w.recording_quality = Quality::Stream;
        }
        Some(())
    }
}

/// `NextStage` du début à la fin, dans un fil.
fn run_tests(mut w: Wiz, env: Env, tx: Sender<Ev>, cancel: Arc<AtomicBool>) {
    let mut t = Tester { env, tx, cancel, software_tested: false, rng: MsRand(1) };
    let ok = (|| {
        if w.kind == Kind::Streaming {
            if w.mt.test {
                let _ = t.tx.send(Ev::Label(TEST_BW));
                t.sub("Récupération de la configuration de la vidéo multipiste...");
                t.multitrack(&mut w);
                t.sub("");
            }
            if t.cancelled() {
                return None;
            }
            if w.bandwidth_test {
                let _ = t.tx.send(Ev::Label(TEST_BW));
                t.bandwidth(&mut w)?;
                t.sub("");
            }
            let _ = t.tx.send(Ev::Label(TEST_SE));
            t.stream_encoder(&mut w)?;
            t.sub("");
        }
        let _ = t.tx.send(Ev::Label(TEST_RE));
        t.recording_encoder(&mut w)?;
        t.sub("");
        Some(())
    })();
    if ok.is_some() && !t.cancelled() {
        let rows = finalize(&mut w, &t.env);
        let _ = t.tx.send(Ev::Done(Box::new(w), rows));
    }
}

/// `FinalizeResults` : réglages du service appliqués au débit retenu,
/// résolution et fréquence ramenées à celles qu'il accepte, puis les lignes
/// du résultat.
pub(crate) fn finalize(w: &mut Wiz, env: &Env) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let row = |rows: &mut Vec<(String, String)>, k: &str, v: String| rows.push((k.to_owned(), v));
    if w.kind == Kind::Streaming {
        w.mt.measured(w.ideal_bitrate);
        let mut vd = Data::new();
        vd.set_int("bitrate", i64::from(w.ideal_bitrate));
        let (mut list, mut max_fps) = (Vec::new(), 0);
        if !w.custom_server {
            let catalog = env.catalog();
            if let Some(rec) = catalog.find(&w.service_name).and_then(|(v, _)| v.get("recommended").cloned()) {
                let max = catalog.recommended(&w.service_name, env.canvas.output, env.output_fps()).video_bitrate;
                let mut audio = 0;
                crate::streaming::apply_service(&rec, max, &mut vd, &mut audio);
            }
            (list, max_fps) = catalog.limits(&w.service_name);
        }
        let list: Vec<(i32, i32)> = list.into_iter().map(|(a, b)| (a as i32, b as i32)).collect();
        if !list.is_empty() {
            ac::set_closest_res(&mut w.ideal_res.0, &mut w.ideal_res.1, &list);
        }
        if max_fps > 0 {
            let ideal = f64::from(w.ideal_fps.0) / f64::from(w.ideal_fps.1);
            if ideal > max_fps as f64 {
                w.ideal_fps = (max_fps as i32, 1);
            }
        }
        w.ideal_bitrate = vd.get_int("bitrate") as i32;
        if !w.custom_server {
            row(&mut rows, "Service", w.service_name.clone());
        }
        row(&mut rows, "Serveur", w.server_name.clone());
        row(&mut rows, "Vidéo multipiste", if w.mt.ok { "Oui" } else { "Non" }.into());
        if w.mt.ok {
            for k in ["Débit vidéo", "Encodeur de streaming", "Résolution (à l'échelle) de streaming"] {
                row(&mut rows, k, "Automatique".into());
            }
        } else {
            row(&mut rows, "Débit vidéo", w.ideal_bitrate.to_string());
            row(&mut rows, "Encodeur de streaming", w.streaming_encoder.name().into());
        }
    }
    if w.recording_encoder != Enc::Stream || w.recording_quality != Quality::Stream {
        row(&mut rows, "Encodeur d'enregistrement", w.recording_encoder.name().into());
    }
    let quality = match w.recording_quality {
        Quality::High => "Haute qualité, taille de fichier moyenne",
        Quality::Stream => "Identique au stream",
    };
    row(&mut rows, "Qualité d'enregistrement", quality.into());
    row(&mut rows, "Résolution de base (canevas)", format!("{}x{}", w.base.0, w.base.1));
    row(&mut rows, "Résolution de Sortie (mise à l'échelle)", format!("{}x{}", w.ideal_res.0, w.ideal_res.1));
    row(&mut rows, "FPS (débit d'images)", ac::fps_text(w.ideal_fps.0, w.ideal_fps.1, 2));
    rows
}

/// `SaveStreamSettings` puis `SaveSettings` : `service.json` refait à neuf
/// (diffusion), puis `basic.ini`.
pub(crate) fn save(
    w: &Wiz,
    auth: Option<&str>,
    profile_dir: &Path,
    c: &mut Config,
    catalog: &Catalog,
) -> Result<(), String> {
    if w.kind == Kind::Streaming {
        save_service(w, auth, profile_dir, c, catalog)?;
        c.set_int("SimpleOutput", "VBitrate", i64::from(w.ideal_bitrate));
        c.set_string("SimpleOutput", "StreamEncoder", w.streaming_encoder.id());
        c.remove_value("SimpleOutput", "UseAdvanced");
        if !w.mt.unasked {
            save_multitrack(&w.mt, c);
        }
    }
    if w.recording_encoder != Enc::Stream {
        c.set_string("SimpleOutput", "RecEncoder", w.recording_encoder.id());
    }
    let quality = if w.recording_quality == Quality::High { "Small" } else { "Stream" };
    c.set_string("Output", "Mode", "Simple");
    c.set_string("SimpleOutput", "RecQuality", quality);
    c.set_int("Video", "BaseCX", i64::from(w.base.0));
    c.set_int("Video", "BaseCY", i64::from(w.base.1));
    c.set_int("Video", "OutputCX", i64::from(w.ideal_res.0));
    c.set_int("Video", "OutputCY", i64::from(w.ideal_res.1));
    if w.fps_type != FpsType::UseCurrent {
        c.set_uint("Video", "FPSType", 0);
        c.set_string("Video", "FPSCommon", &w.ideal_fps.0.to_string());
    }
    c.save_safe("tmp", None).map_err(|e| format!("basic.ini non écrit : {e:?}"))
}

/// `SaveStreamSettings` : la vidéo multipiste, dont le débit total reste
/// automatique si la connexion en donne au moins 90 %.
fn save_multitrack(m: &Multitrack, c: &mut Config) {
    c.set_bool("Stream1", "EnableMultitrackVideo", m.ok);
    match m.target {
        Some(t) => c.set_int("Stream1", "MultitrackVideoTargetBitrate", i64::from(t)),
        None => {
            c.remove_value("Stream1", "MultitrackVideoTargetBitrate");
        }
    }
    let Some(b) = m.bitrate else { return };
    let auto = m.target.is_some_and(|t| f64::from(b) / f64::from(t) >= 0.90);
    c.set_bool("Stream1", "MultitrackVideoMaximumAggregateBitrateAuto", auto);
    if !auto {
        c.set_int("Stream1", "MultitrackVideoMaximumAggregateBitrate", i64::from(b));
    }
}

/// `SaveStreamSettings` : le service, son serveur et sa clé.
fn save_service(
    w: &Wiz,
    auth: Option<&str>,
    profile_dir: &Path,
    c: &mut Config,
    catalog: &Catalog,
) -> Result<(), String> {
    {
        let mut s = Data::new();
        if !w.custom_server {
            s.set_string("service", &w.service_name);
        }
        s.set_string("server", &w.server);
        let youtube = matches!(w.service_name.as_str(), "YouTube - RTMP" | "YouTube - RTMPS" | "YouTube - HLS");
        if auth.is_none() || !youtube {
            s.set_string("key", &w.key);
        }
        // `rtmp_common_update` : nom actuel, protocole RTMPS déduit,
        // informations du service, adresse de Facebook valide.
        if !w.custom_server
            && let Some((v, cur)) = catalog.find(&w.service_name)
        {
            let cur = cur.to_owned();
            s.set_string("service", &cur);
            if v.get("protocol").is_none() && catalog.protocol(&cur) == "RTMPS" {
                s.set_string("protocol", "RTMPS");
            }
            for (k, v) in catalog.info_fields(&cur) {
                s.set_string(k, &v);
            }
            if let Some(url) = catalog.valid_server(&cur, &w.server) {
                s.set_string("server", &url);
            }
        }
        let mut data = Data::new();
        data.set_string("type", if w.custom_server { "rtmp_custom" } else { "rtmp_common" });
        data.set_obj("settings", s);
        data.save_json_safe(profile_dir.join("service.json"), "tmp", Some("bak"))
            .map_err(|e| format!("service.json non écrit : {e:?}"))?;
        // `main->auth = streamPage->auth`.
        match auth {
            Some(a) => c.set_string("Auth", "Type", a),
            None => {
                c.remove_value("Auth", "Type");
            }
        }
    }
    Ok(())
}

/// Page en cours (`StartPage`… `TestPage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Start,
    Video,
    Stream,
    Test,
}

/// Page « Informations de flux » (`AutoConfigStreamPage`).
pub(crate) struct StreamPage {
    catalog: Catalog,
    show_all: bool,
    /// Service de `service.json` absent de la liste, gardé en tête.
    extra: Option<String>,
    pub custom: bool,
    pub service: String,
    servers: Vec<(String, String)>,
    pub server: String,
    pub custom_server: String,
    pub key: String,
    pub show_key: bool,
    /// Clé donnée par le compte du site.
    pub site: crate::site_live::SiteKey,
    pub bitrate: i32,
    /// `preferHardware` : absente sans encodeur matériel.
    pub prefer_hardware: Option<bool>,
    /// `useMultitrackVideo` (Twitch) et son état dans le profil.
    pub multitrack: bool,
    multitrack_profile: bool,
    pub bandwidth: bool,
    pub us: bool,
    pub eu: bool,
    pub asia: bool,
    pub other: bool,
    /// Compte d'OBS (`main->auth`) et celui que la page reprend.
    main_auth: Option<String>,
    pub auth: Option<String>,
    channel: Option<String>,
    ask_disconnect: bool,
    /// Compte déconnecté : `Auth/Type` retiré tout de suite.
    pub disconnected: bool,
}

const AUTH_DEFS: [&str; 5] = ["Twitch", "Restream", "YouTube - RTMP", "YouTube - RTMPS", "YouTube - HLS"];

fn is_youtube(s: &str) -> bool {
    AUTH_DEFS[2..].contains(&s)
}

impl StreamPage {
    fn names(&self) -> Vec<String> {
        self.catalog.names(self.show_all)
    }

    fn servers_of(catalog: &Catalog, name: &str) -> Vec<(String, String)> {
        catalog.servers(name).into_iter().filter(|(_, u)| u != CUSTOM_SERVER).collect()
    }

    /// `UpdateServerList` puis `ServiceChanged`.
    fn select(&mut self, custom: bool, name: &str) {
        self.custom = custom;
        if !custom {
            self.service = name.to_owned();
            self.servers = Self::servers_of(&self.catalog, name);
            self.server = self.servers.first().map(|(_, u)| u.clone()).unwrap_or_default();
        }
        self.service_changed();
    }

    /// `ServiceChanged` : compte d'OBS repris s'il porte sur ce service.
    fn service_changed(&mut self) {
        self.auth = None;
        if self.custom {
            return;
        }
        if let Some(a) = &self.main_auth
            && (self.service.contains(a.as_str()) || (is_youtube(a) && is_youtube(&self.service)))
        {
            if is_youtube(a) {
                self.key.clear();
            }
            self.auth = Some(a.clone());
        }
    }

    fn region_based(&self, twitch_auto: bool) -> bool {
        !self.custom && self.service == "Twitch" && !twitch_auto
    }

    /// `UpdateCompleted`.
    fn ready(&self, twitch_auto: bool) -> bool {
        if self.key.is_empty() && self.auth.is_none() && !self.custom {
            return false;
        }
        if self.custom {
            return !self.custom_server.is_empty();
        }
        let test_regions = self.region_based(twitch_auto) && self.bandwidth;
        !test_regions || self.us || self.eu || self.asia || self.other
    }
}

/// Essais en cours ou terminés.
struct TestRun {
    rx: Receiver<Ev>,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    label: String,
    sub: String,
    progress: i32,
    error: Option<String>,
    rows: Option<Vec<(String, String)>>,
}

impl Drop for TestRun {
    /// `cleanupPage` : les essais s'arrêtent.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Fenêtre de l'assistant.
pub(crate) struct Wizard {
    pub w: Wiz,
    pub page: Page,
    history: Vec<Page>,
    vcam: bool,
    canvas_items: Vec<(String, (i32, i32))>,
    pub canvas_idx: usize,
    pub fps_idx: usize,
    current_fps: (u32, u32),
    pub st: StreamPage,
    test: Option<TestRun>,
    env: Env,
    ask_warning: bool,
    started: bool,
    error: Option<String>,
}

impl Drop for Wizard {
    fn drop(&mut self) {
        self.test = None;
        if self.started {
            log::info!("{STOPPING_SEPARATOR}");
        }
    }
}

impl Wizard {
    /// Constructeur d'`AutoConfig` : service, serveur et clé du profil,
    /// « Auto » de Twitch et d'Amazon IVS, encodeurs matériels.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        env: Env,
        profile_dir: &Path,
        c: &Config,
        base: (u32, u32),
        fps: (u32, u32),
        encoders: &crate::encoders::Encoders,
        vcam: bool,
        screens: &[(u32, u32)],
    ) -> Self {
        let catalog = env.catalog();
        let mut w = Wiz { base: (base.0 as i32, base.1 as i32), ..Wiz::default() };
        // `GetServiceInfo`.
        let data = Data::from_json_file_safe(profile_dir.join("service.json"), Some("bak")).ok();
        let (ty, settings) = match &data {
            Some(d) => (
                match d.get_string("type") {
                    "" => "rtmp_common".to_owned(),
                    t => t.to_owned(),
                },
                d.get_obj("settings").cloned().unwrap_or_default(),
            ),
            None => (String::new(), Data::new()),
        };
        w.service_name = settings.get_string("service").to_owned();
        w.server = settings.get_string("server").to_owned();
        w.key = settings.get_string("key").to_owned();
        w.twitch_auto = catalog.servers("Twitch").first().is_some_and(|(_, u)| u == "auto");
        w.ivs_auto = catalog.servers("Amazon IVS").first().is_some_and(|(_, u)| u.starts_with("auto"));
        w.custom_server = ty == "rtmp_custom";
        // `TestHardwareEncoding`.
        w.nvenc = encoders.available("ffmpeg_nvenc");
        w.qsv = encoders.available("obs_qsv11");
        w.amd = encoders.available("h264_texture_amf");
        w.hardware = w.nvenc || w.qsv || w.amd;

        let names = catalog.names(false);
        let extra = (!w.service_name.is_empty() && !names.contains(&w.service_name)).then(|| w.service_name.clone());
        let main_auth = c.get_string("Auth", "Type").and_then(|t| AUTH_DEFS.into_iter().find(|d| t.contains(d)));
        let bitrate = if c.get_string("SimpleOutput", "VBitrate").is_some() {
            c.get_int("SimpleOutput", "VBitrate") as i32
        } else {
            2500
        };
        // NVENC récent : matériel préféré d'office (`preferHardware`).
        let prefer = w.nvenc || w.apple || env.pcores <= 4;
        let multitrack =
            !c.has_user_value("Stream1", "EnableMultitrackVideo") || c.get_bool("Stream1", "EnableMultitrackVideo");
        let mut st = StreamPage {
            multitrack: w.hardware && multitrack,
            multitrack_profile: multitrack,
            show_all: false,
            extra,
            custom: false,
            service: String::new(),
            servers: Vec::new(),
            server: String::new(),
            custom_server: String::new(),
            key: w.key.clone(),
            show_key: false,
            site: Default::default(),
            bitrate: bitrate.clamp(500, 51000),
            prefer_hardware: w.hardware.then_some(prefer),
            bandwidth: true,
            us: true,
            eu: true,
            asia: true,
            other: true,
            main_auth: main_auth.map(str::to_owned),
            auth: None,
            channel: c.get_string("YouTube", "ChannelName").map(str::to_owned),
            ask_disconnect: false,
            disconnected: false,
            catalog,
        };
        // Service choisi : celui du profil, sinon le premier de la liste.
        let first = st.extra.clone().or_else(|| names.first().cloned()).unwrap_or_default();
        let service = if w.service_name.is_empty() { first } else { w.service_name.clone() };
        st.service = service.clone();
        st.servers = StreamPage::servers_of(&st.catalog, &service);
        if w.custom_server {
            st.custom = true;
            st.custom_server = w.server.clone();
        } else {
            st.server = if st.servers.iter().any(|(_, u)| *u == w.server) {
                w.server.clone()
            } else {
                st.servers.first().map(|(_, u)| u.clone()).unwrap_or_default()
            };
        }
        st.service_changed();

        // Page Vidéo : base actuelle (240 lignes au moins), écrans, 1080p,
        // 720p ; fréquences.
        let mut canvas_items = Vec::new();
        if base.1 >= 240 {
            canvas_items.push((format!("Garder tel quel ({}x{})", base.0, base.1), (base.0 as i32, base.1 as i32)));
        }
        for (i, &(sw, sh)) in screens.iter().enumerate() {
            canvas_items.push((format!("Écran {} ({sw}x{sh})", i + 1), (sw as i32, sh as i32)));
        }
        for (cx, cy) in [(1920, 1080), (1280, 720)] {
            canvas_items.push((format!("{cx}x{cy}"), (cx, cy)));
        }
        Self {
            w,
            page: Page::Start,
            history: Vec::new(),
            vcam,
            canvas_items,
            canvas_idx: 0,
            fps_idx: 0,
            current_fps: fps,
            st,
            test: None,
            env,
            ask_warning: false,
            started: false,
            error: None,
        }
    }

    fn fps_items(&self) -> Vec<String> {
        let (n, d) = self.current_fps;
        let cur = if d > 1 {
            format!("{:.2}", f64::from(n) / f64::from(d))
        } else {
            ac::qt_number_g(f64::from(n) / f64::from(d.max(1)), 6)
        };
        vec![
            "60 ou 30, mais préférer 60 si possible".into(),
            "60 ou 30, mais favoriser une résolution élevée".into(),
            format!("Garder tel quel ({cur})"),
            "30".into(),
            "60".into(),
        ]
    }

    /// `nextId` de la page en cours.
    fn next_page(&self) -> Option<Page> {
        match self.page {
            Page::Start => Some(if self.w.kind == Kind::VirtualCam { Page::Test } else { Page::Video }),
            Page::Video => Some(if self.w.kind == Kind::Recording { Page::Test } else { Page::Stream }),
            Page::Stream => Some(Page::Test),
            Page::Test => None,
        }
    }

    /// `AutoConfigVideoPage::validatePage`.
    fn validate_video(&mut self) {
        let (cx, cy) = self.canvas_items.get(self.canvas_idx).map_or(self.w.base, |i| i.1);
        self.w.base = (cx, cy);
        self.w.fps_type = FPS_TYPES[self.fps_idx.min(4)];
        (self.w.specific_fps, self.w.prefer_high_fps) = match self.w.fps_type {
            FpsType::PreferHighFps => ((0, 0), true),
            FpsType::PreferHighRes => ((0, 0), false),
            FpsType::UseCurrent => ((self.current_fps.0 as i32, self.current_fps.1 as i32), false),
            FpsType::Fps30 => ((30, 1), false),
            FpsType::Fps60 => ((60, 1), false),
        };
    }

    /// `AutoConfigStreamPage::validatePage` : `false` s'il faut d'abord
    /// confirmer l'avertissement.
    fn validate_stream(&mut self) {
        let st = &self.st;
        let w = &mut self.w;
        w.custom_server = st.custom;
        let mut d = Data::new();
        let bitrate = if !st.bandwidth {
            w.ideal_bitrate = st.bitrate;
            st.bitrate
        } else if is_youtube(&w.service_name) {
            // Plafond de YouTube au-delà du 1080p (nom d'avant ce choix,
            // comme OBS).
            if w.base.1 > 1440 {
                51000
            } else if w.base.1 > 1080 {
                18000
            } else {
                10000
            }
        } else {
            10000
        };
        d.set_int("bitrate", i64::from(bitrate));
        if !st.custom
            && let Some(rec) = st.catalog.find(&st.service).and_then(|(v, _)| v.get("recommended").cloned())
        {
            let max = st.catalog.recommended(&st.service, self.env.canvas.output, self.env.output_fps()).video_bitrate;
            let mut audio = 0;
            crate::streaming::apply_service(&rec, max, &mut d, &mut audio);
        }
        if st.custom {
            w.server = st.custom_server.trim().to_owned();
            w.server_name = w.server.clone();
        } else {
            w.server_name =
                st.servers.iter().find(|(_, u)| *u == st.server).map(|(n, _)| n.clone()).unwrap_or_default();
            w.server = st.server.clone();
        }
        w.bandwidth_test = st.bandwidth;
        w.starting_bitrate = d.get_int("bitrate") as i32;
        w.ideal_bitrate = w.starting_bitrate;
        w.regions = ac::Regions {
            test: st.region_based(w.twitch_auto) && st.bandwidth,
            us: st.us,
            eu: st.eu,
            asia: st.asia,
            other: st.other,
        };
        w.service_name = if st.custom { CUSTOM.to_owned() } else { st.service.clone() };
        if let Some(p) = st.prefer_hardware {
            w.prefer_hardware = p;
        }
        w.key = st.key.clone();
        w.mt = Multitrack {
            test: !st.custom && st.service == "Twitch" && st.multitrack,
            unasked: w.mt.unasked,
            ..Multitrack::default()
        };
        w.service = if st.custom {
            ac::Service::Other
        } else if w.service_name == "Twitch" {
            ac::Service::Twitch
        } else if is_youtube(&w.service_name) {
            ac::Service::YouTube
        } else if w.service_name == "Amazon IVS" {
            ac::Service::AmazonIvs
        } else {
            ac::Service::Other
        };
    }

    /// `initializePage` de la page des essais.
    fn start_tests(&mut self) {
        self.test = None;
        self.error = None;
        if !self.started {
            log::info!("{STARTING_SEPARATOR}");
            self.started = true;
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut run = TestRun {
            rx,
            cancel: cancel.clone(),
            handle: None,
            label: String::new(),
            sub: String::new(),
            progress: 0,
            error: None,
            rows: None,
        };
        if self.w.kind == Kind::VirtualCam {
            self.w.ideal_res = self.w.base;
            self.w.ideal_fps = (30, 1);
            let mut w = self.w.clone();
            run.rows = Some(finalize(&mut w, &self.env));
            self.w = w;
            self.test = Some(run);
            return;
        }
        let (w, env) = (self.w.clone(), self.env.clone());
        run.handle = std::thread::Builder::new()
            .name("obs-rs assistant de configuration".into())
            .spawn(move || run_tests(w, env, tx, cancel))
            .ok();
        self.test = Some(run);
    }

    /// Messages du fil reçus ; vrai pendant les essais.
    fn poll(&mut self) -> bool {
        let Some(t) = self.test.as_mut() else { return false };
        while let Ok(ev) = t.rx.try_recv() {
            match ev {
                Ev::Label(l) => l.clone_into(&mut t.label),
                Ev::Sub(s) => t.sub = s,
                Ev::Progress(p) => t.progress = p,
                Ev::Fail(e) => t.error = Some(e),
                Ev::Done(w, rows) => {
                    self.w = *w;
                    t.rows = Some(rows);
                }
            }
        }
        t.rows.is_none() && t.error.is_none()
    }

    fn finished(&self) -> bool {
        self.test.as_ref().is_some_and(|t| t.rows.is_some())
    }

    /// Bouton Suivant (ou l'avertissement de diffusion confirmé).
    fn go_next(&mut self) {
        let Some(next) = self.next_page() else { return };
        self.history.push(self.page);
        self.page = next;
        if next == Page::Test {
            self.start_tests();
        }
    }

    fn go_back(&mut self) {
        if let Some(p) = self.history.pop() {
            if self.page == Page::Test {
                self.test = None;
            }
            self.page = p;
        }
    }
}

/// Où en sont les essais, pour l'accueil.
pub(crate) enum Status {
    Idle,
    Running { label: String, sub: String, progress: i32 },
    Failed(String),
    Done(Vec<(String, String)>),
}

/// Les mêmes essais, menés depuis le parcours de première ouverture.
impl Wizard {
    /// Service, serveur et clé choisis, pour voir s'ils ont changé.
    pub(crate) fn stream_choice(&self) -> (bool, String, String, String) {
        let s = &self.st;
        let server = if s.custom { s.custom_server.trim().to_owned() } else { s.server.clone() };
        (s.custom, s.service.clone(), server, s.key.clone())
    }

    /// Choix du service : un nom de la liste, ou une adresse à donner.
    pub(crate) fn pick_service(&mut self, name: Option<&str>) {
        match name {
            Some(n) => self.st.select(false, n),
            None => self.st.select(true, ""),
        }
    }

    pub(crate) fn services(&mut self) -> Vec<String> {
        self.st.catalog.names(true)
    }

    /// Page où la plateforme donne la clé.
    pub(crate) fn key_link(&self) -> Option<String> {
        if self.st.custom { None } else { self.st.catalog.link(&self.st.service, "stream_key_link") }
    }

    /// De quoi diffuser : une clé (ou un compte), et une adresse.
    pub(crate) fn stream_ready(&self) -> bool {
        let s = &self.st;
        if s.custom { !s.custom_server.trim().is_empty() } else { !s.key.trim().is_empty() || s.auth.is_some() }
    }

    pub(crate) fn optimize(&mut self) {
        self.validate_video();
        // L'accueil ne propose pas la vidéo multipiste : rien n'est envoyé.
        self.st.multitrack = false;
        self.w.mt.unasked = true;
        if self.w.kind == Kind::Streaming {
            self.st.bandwidth &= self.stream_ready();
            self.validate_stream();
        }
        self.page = Page::Test;
        self.start_tests();
    }

    /// Arrête les essais en cours.
    pub(crate) fn stop(&mut self) {
        self.test = None;
    }

    pub(crate) fn status(&self) -> Status {
        let Some(t) = &self.test else { return Status::Idle };
        if let Some(e) = &t.error {
            Status::Failed(e.clone())
        } else if let Some(rows) = &t.rows {
            Status::Done(rows.clone())
        } else {
            Status::Running { label: t.label.clone(), sub: t.sub.clone(), progress: t.progress }
        }
    }

    pub(crate) fn tick(&mut self) -> bool {
        self.poll()
    }
}

impl App {
    /// Enregistre seulement le service, son serveur et sa clé.
    pub(crate) fn save_stream_choice(&mut self) -> Result<(), String> {
        let ini = self.profile_ini().ok_or("aucun profil chargé")?;
        let Some(wz) = self.autoconfig.as_mut() else { return Ok(()) };
        wz.st.key = wz.st.key.trim().to_owned();
        wz.validate_stream();
        let catalog = wz.env.catalog();
        let mut c = Config::open(&ini, OpenType::Always).map_err(|e| format!("basic.ini illisible : {e:?}"))?;
        let dir = ini.parent().unwrap_or(Path::new("."));
        save_service(&wz.w, wz.st.auth.as_deref(), dir, &mut c, &catalog)?;
        c.save_safe("tmp", None).map_err(|e| format!("basic.ini non écrit : {e:?}"))?;
        self.settings = None;
        Ok(())
    }

    /// « Appliquer les paramètres » : le profil est écrit puis relu
    /// (`ResetVideo`, `ResetOutputs`).
    pub(crate) fn apply_autoconfig(&mut self) -> Result<(), String> {
        let ini = self.profile_ini().ok_or("aucun profil chargé")?;
        let Some(wz) = self.autoconfig.as_ref() else { return Ok(()) };
        let profile_dir = ini.parent().unwrap_or(Path::new(".")).to_owned();
        let catalog = wz.env.catalog();
        let mut c = Config::open(&ini, OpenType::Always).map_err(|e| format!("basic.ini illisible : {e:?}"))?;
        save(&wz.w, wz.st.auth.as_deref(), &profile_dir, &mut c, &catalog)?;
        log::info!("Auto-config wizard settings applied");
        if let (Some(dir), Some(p)) = (self.dir.clone(), self.profile_dir.clone()) {
            self.profile = crate::model::profile(&dir, &p);
        }
        self.settings = None;
        self.refresh();
        Ok(())
    }
}

fn radio(ui: &mut egui::Ui, on: bool, text: &str) -> bool {
    ui.radio(on, text).clicked()
}

fn header(ui: &mut egui::Ui, title: &str, sub: &str) {
    ui.label(RichText::new(title).font(medium(15.0)).color(TITLE()));
    ui.label(RichText::new(sub).color(PARAGRAPH()));
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(8.0);
}

fn link_button(ui: &mut egui::Ui, text: &str, url: &str) {
    if ui.button(format!("{}  {text}", egui_phosphor::regular::ARROW_SQUARE_OUT)).on_hover_text(url).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

fn combo(ui: &mut egui::Ui, id: &str, label: &str, items: &[String], current: usize, width: f32) -> Option<usize> {
    let mut pick = None;
    let r = egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(items.get(current).cloned().unwrap_or_default())
        .show_ui(ui, |ui| {
            for (i, t) in items.iter().enumerate() {
                if ui.selectable_label(i == current, t).clicked() {
                    pick = Some(i);
                }
            }
        });
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    pick
}

impl App {
    /// Outils > Assistant de configuration automatique.
    pub(crate) fn open_autoconfig(&mut self) {
        if self.autoconfig.is_some()
            || self.streaming_active()
            || self.recording_active()
            || self.replay_active()
            || self.vertical_recording_active()
            || self.source_record_active()
        {
            return;
        }
        let Some(ini) = self.profile_ini() else {
            self.notify("Aucun profil d'OBS chargé.");
            return;
        };
        let c = match Config::open(&ini, OpenType::Always) {
            Ok(c) => c,
            Err(e) => {
                self.notify(format!("basic.ini illisible : {e:?}"));
                return;
            }
        };
        let profile = self.profile.as_ref();
        let fps = profile.map_or((30, 1), |p| p.fps_frac);
        let base = profile.map_or((1920, 1080), |p| p.base);
        let canvas = match Canvas::load(&c, fps) {
            Ok(cv) => cv,
            Err(e) => {
                self.notify(format!("Profil non pris en charge : {e}"));
                return;
            }
        };
        let screens: Vec<(u32, u32)> =
            obs_platform::capture::monitors().iter().map(|m| (m.width.max(0) as u32, m.height.max(0) as u32)).collect();
        let env = Env {
            bin: crate::outputs::bin_dir(),
            plugin_config: self.dir.as_deref().map(crate::services::config_dir),
            obs_dir: self.dir.clone(),
            adapter: c.get_int("Video", "AdapterIdx"),
            low_latency: c.get_bool("Audio", "LowLatencyAudioBuffering"),
            canvas,
            pcores: sysinfo::System::physical_core_count().unwrap_or(1) as i32,
            lcores: std::thread::available_parallelism().map_or(1, |n| n.get()) as i32,
            encode: self.autoconfig_durations.0,
            warmup: self.autoconfig_durations.1,
            measure: self.autoconfig_durations.2,
        };
        let encoders = crate::encoders::Encoders::load(self.dir.as_deref());
        let profile_dir = ini.parent().unwrap_or(Path::new(".")).to_owned();
        self.autoconfig =
            Some(Wizard::new(env, &profile_dir, &c, base, fps, &encoders, crate::vcam::enabled(), &screens));
    }

    pub(crate) fn autoconfig_window(&mut self, ctx: &egui::Context) {
        // L'accueil montre les mêmes essais dans ses pages.
        if self.accueil.is_some() {
            return;
        }
        let Some(wz) = self.autoconfig.as_mut() else { return };
        if wz.poll() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let can_write = self.dir.is_some() && self.shot.is_none() && !self.obs_open;
        let obs_open = self.obs_open;
        let mut close = false;
        let mut apply = false;
        let mut next = false;
        let mut back = false;
        crate::fenetre::Modal::new(egui::Id::unique("assistant-configuration")).show(ctx, |ui| {
            ui.set_width(700.0);
            ui.set_min_height(500.0);
            crate::fenetre::heading(ui, TITLE_TEXT, 15.0);
            ui.add_space(6.0);
            let body_h = 420.0;
            ui.allocate_ui_with_layout(Vec2::new(700.0, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_height(body_h);
                match wz.page {
                    Page::Start => start_page(ui, wz),
                    Page::Video => video_page(ui, wz),
                    Page::Stream => stream_page(ui, wz),
                    Page::Test => test_page(ui, wz, can_write, obs_open),
                }
            });
            ui.separator();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::fenetre::cancel(ui, "Annuler") {
                    close = true;
                }
                if wz.page == Page::Test {
                    let ok = wz.finished() && can_write;
                    if ui
                        .add_enabled(
                            ok,
                            egui::Button::new(RichText::new("Appliquer les paramètres").color(TITLE())).fill(PRIMARY()),
                        )
                        .clicked()
                    {
                        apply = true;
                    }
                } else {
                    let ok = wz.page != Page::Stream || wz.st.ready(wz.w.twitch_auto);
                    if ui
                        .add_enabled(ok, egui::Button::new(RichText::new("Suivant").color(TITLE())).fill(PRIMARY()))
                        .clicked()
                    {
                        next = true;
                    }
                }
                if ui.add_enabled(!wz.history.is_empty(), egui::Button::new("Retour")).clicked() {
                    back = true;
                }
            });
        });
        // Avertissement de diffusion (`StreamWarning`) avant les essais.
        if wz.ask_warning {
            let mut answer = None;
            crate::fenetre::Modal::new(egui::Id::unique("assistant-avertissement")).show(ctx, |ui| {
                ui.set_max_width(480.0);
                crate::fenetre::heading(ui, "Avertissement de diffusion", 15.0);
                ui.add_space(8.0);
                ui.label(
                    "Le test de bande passante va diffuser un signal vidéo aléatoire sans son sur votre chaîne. \
                     Si vous en avez la possibilité, il est recommandé de désactiver temporairement \
                     l'enregistrement des diffusions et de configurer le stream en privé jusqu'à ce que le test \
                     soit terminé. Souhaitez-vous continuer ?",
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Oui").clicked() {
                        answer = Some(true);
                    }
                    if crate::fenetre::cancel(ui, "Non") {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                wz.ask_warning = false;
                if yes {
                    wz.go_next();
                }
            }
        }
        if wz.st.ask_disconnect {
            let mut answer = None;
            crate::fenetre::Modal::new(egui::Id::unique("assistant-deconnecter")).show(ctx, |ui| {
                ui.set_max_width(460.0);
                crate::fenetre::heading(ui, "Déconnecter le compte ?", 15.0);
                ui.add_space(8.0);
                ui.label(
                    "Cette modification s'appliquera immédiatement. Êtes-vous sûr de vouloir déconnecter votre compte ?",
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Oui").clicked() {
                        answer = Some(true);
                    }
                    if crate::fenetre::cancel(ui, "Non") {
                        answer = Some(false);
                    }
                });
            });
            if let Some(yes) = answer {
                wz.st.ask_disconnect = false;
                if yes {
                    wz.st.main_auth = None;
                    wz.st.auth = None;
                    wz.st.key.clear();
                    wz.st.disconnected = true;
                }
            }
        }
        let disconnected = std::mem::take(&mut wz.st.disconnected);
        let ini = self.profile_ini();
        if disconnected
            && can_write
            && let Some(ini) = &ini
            && let Ok(mut c) = Config::open(ini, OpenType::Existing)
            && c.remove_value("Auth", "Type")
        {
            let _ = c.save_safe("tmp", None);
        }
        let Some(wz) = self.autoconfig.as_mut() else { return };
        if back {
            wz.go_back();
        } else if next {
            match wz.page {
                Page::Video => wz.validate_video(),
                Page::Stream => {
                    wz.validate_stream();
                    let w = &wz.w;
                    if !matches!(w.service, ac::Service::Twitch | ac::Service::YouTube | ac::Service::AmazonIvs)
                        && w.bandwidth_test
                    {
                        wz.ask_warning = true;
                        return;
                    }
                }
                _ => {}
            }
            wz.go_next();
        }
        if apply {
            match self.apply_autoconfig() {
                Ok(()) => self.autoconfig = None,
                Err(e) => {
                    if let Some(wz) = self.autoconfig.as_mut() {
                        wz.error = Some(e);
                    }
                }
            }
        } else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !wz.ask_warning {
            self.autoconfig = None;
        }
    }
}

fn start_page(ui: &mut egui::Ui, wz: &mut Wizard) {
    header(ui, "Informations sur l’utilisation", "Sélectionnez ci-dessous l'usage-type correspondant à vos besoins");
    let k = wz.w.kind;
    if radio(ui, k == Kind::Streaming, "Optimiser pour la diffusion en direct, l’enregistrement est secondaire") {
        wz.w.kind = Kind::Streaming;
    }
    if radio(ui, k == Kind::Recording, "Optimiser pour l’enregistrement, je ne diffuse pas") {
        wz.w.kind = Kind::Recording;
    }
    if wz.vcam && radio(ui, k == Kind::VirtualCam, "Je n'utiliserai que la caméra virtuelle") {
        wz.w.kind = Kind::VirtualCam;
    }
    ui.add_space(24.0);
    ui.label(
        RichText::new(
            "L'assistant de configuration automatique déterminera les meilleurs paramètres en fonction des \
             spécifications de votre ordinateur et du débit internet.",
        )
        .color(PARAGRAPH()),
    );
    ui.add_space(16.0);
    ui.label(
        RichText::new("Cet assistant peut être lancé à tout moment en allant dans le menu Outils.").color(PARAGRAPH()),
    );
}

fn video_page(ui: &mut egui::Ui, wz: &mut Wizard) {
    header(ui, "Paramètres vidéo", "Précisez les réglages vidéos que vous souhaitez utiliser");
    let canvas: Vec<String> = wz.canvas_items.iter().map(|i| i.0.clone()).collect();
    let fps = wz.fps_items();
    egui::Grid::new("assistant-video").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
        ui.label("Résolution de base (canevas)");
        if let Some(i) = combo(ui, "assistant-canevas", "Résolution de base (canevas)", &canvas, wz.canvas_idx, 360.0)
        {
            wz.canvas_idx = i;
        }
        ui.end_row();
        ui.label("FPS (débit d'images)");
        if let Some(i) = combo(ui, "assistant-fps", "FPS (débit d'images)", &fps, wz.fps_idx, 360.0) {
            wz.fps_idx = i;
        }
        ui.end_row();
    });
    ui.add_space(20.0);
    ui.label(
        RichText::new(
            "Remarque : la résolution (de base) du canevas n'est pas nécessairement la même que la résolution avec \
             laquelle vous allez diffuser (stream) ou enregistrer. La résolution actuelle de stream/enregistrement \
             peut être réduite à partir de la résolution du canevas afin de diminuer l'utilisation des ressources \
             et de la bande passante.",
        )
        .color(WARNING()),
    );
}

fn stream_page(ui: &mut egui::Ui, wz: &mut Wizard) {
    header(ui, "Informations de flux", "Entrez vos informations de stream");
    let twitch_auto = wz.w.twitch_auto;
    let st = &mut wz.st;
    // Liste des services : service hors liste, « Personnalisé... », les
    // services, « Afficher tout... ».
    let mut items: Vec<String> = Vec::new();
    if let Some(e) = &st.extra {
        items.push(e.clone());
    }
    items.push(CUSTOM.into());
    let names = st.names();
    items.extend(names.iter().cloned());
    if !st.show_all {
        items.push(SHOW_ALL.into());
    }
    let current =
        if st.custom { items.iter().position(|i| i == CUSTOM) } else { items.iter().position(|i| *i == st.service) }
            .unwrap_or(0);
    let more = (!st.custom).then(|| st.catalog.link(&st.service, "more_info_link")).flatten();
    egui::Grid::new("assistant-service").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
        ui.label("Service");
        ui.horizontal(|ui| {
            if let Some(i) = combo(ui, "assistant-service", "Service", &items, current, 340.0) {
                let t = items[i].clone();
                if t == SHOW_ALL {
                    // `LoadServices(true)` : tous les services, triés.
                    st.show_all = true;
                    st.extra = None;
                    let svc = st.service.clone();
                    let all = st.catalog.names(true);
                    let name = if all.contains(&svc) { svc } else { all.first().cloned().unwrap_or_default() };
                    st.select(false, &name);
                } else if t == CUSTOM {
                    st.select(true, "");
                } else {
                    st.select(false, &t);
                }
            }
            if let Some(url) = &more {
                link_button(ui, "En savoir plus", url);
            }
        });
        ui.end_row();
    });
    ui.add_space(8.0);
    let server_row = |ui: &mut egui::Ui, st: &mut StreamPage| {
        ui.label("Serveur");
        if st.custom {
            let r = ui.add(egui::TextEdit::singleline(&mut st.custom_server).desired_width(400.0));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Serveur"));
        } else {
            let names: Vec<String> = st.servers.iter().map(|s| s.0.clone()).collect();
            let cur = st.servers.iter().position(|(_, u)| *u == st.server).unwrap_or(0);
            if let Some(i) = combo(ui, "assistant-serveur", "Serveur", &names, cur, 400.0) {
                st.server = st.servers[i].1.clone();
            }
        }
        ui.end_row();
    };
    let link = if st.custom && st.custom_server.contains("fbcdn.net") {
        Some("https://www.facebook.com/live/producer?ref=OBS".to_owned())
    } else if st.custom {
        None
    } else {
        st.catalog.link(&st.service, "stream_key_link")
    };
    egui::Grid::new("assistant-flux").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
        // Adresse personnalisée en tête ; serveur du service après la clé,
        // caché pendant le test de bande passante (`ServiceChanged`).
        if st.custom {
            server_row(ui, st);
        }
        if st.auth.is_none() {
            let label = if st.service == "Dacast" && !st.custom { "Clé de l'encodeur" } else { "Clé de stream" };
            if st.custom {
                // Icône d'aide et infobulle des protocoles (`UpdateKeyLink`).
                ui.label(format!("{label} {}", egui_phosphor::regular::QUESTION)).on_hover_text(KEY_TOOLTIP);
            } else {
                ui.label(label);
            }
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut st.key).password(!st.show_key).desired_width(260.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::PasswordInput, true, label));
                if ui.button(if st.show_key { "Masquer" } else { "Afficher" }).clicked() {
                    st.show_key = !st.show_key;
                }
                if let Some(url) = &link {
                    link_button(ui, "Récupérer la clé de stream", url);
                }
            });
            ui.end_row();
            let (service, server) = if st.custom { ("", st.custom_server.as_str()) } else { (st.service.as_str(), "") };
            let place = crate::site_live::platform_of(service, server);
            if st.site.offers(place) {
                ui.label("");
                let got = ui.horizontal(|ui| st.site.button(ui, place)).inner;
                if let Some(i) = got {
                    st.key = i.key;
                    if st.custom && !i.server.is_empty() {
                        st.custom_server = i.server;
                    }
                }
                ui.end_row();
            }
        } else {
            if st.auth.as_deref().is_some_and(is_youtube) {
                ui.label("Compte connecté");
                ui.label(
                    st.channel
                        .clone()
                        .unwrap_or_else(|| "Impossible de récupérer les informations de la chaîne.".into()),
                );
                ui.end_row();
            }
            ui.label("");
            if ui.button("Déconnecter le compte").clicked() {
                st.ask_disconnect = true;
            }
            ui.end_row();
        }
        if !st.custom && !st.bandwidth {
            server_row(ui, st);
        }
        if !st.bandwidth {
            ui.label("Débit vidéo");
            let r = ui.add(egui::DragValue::new(&mut st.bitrate).range(500..=51000).speed(50).suffix(" Kbps"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Débit vidéo"));
            ui.end_row();
        }
        if let Some(p) = st.prefer_hardware.as_mut() {
            ui.label("");
            let r = ui.checkbox(p, "Préférer l’encodage matériel").on_hover_text(
                "L'encodage matériel minimise l'utilisation du processeur (CPU), mais peut nécessiter un débit vidéo \
                 plus élevé pour obtenir une niveau de qualité équivalent.",
            );
            if r.clicked() {
                st.multitrack = *p && st.multitrack_profile;
            }
            ui.end_row();
        }
        if !st.custom && st.service == "Twitch" {
            let name = st.catalog.multitrack(&st.service).unwrap_or_else(|| "Vidéo multipiste".into());
            let on = st.prefer_hardware.unwrap_or(false);
            ui.label("");
            ui.vertical(|ui| {
                ui.add_enabled(on, egui::Checkbox::new(&mut st.multitrack, format!("Tester {name}")));
                let info = format!(
                    "{name} optimise automatiquement vos paramètres de flux, ce qui peut inclure l'encodage de plusieurs \
                     qualités vidéo et/ou orientations de canevas. Sélectionner cette option enverra à {} des \
                     informations sur votre ordinateur et votre configuration logicielle.",
                    st.service
                );
                ui.add_enabled(on, egui::Label::new(RichText::new(info).small()).wrap());
            });
            ui.end_row();
        }
        ui.label("");
        ui.checkbox(
            &mut st.bandwidth,
            "Test de la bande passantes pour estimer le débit (peut prendre quelques minutes)",
        );
        ui.end_row();
        if st.region_based(twitch_auto) && st.bandwidth {
            ui.label("");
            egui::Frame::new().stroke(Stroke::new(1.0, BORDER())).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
                ui.label(RichText::new("Région").color(TITLE()));
                egui::Grid::new("assistant-regions").num_columns(2).show(ui, |ui| {
                    ui.checkbox(&mut st.us, "États-Unis");
                    ui.checkbox(&mut st.eu, "Europe");
                    ui.end_row();
                    ui.checkbox(&mut st.asia, "Asie");
                    ui.checkbox(&mut st.other, "Autre");
                    ui.end_row();
                });
            });
            ui.end_row();
        }
    });
    if st.auth.is_none() && !st.custom && AUTH_DEFS.iter().any(|d| st.service.contains(d)) {
        ui.add_space(8.0);
        // Lier un compte demande les identifiants privés d'OBS.
        ui.label(
            RichText::new(
                "Pour lier un compte, utilisez « Lier un compte (recommandé) » dans OBS : le compte lié est ensuite repris ici.",
            )
            .color(ICON()),
        );
    }
}

fn test_page(ui: &mut egui::Ui, wz: &mut Wizard, can_write: bool, obs_open: bool) {
    let done = wz.finished();
    header(
        ui,
        "Résultat final",
        if done {
            "Tests terminés"
        } else {
            "Le programme exécute maintenant une série de tests pour estimer vos paramètres idéaux"
        },
    );
    let Some(t) = wz.test.as_ref() else { return };
    if let Some(e) = &t.error {
        ui.label(RichText::new(e).color(WARNING()));
        return;
    }
    if let Some(rows) = &t.rows {
        ui.label("Le programme vous recommande ces paramètres :");
        ui.add_space(8.0);
        egui::Grid::new("assistant-resultats").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
            for (k, v) in rows {
                ui.label(RichText::new(k).color(ICON()));
                ui.label(RichText::new(v).color(TITLE()));
                ui.end_row();
            }
        });
        ui.add_space(12.0);
        ui.label(
            RichText::new(
                "Pour utiliser ces paramètres, cliquez sur « Appliquer les paramètres ». Pour reconfigurer \
                 l’Assistant et essayer de nouveau, cliquez sur « Précédent ». Pour configurer les paramètres \
                 vous-même, cliquez sur « Annuler » et rendez-vous dans les Paramètres.",
            )
            .color(PARAGRAPH()),
        );
        if let Some(e) = &wz.error {
            ui.label(RichText::new(e).color(WARNING()));
        }
        if !can_write && obs_open {
            ui.label(
                RichText::new("OBS est ouvert : il réécrirait le profil en se fermant. Fermez-le pour appliquer.")
                    .color(WARNING()),
            );
        }
        return;
    }
    ui.label(RichText::new(&t.label).color(TITLE()));
    ui.label(RichText::new(&t.sub).color(PARAGRAPH()));
    ui.add_space(8.0);
    ui.add(egui::ProgressBar::new(t.progress.clamp(0, 100) as f32 / 100.0).show_percentage());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Env {
        let c = Config::parse("");
        Env {
            bin: None,
            plugin_config: None,
            obs_dir: None,
            adapter: 0,
            low_latency: false,
            canvas: Canvas::load(&c, (60, 1)).unwrap(),
            pcores: 8,
            lcores: 16,
            encode: Duration::from_secs(5),
            warmup: Duration::from_millis(2500),
            measure: Duration::from_secs(10),
        }
    }

    #[test]
    fn bruit_de_test_mode() {
        let mut r = MsRand(1);
        // Suite de `rand()` de MSVC depuis la graine 1.
        assert_eq!([r.next(), r.next(), r.next()], [41, 18467, 6334]);
        let f = noise_frames(16, 8, 2, &mut MsRand(1));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].len(), 16 * 8 * 4);
        // Valeurs entre 0,5 et 1, opaques, et deux images différentes.
        assert!(f[0].chunks(4).all(|p| p[0] >= 127 && p[3] == 255));
        assert_ne!(f[0], f[1]);
    }

    #[test]
    fn resultats_et_service() {
        let mut w = Wiz {
            kind: Kind::Streaming,
            service_name: "Twitch".into(),
            server_name: "Auto (Recommandé)".into(),
            ideal_bitrate: 9000,
            ideal_res: (1920, 1080),
            ideal_fps: (60, 1),
            ..Wiz::default()
        };
        let rows = finalize(&mut w, &env());
        // Twitch plafonne à 6 000 kbps (services.json d'OBS).
        assert_eq!(w.ideal_bitrate, 6000);
        let keys: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(
            keys,
            [
                "Service",
                "Serveur",
                "Vidéo multipiste",
                "Débit vidéo",
                "Encodeur de streaming",
                "Qualité d'enregistrement",
                "Résolution de base (canevas)",
                "Résolution de Sortie (mise à l'échelle)",
                "FPS (débit d'images)"
            ]
        );
        assert_eq!(rows[3].1, "6000");
        assert_eq!(rows[5].1, "Identique au stream");
        assert_eq!(rows[8].1, "60");
        // Enregistrement seul : l'encodeur d'enregistrement apparaît.
        let mut w = Wiz {
            kind: Kind::Recording,
            recording_encoder: Enc::X264,
            recording_quality: Quality::High,
            ..Wiz::default()
        };
        let rows = finalize(&mut w, &env());
        assert_eq!(rows[0], ("Encodeur d'enregistrement".into(), "Logiciel (x264)".into()));
        assert_eq!(rows[1].1, "Haute qualité, taille de fichier moyenne");
    }

    /// Vidéo multipiste de Twitch : configuration d'un service local, débit
    /// total essayé, résultats et réglages écrits.
    #[test]
    fn multipiste_de_l_assistant() {
        use crate::multitrack::tests::{fake_service, sample};
        let dir = std::env::temp_dir().join(format!("obs-rs-assistant-mt-{}", std::process::id()));
        let plugin = crate::services::config_dir(&dir);
        std::fs::create_dir_all(&plugin).unwrap();
        let (url, asked) = fake_service(sample("rtmp://serveur.invalid/app"));
        let list = serde_json::json!({ "format_version": 5, "services": [{
            "name": "Twitch", "common": true, "multitrack_video_configuration_url": url,
            "multitrack_video_name": "Enhanced Broadcasting",
            "servers": [{ "name": "Local", "url": "rtmp://serveur.invalid/app" }] }] });
        std::fs::write(plugin.join("services.json"), list.to_string()).unwrap();
        let (tx, _rx) = channel();
        let mut t = Tester {
            env: Env { plugin_config: Some(plugin), obs_dir: Some(dir.clone()), ..env() },
            tx,
            cancel: Arc::default(),
            software_tested: false,
            rng: MsRand(1),
        };
        let mut w = Wiz {
            service: ac::Service::Twitch,
            service_name: "Twitch".into(),
            server: "rtmp://serveur.invalid/app".into(),
            key: "cle".into(),
            ..Wiz::default()
        };
        w.mt.test = true;
        t.multitrack(&mut w);
        let post = asked.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(post["authentication"], "cle");
        assert!(w.mt.ok && w.mt.target == Some(800) && w.starting_bitrate == 800 && w.ideal_bitrate == 800);
        assert_eq!(w.mt.servers, ["rtmp://serveur.invalid/app", "rtmps://127.0.0.1:1/app"]);
        // La connexion ne tient que 600 kbps.
        w.ideal_bitrate = 600;
        let rows = finalize(&mut w, &t.env);
        let row = |k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.as_str());
        assert_eq!(row("Vidéo multipiste"), Some("Oui"));
        assert_eq!(row("Débit vidéo"), Some("Automatique"));
        assert_eq!(row("Résolution (à l'échelle) de streaming"), Some("Automatique"));
        let save_to = |w: &Wiz| {
            let ini = dir.join("basic.ini");
            let mut c = Config::open(&ini, OpenType::Always).unwrap();
            save(w, None, &dir, &mut c, &t.env.catalog()).unwrap();
            Config::open(&ini, OpenType::Existing).unwrap()
        };
        let c = save_to(&w);
        assert!(c.get_bool("Stream1", "EnableMultitrackVideo"));
        assert_eq!(c.get_int("Stream1", "MultitrackVideoTargetBitrate"), 800);
        assert!(!c.get_bool("Stream1", "MultitrackVideoMaximumAggregateBitrateAuto"));
        assert_eq!(c.get_int("Stream1", "MultitrackVideoMaximumAggregateBitrate"), 600);
        // 90 % suffisent : le débit reste automatique.
        w.mt.bitrate = Some(720);
        assert!(save_to(&w).get_bool("Stream1", "MultitrackVideoMaximumAggregateBitrateAuto"));
        // L'accueil n'y touche pas.
        w.mt = Multitrack { unasked: true, ..Multitrack::default() };
        assert!(save_to(&w).get_bool("Stream1", "EnableMultitrackVideo"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn serveurs_de_la_configuration() {
        let s = |l: &[&str]| l.iter().map(|a| ServerInfo::new(a, a)).collect::<Vec<_>>();
        let names = |l: Vec<ServerInfo>| l.into_iter().map(|s| s.address).collect::<Vec<_>>();
        let cfg = ["x".to_owned(), "b".to_owned()];
        assert_eq!(names(ac::with_config_servers(s(&["a", "b", "c"]), &cfg, true)), ["x", "b", "c"]);
        assert_eq!(names(ac::with_config_servers(s(&["a", "b"]), &cfg, false)), ["x", "b", "a"]);
        assert_eq!(names(ac::with_config_servers(s(&["a"]), &[], true)), ["a"]);
    }

    #[test]
    fn reglages_ecrits_comme_obs() {
        let dir = std::env::temp_dir().join(format!("obs-rs-assistant-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("basic.ini");
        std::fs::write(&ini, "[SimpleOutput]\nUseAdvanced=true\n[Auth]\nType=Twitch\n").unwrap();
        let w = Wiz {
            kind: Kind::Streaming,
            service_name: "Twitch".into(),
            server: "auto".into(),
            key: "cle".into(),
            ideal_bitrate: 6000,
            streaming_encoder: Enc::Nvenc,
            recording_encoder: Enc::Stream,
            recording_quality: Quality::Stream,
            base: (1920, 1080),
            ideal_res: (1280, 720),
            ideal_fps: (60, 1),
            ..Wiz::default()
        };
        let catalog = Catalog::load(None);
        let mut c = Config::open(&ini, OpenType::Always).unwrap();
        save(&w, Some("Twitch"), &dir, &mut c, &catalog).unwrap();
        let c = Config::open(&ini, OpenType::Existing).unwrap();
        assert_eq!(c.get_string("Output", "Mode"), Some("Simple"));
        assert_eq!(c.get_string("SimpleOutput", "StreamEncoder"), Some("nvenc"));
        assert_eq!(c.get_int("SimpleOutput", "VBitrate"), 6000);
        assert_eq!(c.get_string("SimpleOutput", "UseAdvanced"), None);
        assert_eq!(c.get_string("SimpleOutput", "RecQuality"), Some("Stream"));
        assert_eq!(c.get_string("SimpleOutput", "RecEncoder"), None);
        assert_eq!(c.get_string("Video", "OutputCX"), Some("1280"));
        assert_eq!(c.get_string("Video", "FPSType"), Some("0"));
        assert_eq!(c.get_string("Video", "FPSCommon"), Some("60"));
        assert!(!c.get_bool("Stream1", "EnableMultitrackVideo"));
        assert_eq!(c.get_string("Auth", "Type"), Some("Twitch"));
        let s = Data::from_json_file(dir.join("service.json")).unwrap();
        assert_eq!(s.get_string("type"), "rtmp_common");
        let set = s.get_obj("settings").unwrap();
        assert_eq!(set.get_string("service"), "Twitch");
        assert_eq!(set.get_string("server"), "auto");
        assert_eq!(set.get_string("key"), "cle");
        assert!(!set.get_string("stream_key_link").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Test de bande passante réel contre un serveur RTMP local (FFmpeg en
    /// écoute), puis choix du serveur.
    #[test]
    fn bande_passante_vers_un_serveur_local() {
        let Some(bin) = crate::outputs::bin_dir() else { return };
        let Ok(probe) = std::process::Command::new("ffmpeg").arg("-version").output() else { return };
        if !probe.status.success() {
            return;
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let url = format!("rtmp://127.0.0.1:{port}/live");
        let mut server = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-listen",
                "1",
                "-i",
                &format!("{url}/essai"),
                "-f",
                "null",
                "-",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let mut e = env();
        e.bin = Some(bin);
        e.warmup = Duration::from_millis(500);
        e.measure = Duration::from_secs(3);
        let mut w = Wiz {
            custom_server: true,
            server: url.clone(),
            server_name: url.clone(),
            key: "essai".into(),
            starting_bitrate: 2500,
            ideal_bitrate: 2500,
            ..Wiz::default()
        };
        let (tx, rx) = channel();
        let mut t =
            Tester { env: e, tx, cancel: Arc::new(AtomicBool::new(false)), software_tested: false, rng: MsRand(1) };
        let ok = t.bandwidth(&mut w);
        let _ = server.kill();
        let _ = server.wait();
        let events: Vec<String> = rx
            .try_iter()
            .filter_map(|e| match e {
                Ev::Sub(s) => Some(s),
                Ev::Fail(f) => Some(format!("ÉCHEC {f}")),
                _ => None,
            })
            .collect();
        assert!(ok.is_some(), "{events:?}");
        assert!(events.iter().any(|s| s.starts_with("Test de la bande passante pour : rtmp://127.0.0.1")));
        assert_eq!(w.server, url);
        // Un serveur local suit le débit essayé.
        assert!(w.ideal_bitrate > 0 && w.ideal_bitrate <= 2500, "{}", w.ideal_bitrate);
    }

    /// Essai logiciel réel : x264 encode le bruit, résolution choisie.
    #[test]
    fn essai_logiciel_reel() {
        let Some(bin) = crate::outputs::bin_dir() else { return };
        let mut e = env();
        e.bin = Some(bin);
        e.encode = Duration::from_millis(600);
        let mut w = Wiz { kind: Kind::Recording, base: (1280, 720), ..Wiz::default() };
        let (tx, rx) = channel();
        let mut t =
            Tester { env: e, tx, cancel: Arc::new(AtomicBool::new(false)), software_tested: false, rng: MsRand(1) };
        assert!(t.software(&mut w).is_some());
        assert!(t.software_tested);
        let subs: Vec<String> = rx.try_iter().filter_map(|e| if let Ev::Sub(s) = e { Some(s) } else { None }).collect();
        assert!(subs.contains(&"Test 1280x720 60 FPS...".to_owned()), "{subs:?}");
        assert!(w.ideal_res.1 <= 720 && w.ideal_res.1 >= 240);
    }
}
