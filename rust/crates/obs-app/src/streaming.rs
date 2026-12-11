//! Diffusion : `SimpleOutput` / `AdvancedOutput::SetupStreaming` pour les
//! encodeurs, `rtmp-common.c` / `rtmp-custom.c` / `whip-service.cpp` pour
//! l'adresse, puis la sortie elle-même, comme `rtmp-stream.c`,
//! `obs-ffmpeg-mpegts.c` et le délai d'`obs-output` :
//!
//! - les paquets encodés passent par une file : retenus `DelaySec`
//!   secondes si le délai est actif, puis envoyés ;
//! - sous congestion (plus de 700 ms de vidéo en attente), les images
//!   jetables sont abandonnées, puis toutes les images non clés au-delà de
//!   900 ms, jusqu'à la prochaine image clé (`drop_frames`) ;
//! - une connexion perdue est rétablie après `RetryDelay` secondes,
//!   multipliées par 1,5 à chaque essai, `MaxRetries` fois au plus ; le
//!   flux reprend sur une image clé.
//!
//! RTMP et RTMPS partent en FLV (FLV étendu pour HEVC et AV1), SRT et RIST
//! en MPEG-TS, WHIP par le multiplexeur WHIP de FFmpeg, HLS en segments.

use crate::mixbus::AUDIO_BLOCK;
use crate::outputs::{Canvas, FramePump, Img, audio_encoder, video_encoder};
use crate::services::{CUSTOM_SERVER, Catalog};
use crate::settings_stream::{Kind, StreamForm};
use obs_data::Data;
use obs_platform::encode::{AudioSpec, Encoder, Muxer, Packet, Spec, Streams, VideoSpec};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Seuils de `rtmp-stream.c` (`drop_threshold_usec`,
/// `pframe_drop_threshold_usec`).
const DROP_THRESHOLD_USEC: i64 = 700_000;
const PFRAME_DROP_THRESHOLD_USEC: i64 = 900_000;
/// `enum obs_encoder_priority` : `OBS_NAL_PRIORITY_HIGH`, `…_HIGHEST`.
const PRIORITY_HIGH: u8 = 2;
const PRIORITY_HIGHEST: u8 = 3;
/// `RECONNECT_RETRY_MAX_MSEC`, `RECONNECT_RETRY_BASE_EXP`.
const RETRY_MAX_MSEC: f64 = 15.0 * 60.0 * 1000.0;
const RETRY_BASE_EXP: f64 = 1.5;

/// Adresse et protocole d'une diffusion.
#[derive(Clone, Debug)]
pub struct Target {
    pub protocol: String,
    pub url: String,
    pub format: &'static str,
    /// Réglages du protocole (clé de flux, identifiants…) : jamais écrits
    /// dans le journal.
    pub io: Vec<(String, String)>,
    pub muxer: String,
}

impl Target {
    /// Conteneur annoncé aux encodeurs : WHIP veut les en-têtes dans le
    /// flux (`repeat_headers` de `WHIPService::ApplyEncoderSettings`).
    pub fn encoder_format(&self) -> String {
        if self.format == "whip" { "mpegts" } else { self.format }.to_owned()
    }
}

/// Ce qu'une diffusion va envoyer.
#[derive(Clone, Debug)]
pub struct StreamPlan {
    pub spec: Spec,
    pub target: Target,
    pub size: (u32, u32),
    pub scale_type: i64,
    /// Pistes du mixeur envoyées, une par piste audio : celle du direct,
    /// puis celle de la VOD de Twitch (`VodTrackEnabled`).
    pub mixes: Vec<usize>,
    pub canvas: Canvas,
    /// `DelaySec` si `DelayEnable`.
    pub delay: Duration,
    /// `DelayPreserve`.
    pub preserve: bool,
    /// `RetryDelay`, `MaxRetries` si `Reconnect`.
    pub reconnect: Option<(u32, u32)>,
    /// Nom du service (journal, barre d'état).
    pub service: String,
    /// L'encodeur donne une priorité à ses paquets (NVENC, AMF, QSV) ;
    /// x264 et les encodeurs d'FFmpeg la laissent à 0, et les sous-titres
    /// partent alors avec n'importe quelle image (`add_caption`).
    pub encoder_priority: bool,
    /// Multistream : autres plateformes servies par les mêmes encodeurs.
    pub extras: Vec<crate::multistream::Extra>,
    /// Multistream depuis le canevas vertical : un encodeur à part, à sa
    /// taille.
    pub vertical: Vec<crate::multistream::Extra>,
    /// Vidéo multipiste : qualités à encoder (`spec.video` est la première).
    pub multitrack: Option<crate::multitrack::Plan>,
    /// Encodeur vidéo des réglages, remplacé par la vidéo multipiste.
    pub own_video: Option<VideoSpec>,
}

impl StreamPlan {
    /// Pistes vidéo : numéro de flux, encodeur d'avcodec, priorités.
    fn videos(&self) -> Vec<(usize, crate::caption_sei::Codec, bool)> {
        use crate::caption_sei::Codec;
        let Some(first) = &self.spec.video else { return Vec::new() };
        let mut out = vec![(0, Codec::of(&first.codec), self.encoder_priority)];
        if let Some(m) = &self.multitrack {
            let base = 1 + self.spec.audio.len();
            out.extend(
                m.renditions[1..]
                    .iter()
                    .enumerate()
                    .map(|(i, r)| (base + i, Codec::of(&r.spec.codec), r.encoder_priority)),
            );
        }
        out
    }
}

/// Pourquoi une diffusion ne part pas.
#[derive(Clone, Debug)]
pub enum PrepError {
    Fail(String),
    /// Vidéo multipiste : son nom et l'erreur.
    Multitrack(String, crate::multitrack::Error),
}

impl From<String> for PrepError {
    fn from(e: String) -> Self {
        Self::Fail(e)
    }
}

/// Encodeurs d'OBS qui renseignent `packet->priority`.
pub fn sets_priority(encoder_id: &str) -> bool {
    !encoder_id.starts_with("ffmpeg_")
        && (encoder_id.contains("nvenc") || encoder_id.contains("amf") || encoder_id.contains("qsv"))
}

fn opt(k: &str, v: impl ToString) -> (String, String) {
    (k.to_owned(), v.to_string())
}

/// `RTMP_SetupURL2` : l'application est le chemin de l'adresse, le flux la
/// clé ; des identifiants vont dans l'adresse (authentification d'avformat).
fn rtmp_target(server: &str, key: &str, auth: Option<(&str, &str)>) -> Result<Target, String> {
    let server = server.trim().trim_end_matches('/');
    let (scheme, rest) = server.split_once("://").ok_or_else(bad_url)?;
    let (host, app) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() {
        return Err(bad_url());
    }
    let url = match auth {
        Some((u, p)) if !u.is_empty() => format!("{scheme}://{}:{}@{rest}", enc(u), enc(p)),
        _ => server.to_owned(),
    };
    let mut io = vec![opt("rtmp_app", app), opt("rw_timeout", 30_000_000)];
    if !key.is_empty() {
        io.push(opt("rtmp_playpath", key));
    }
    Ok(Target { protocol: scheme.to_uppercase(), url, format: "flv", io, muxer: String::new() })
}

/// Encodage d'une partie d'adresse (identifiants).
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// « Output.ConnectFail.BadPath ».
fn bad_url() -> String {
    "Adresse de connexion ou chemin invalide. Veuillez vérifier vos paramètres afin de confirmer leur validité.".into()
}

/// Adresse, conteneur et réglages selon le protocole (`rtmp_output`,
/// `ffmpeg_mpegts_muxer`, `whip_output`, `ffmpeg_hls_muxer`).
pub fn target(
    protocol: &str,
    server: &str,
    key: &str,
    auth: Option<(&str, &str)>,
    keyint_sec: i64,
) -> Result<Target, String> {
    if server.trim().is_empty() {
        return Err(bad_url());
    }
    let mut t = match protocol {
        "SRT" => {
            // `connect_mpegts_url` : clé en `streamid`, mot de passe en
            // phrase de chiffrement.
            let mut io = Vec::new();
            if !key.is_empty() {
                io.push(opt("streamid", key));
            }
            if let Some((_, p)) = auth
                && !p.is_empty()
            {
                io.push(opt("passphrase", p));
            }
            Target { protocol: "SRT".into(), url: server.trim().into(), format: "mpegts", io, muxer: String::new() }
        }
        "RIST" => {
            // Clé en secret partagé ; identifiants dans l'adresse (librist).
            let mut io = Vec::new();
            if !key.is_empty() {
                io.push(opt("secret", key));
                io.push(opt("encryption", 128));
            }
            let mut url = server.trim().to_owned();
            if let Some((u, p)) = auth
                && !u.is_empty()
            {
                url.push(if url.contains('?') { '&' } else { '?' });
                url.push_str(&format!("username={}&password={}", enc(u), enc(p)));
            }
            Target { protocol: "RIST".into(), url, format: "mpegts", io, muxer: String::new() }
        }
        "WHIP" => {
            // Envoyé par libdatachannel (`whip_output` d'OBS) : le muxer WHIP
            // de FFmpeg 8 (DTLS de Schannel) annonce une empreinte qui n'est
            // pas celle de son certificat et n'établit pas de clés SRTP.
            let io = if key.is_empty() { Vec::new() } else { vec![("bearer_token".to_owned(), key.to_owned())] };
            Target { protocol: "WHIP".into(), url: server.trim().into(), format: "whip", io, muxer: String::new() }
        }
        "HLS" => {
            let mut muxer = format!(
                "method=PUT http_persistent=1 ignore_io_errors=1 http_user_agent=obs-rs-studio/{}",
                env!("CARGO_PKG_VERSION")
            );
            if keyint_sec > 0 {
                muxer.push_str(&format!(" hls_time={keyint_sec}"));
            }
            Target {
                protocol: "HLS".into(),
                url: server.trim().replace("{stream_key}", key),
                format: "hls",
                io: Vec::new(),
                muxer,
            }
        }
        _ => rtmp_target(server, key, auth)?,
    };
    if t.protocol == "RTMPS" || t.protocol == "RTMP" {
        t.format = "flv";
    }
    Ok(t)
}

/// Liste d'ingests d'un service (`service_ingests_refresh`), premier
/// serveur : celui qu'« Auto » désigne.
fn refresh_ingest(url: &str, secure: bool) -> Option<String> {
    let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).build().new_agent();
    let text = agent.get(url).call().ok()?.body_mut().read_to_string().ok()?;
    let root: Value = serde_json::from_str(&text).ok()?;
    let first = root.get("ingests")?.as_array()?.iter().find(|i| {
        let name = i.get("name").and_then(Value::as_str).unwrap_or("");
        !name.contains("deprecated") && !name.contains("depracated")
    })?;
    let key = if secure { "url_template_secure" } else { "url_template" };
    Some(first.get(key)?.as_str()?.replace("/{stream_key}", ""))
}

/// Adresse obtenue d'une API de service : `(adresse, clé, identifiants)`.
fn api_get(url: &str, timeout: u64) -> Option<Value> {
    let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(timeout))).build().new_agent();
    let text = agent.get(url).call().ok()?.body_mut().read_to_string().ok()?;
    serde_json::from_str(&text).ok()
}

/// Adresse, clé et identifiants d'une connexion.
pub(crate) type Endpoint = (String, String, Option<(String, String)>);

/// `rtmp_common_url` / `rtmp_common_key` / identifiants : adresse réelle
/// d'un service de la liste.
pub(crate) fn common_server(catalog: &Catalog, service: &str, server: &str, key: &str) -> Result<Endpoint, String> {
    let get = |k: &str| catalog.ingest(service, k);
    match (service, server) {
        ("Twitch", "auto") => {
            let url = refresh_ingest("https://ingest.twitch.tv/ingests", false).or_else(|| get("auto"));
            Ok((url.unwrap_or_else(|| "rtmp://ingest.global-contribute.live-video.net/app".into()), key.into(), None))
        }
        ("Amazon IVS", s) if s.starts_with("auto") => {
            let rtmp = s == "auto-rtmp";
            let url = refresh_ingest("https://ingest.contribute.live-video.net/ingests", !rtmp)
                .or_else(|| get(s))
                .ok_or_else(bad_url)?;
            Ok((url, key.into(), None))
        }
        ("Nimo TV", "auto") => {
            let v = api_get(&format!("https://globalcdnweb.nimo.tv/api/ingests/nimo?id={}", enc(key)), 3)
                .ok_or("Nimo TV : la liste des serveurs n'a pas pu être obtenue")?;
            let url = v.pointer("/ingests/0/url").and_then(Value::as_str).ok_or_else(bad_url)?;
            Ok((url.to_owned(), key.into(), None))
        }
        ("SHOWROOM", s) if !key.is_empty() => {
            // `showroom_get_ingest` : adresse et clé rendues par l'API.
            let v = api_get(&format!("{s}{key}"), 30).ok_or("SHOWROOM : la clé n'a pas pu être vérifiée")?;
            let url = v.get("streaming_url_rtmp").and_then(Value::as_str).ok_or_else(bad_url)?;
            let k = v.get("streaming_key").and_then(Value::as_str).unwrap_or("");
            Ok((url.to_owned(), k.to_owned(), None))
        }
        ("Dacast", s) if !key.is_empty() => {
            // `dacast_ingests_load_data` : serveur, identifiants, clé.
            let v = api_get(&format!("{s}{key}"), 3).ok_or("Dacast : la clé n'a pas pu être vérifiée")?;
            let st = v.get("stream").ok_or_else(bad_url)?;
            let f = |k: &str| st.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
            Ok((f("server"), f("streamkey"), Some((f("username"), f("password")))))
        }
        _ => Ok((server.to_owned(), key.to_owned(), None)),
    }
}

/// `apply_video_encoder_settings` / `apply_audio_encoder_settings` de
/// `rtmp-common.c`.
pub(crate) fn apply_service(rec: &Value, max_video: i64, video: &mut Data, audio_kbps: &mut i64) {
    if let Some(k) = rec.get("keyint").and_then(Value::as_i64) {
        video.set_int("keyint_sec", k);
    }
    video.set_string("rate_control", "CBR");
    if let Some(p) = rec.get("profile").and_then(Value::as_str)
        && video.contains("profile")
    {
        video.set_string("profile", p);
    }
    if max_video > 0 && video.get_int("bitrate") > max_video {
        video.set_int("bitrate", max_video);
        video.set_int("buffer_size", max_video);
    }
    if let Some(bf) = rec.get("bframes").and_then(Value::as_i64) {
        video.set_int("bf", bf);
    }
    if let Some(x) = rec.get("x264opts").and_then(Value::as_str) {
        let cur = video.get_string("x264opts").to_owned();
        video.set_string("x264opts", &if cur.is_empty() { x.to_owned() } else { format!("{cur} {x}") });
    }
    if let Some(m) = rec.get("max audio bitrate").and_then(Value::as_i64)
        && *audio_kbps > m
    {
        *audio_kbps = m;
    }
}

/// Prépare la diffusion du profil.
pub fn plan(
    c: &obs_config::Config,
    profile_dir: &Path,
    obs_dir: Option<&Path>,
    fps: (u32, u32),
) -> Result<StreamPlan, String> {
    use crate::settings_output::{OutputForm, fit_bitrate, simple_encoder_id};
    let canvas = Canvas::load(c, fps)?;
    let fpsf = f64::from(fps.0) / f64::from(fps.1.max(1));
    let plugin = obs_dir.map(crate::services::config_dir);
    let catalog = Catalog::load(plugin.as_deref());
    let form = StreamForm::load(profile_dir, c, Catalog::load(plugin.as_deref()), canvas.output, fpsf);
    let s = &form.now;
    let encoders = crate::encoders::Encoders::load(obs_dir);
    let out = OutputForm::load(c, profile_dir, encoders, canvas.base, canvas.output, false);
    let v = &out.now;
    let caps = crate::encoder_props::nvenc_caps().unwrap_or_default();
    let surround = canvas.channels > 2;

    // Service : adresse, clé, protocole.
    let (protocol, server, mut key, mut auth) = match s.kind {
        Kind::Common => {
            let server = if s.server == CUSTOM_SERVER { s.service_custom_server.clone() } else { s.server.clone() };
            let (url, key, auth) = common_server(&catalog, &s.service, &server, &s.key)?;
            let protocol = if url.starts_with("rtmps://") { "RTMPS".to_owned() } else { catalog.protocol(&s.service) };
            (protocol, url, key, auth)
        }
        Kind::Custom => {
            let p = if s.custom_server.starts_with("rtmps://") {
                "RTMPS"
            } else if s.custom_server.starts_with("srt://") {
                "SRT"
            } else if s.custom_server.starts_with("rist://") {
                "RIST"
            } else {
                "RTMP"
            };
            let auth = s.use_auth.then(|| (s.username.clone(), s.password.clone()));
            (p.to_owned(), s.custom_server.clone(), s.key.clone(), auth)
        }
        Kind::Whip => ("WHIP".to_owned(), s.custom_server.clone(), s.key.clone(), None),
    };
    if s.kind == Kind::Custom && matches!(protocol.as_str(), "SRT" | "RIST") && !s.use_auth {
        auth = None;
    }
    // Test de bande passante de Twitch (`bwtest`).
    if s.bwtest && s.service == "Twitch" {
        key.push_str("?bandwidthtest=true");
    }

    // Encodeurs : ceux de la diffusion, recommandations du service.
    let enforce = !s.ignore_recommended;
    let service_rec = (s.kind == Kind::Common)
        .then(|| catalog.find(&s.service).and_then(|(v, _)| v.get("recommended").cloned()))
        .flatten();
    let max_video = catalog.recommended(&s.service, canvas.output, fpsf).video_bitrate;
    let mut size = canvas.output;
    let mut scale_type = canvas.scale_type;
    let (vid, mut vd, aenc, mut akbps, mix);
    if !v.advanced {
        let sv = &v.simple;
        let id = simple_encoder_id(&sv.stream_enc, &out.encoders).to_owned();
        let mut d = Data::new();
        crate::encoder_props::defaults(&id, &caps, &mut d);
        let (k, preset) = match sv.stream_enc.as_str() {
            "qsv" | "qsv_av1" => ("preset", &sv.qsv_preset),
            "amd" | "amd_hevc" => ("preset", &sv.amd_preset),
            "amd_av1" => ("preset", &sv.amd_av1_preset),
            e if e.starts_with("nvenc") => {
                (if id.starts_with("ffmpeg_") { "preset2" } else { "preset" }, &sv.nvenc_preset)
            }
            _ => ("preset", &sv.preset),
        };
        if !preset.is_empty() {
            d.set_string(k, preset);
        }
        d.set_string("rate_control", "CBR");
        d.set_int("bitrate", sv.vbitrate);
        if sv.use_advanced {
            d.set_string("x264opts", &sv.custom);
        }
        let mut a = sv.abitrate;
        if let Some(rec) = &service_rec {
            apply_service(rec, max_video, &mut d, &mut a);
            if !enforce {
                d.set_int("bitrate", sv.vbitrate);
                a = sv.abitrate;
            }
        }
        (vid, vd, aenc, akbps, mix) = (id, d, sv.stream_aenc.clone(), a, 0usize);
    } else {
        let st = &v.stream;
        let file = profile_dir.join("streamEncoder.json");
        let mut d = Data::from_json_file_safe(&file, Some("bak")).ok().unwrap_or_default();
        crate::encoder_props::defaults(&st.encoder, &caps, &mut d);
        let apply =
            c.get_string("AdvOut", "ApplyServiceSettings").is_none() || c.get_bool("AdvOut", "ApplyServiceSettings");
        let track = (st.track.clamp(1, 6) - 1) as usize;
        let mut a = fit_bitrate(v.track_bitrate[track], surround);
        if apply && let Some(rec) = &service_rec {
            let (bitrate, keyint) = (d.get_int("bitrate"), d.get_int("keyint_sec"));
            let mut ignored = a;
            apply_service(rec, max_video, &mut d, if enforce { &mut a } else { &mut ignored });
            if !enforce {
                d.set_int("bitrate", bitrate);
            }
            if keyint != 0 && keyint < d.get_int("keyint_sec") {
                d.set_int("keyint_sec", keyint);
            }
        }
        if st.rescale_filter != 0
            && let Some(r) = crate::outputs::res_of(&st.rescale_res)
        {
            size = r;
            scale_type = st.rescale_filter;
        }
        (vid, vd, aenc, akbps, mix) = (st.encoder.clone(), d, st.aencoder.clone(), a, track);
    }
    // `IsVodTrackEnabled`, `VodTrackMixerIdx`.
    let vod_on = match s.kind {
        Kind::Custom => obs_dir
            .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
            .is_some_and(|u| {
                u.has_user_value("General", "EnableCustomServerVodTrack")
                    && u.get_bool("General", "EnableCustomServerVodTrack")
            }),
        Kind::Common => s.service == "Twitch" && (v.advanced || v.simple.use_advanced),
        Kind::Whip => false,
    };
    let vod = match (vod_on, v.advanced) {
        (false, _) => None,
        (true, false) => v.simple.vod.then_some((1usize, akbps)),
        (true, true) => {
            let t = (v.stream.vod_track.clamp(1, 6) - 1) as usize;
            let mut a = fit_bitrate(v.track_bitrate[t], surround);
            if let Some(m) = service_rec.as_ref().and_then(|r| r.get("max audio bitrate")).and_then(Value::as_i64)
                && enforce
            {
                a = a.min(m);
            }
            (v.stream.vod && t != mix).then_some((t, a))
        }
    };
    if protocol == "WHIP" {
        // `WHIPService::ApplyEncoderSettings`.
        vd.set_int("bf", 0);
    }
    let keyint_sec = vd.get_int("keyint_sec");
    let (vcodec, vopts) = video_encoder(&vid, &vd, fps)?;
    let acodec = if protocol == "WHIP" { "libopus" } else { audio_encoder(&aenc)? };
    if akbps <= 0 {
        akbps = 160;
    }
    let tgt = target(&protocol, &server, &key, auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str())), keyint_sec)?;
    let (vertical, extras): (Vec<_>, Vec<_>) =
        crate::multistream::resolve(&crate::multistream::load(profile_dir), &catalog, keyint_sec)
            .into_iter()
            .partition(|x| x.vertical);
    let delay_on = c.get_bool("Output", "DelayEnable");
    let delay = if delay_on {
        Duration::from_secs(
            c.get_string("Output", "DelaySec").and_then(|v| v.parse().ok()).unwrap_or(20u64).clamp(1, 1800),
        )
    } else {
        Duration::ZERO
    };
    let preserve = c.get_string("Output", "DelayPreserve").is_none() || c.get_bool("Output", "DelayPreserve");
    let reconnect = (c.get_string("Output", "Reconnect").is_none() || c.get_bool("Output", "Reconnect")).then(|| {
        let retry = c.get_string("Output", "RetryDelay").and_then(|v| v.parse().ok()).unwrap_or(2u32).clamp(1, 30);
        let max = c.get_string("Output", "MaxRetries").and_then(|v| v.parse().ok()).unwrap_or(25u32).clamp(1, 10000);
        (retry, max)
    });
    let track = |kbps: i64| AudioSpec {
        codec: acodec.to_owned(),
        sample_rate: canvas.sample_rate,
        channels: canvas.channels,
        bitrate: if kbps > 0 { kbps as u32 } else { 160 },
        title: String::new(),
        options: Vec::new(),
    };
    let mut audio = vec![track(akbps)];
    let mut mixes = vec![mix];
    if let Some((m, kbps)) = vod {
        audio.push(track(kbps));
        mixes.push(m);
    }
    Ok(StreamPlan {
        spec: Spec {
            url: tgt.url.clone(),
            format: Some(tgt.encoder_format()),
            muxer: String::new(),
            video: Some(VideoSpec {
                codec: vcodec,
                width: size.0,
                height: size.1,
                fps,
                options: vopts,
                color: canvas.color,
                full_range: canvas.full_range,
                pix_fmt: canvas.pix_fmt.to_owned(),
            }),
            audio,
        },
        target: tgt,
        size,
        scale_type,
        mixes,
        canvas,
        delay,
        preserve,
        reconnect,
        service: if s.kind == Kind::Common { s.service.clone() } else { protocol.clone() },
        encoder_priority: sets_priority(&vid),
        extras,
        vertical,
        multitrack: None,
        own_video: None,
    })
}

/// Prépare la diffusion, avec la vidéo multipiste si elle est cochée
/// (`SetupMultitrackVideo`). `canvases` : canevas en plus de la collection
/// (uuid et taille) ; `multitrack` faux : la personne a choisi de continuer
/// sans.
pub fn prepare(
    c: &obs_config::Config,
    profile_dir: &Path,
    obs_dir: Option<&Path>,
    fps: (u32, u32),
    canvases: &[(String, (u32, u32))],
    multitrack: bool,
) -> Result<StreamPlan, PrepError> {
    let mut p = plan(c, profile_dir, obs_dir, fps)?;
    if !multitrack {
        return Ok(p);
    }
    let catalog = Catalog::load(obs_dir.map(crate::services::config_dir).as_deref());
    let fpsf = f64::from(fps.0) / f64::from(fps.1.max(1));
    let again = Catalog::load(obs_dir.map(crate::services::config_dir).as_deref());
    let form = StreamForm::load(profile_dir, c, again, p.canvas.output, fpsf);
    let Some(name) = form.multitrack_on() else { return Ok(p) };
    multitrack_plan(&mut p, c, &form, &catalog, obs_dir, canvases, &name)
        .map_err(|e| PrepError::Multitrack(name, e))?;
    Ok(p)
}

/// `MultitrackVideoOutput::PrepareStreaming`.
fn multitrack_plan(
    p: &mut StreamPlan,
    c: &obs_config::Config,
    form: &StreamForm,
    catalog: &Catalog,
    obs_dir: Option<&Path>,
    extra: &[(String, (u32, u32))],
    name: &str,
) -> Result<(), crate::multitrack::Error> {
    use crate::multitrack::{self as mt, CanvasInfo, Error};
    let s = &form.now;
    let mut canvases = vec![CanvasInfo { uuid: None, output: p.canvas.output, base: p.canvas.base }];
    if let Some(uuid) = c.get_string("Stream1", "MultitrackExtraCanvas").filter(|u| !u.is_empty()) {
        let (_, size) = extra
            .iter()
            .find(|(u, _)| u == uuid)
            .ok_or_else(|| Error::Critical("Un canevas configuré supplémentaire est manquant".into()))?;
        canvases.push(CanvasInfo { uuid: Some(uuid.to_owned()), output: *size, base: *size });
    }
    let encoders = crate::encoders::Encoders::load(obs_dir);
    let vod = p.mixes.get(1).copied();
    let mut key = s.key.clone();
    if s.bwtest && s.service == "Twitch" {
        key.push_str("?bandwidthtest=true");
    }
    let (config, confirm) = match s.kind {
        Kind::Common => {
            let url =
                mt::config_url(&catalog.link(&s.service, "multitrack_video_configuration_url").unwrap_or_default());
            let int = |k: &str| if c.get_string("Audio", k).is_some() { c.get_bool("Audio", k) } else { false };
            let post = mt::post_data(
                &mt::Preferences {
                    key: &key,
                    max_bitrate: (!s.mt_bitrate_auto).then_some(s.mt_bitrate),
                    max_tracks: (!s.mt_tracks_auto).then_some(s.mt_tracks),
                    vod: vod.is_some(),
                    canvases: &canvases,
                    fps: p.canvas.fps,
                    sample_rate: p.canvas.sample_rate,
                    channels: p.canvas.channels,
                    adapter: c.get_int("Video", "AdapterIdx"),
                    low_latency: int("LowLatencyAudioBuffering"),
                },
                &encoders,
                mt::capabilities(),
            );
            mt::fetch(&url, &post, name)?
        }
        _ if s.mt_override_on => (mt::custom(&s.mt_override)?, None),
        _ => return Err(Error::Warning("Configuration manquante".into())),
    };
    let caps = crate::encoder_props::nvenc_caps().unwrap_or_default();
    let renditions = mt::renditions(&config, &p.canvas, canvases.len(), &encoders, &caps)?;
    let codec = p.spec.audio[0].codec.clone();
    let audio = mt::audio(&config, name, &codec, &p.canvas, p.mixes[0], vod)?;
    // Serveur « auto » : celui de la configuration.
    let server = match s.kind {
        Kind::Common if s.server == CUSTOM_SERVER => Some(s.service_custom_server.as_str()),
        Kind::Common if s.server.starts_with("auto") => None,
        Kind::Common => Some(s.server.as_str()),
        _ => Some(s.custom_server.as_str()),
    };
    let rtmps = server.is_none().then(|| s.server.to_ascii_lowercase().contains("rtmps"));
    let (url, key) = mt::endpoint(&config, server, &key, rtmps)?;
    let protocol = if url.starts_with("rtmps://") { "RTMPS" } else { "RTMP" };
    let fail = |e: String| Error::Warning(format!("Le démarrage du flux à l'aide de {name} a échoué.\n\n{e}"));
    p.target = target(protocol, &url, &key, None, 2).map_err(fail)?;
    p.spec.url.clone_from(&p.target.url);
    p.spec.format = Some(p.target.encoder_format());
    p.own_video = p.spec.video.take();
    p.spec.video = Some(renditions[0].spec.clone());
    p.size = (renditions[0].spec.width, renditions[0].spec.height);
    p.scale_type = renditions[0].scale_type;
    p.encoder_priority = renditions[0].encoder_priority;
    (p.spec.audio, p.mixes) = audio.into_iter().unzip();
    let dump = (form.now.mt_dump).then(|| dump_path(c, &p.canvas)).flatten();
    p.multitrack = Some(mt::Plan { name: name.to_owned(), renditions, canvases, confirm, dump });
    Ok(())
}

/// `GenerateMultitrackVideoStreamDumpConfig` : fichier de la copie du flux.
fn dump_path(c: &obs_config::Config, canvas: &Canvas) -> Option<String> {
    let mp4 = c.get_bool("Stream1", "MultitrackVideoStreamDumpAsMP4");
    let format = crate::rec_names::format_string(
        c.get_string("Output", "FilenameFormatting").unwrap_or("%CCYY-%MM-%DD %hh-%mm-%ss"),
        "",
        "",
    );
    let path = crate::rec_names::output_filename(
        c.get_string("SimpleOutput", "FilePath").unwrap_or(""),
        if mp4 { "mp4" } else { "flv" },
        c.get_bool("SimpleOutput", "FileNameWithoutSpace"),
        c.get_bool("Output", "OverwriteIfExists"),
        &format,
        &crate::rec_names::NameInfo {
            fps: canvas.fps,
            base: canvas.base,
            output: canvas.output,
            format: canvas.format.clone(),
        },
    );
    if path.is_none() {
        log::warn!("Multitrack stream dump: recording path missing");
    }
    path
}

/// Avant de commencer : message de « Configuration du Stream manquante »
/// quand le service ne peut pas tenter la connexion
/// (`UIValidation::StreamSettingsConfirmation`), et test de bande passante
/// d'un compte connecté (`ConfirmBWTest`).
pub fn precheck(c: &obs_config::Config, profile_dir: &Path, obs_dir: Option<&Path>) -> (Option<&'static str>, bool) {
    let plugin = obs_dir.map(crate::services::config_dir);
    let form = StreamForm::load(profile_dir, c, Catalog::load(plugin.as_deref()), (0, 0), 30.0);
    (missing_of(&form.now), form.now.bwtest && form.now.auth.is_some())
}

fn missing_of(s: &crate::settings_stream::StreamValues) -> Option<&'static str> {
    let (url, key) = match s.kind {
        Kind::Common => (
            if s.server == CUSTOM_SERVER { s.service_custom_server.as_str() } else { s.server.as_str() },
            s.key.as_str(),
        ),
        Kind::Custom | Kind::Whip => (s.custom_server.as_str(), s.key.as_str()),
    };
    let can = match s.kind {
        // `rtmp_common_can_try_to_connect` : Dacast n'a besoin que de la clé.
        Kind::Common if s.service == "Dacast" => !key.is_empty(),
        Kind::Common => !url.is_empty() && !key.is_empty(),
        // `rtmp_custom_can_try_to_connect`, `WHIPService::CanTryToConnect`.
        Kind::Custom | Kind::Whip => !url.is_empty(),
    };
    if can {
        return None;
    }
    let custom = s.kind == Kind::Custom;
    Some(if !custom && url.is_empty() && key.is_empty() {
        "L'URL et la clé de diffusion sont manquantes.

Ouvrez les paramètres et entrez l'URL et la clé de diffusion dans l'onglet Stream."
    } else if !custom && key.is_empty() {
        "La clé de diffusion est manquante.

Ouvrez les paramètres et entrez la clé de diffusion dans l'onglet Stream."
    } else {
        "L'URL de diffusion est manquante.

Ouvrez les paramètres et entrez l'URL de diffusion dans l'onglet Stream."
    })
}

/// État de la connexion.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Connecting,
    Live,
    /// Tentative `attempt`, prochain essai à `at`.
    Reconnecting {
        attempt: u32,
        at: Instant,
    },
    /// Essai de reconnexion en cours.
    Retrying {
        attempt: u32,
    },
}

/// Mesures partagées avec les fils.
#[derive(Default)]
pub struct StreamStats {
    /// Octets envoyés, toutes connexions comprises.
    pub bytes: AtomicU64,
    /// Images vidéo encodées (`total_frames`).
    pub frames: AtomicU64,
    /// Images abandonnées sous congestion (`dropped_frames`).
    pub dropped: AtomicU64,
    /// Images répétées faute de rendu à temps (`MissedFrames`).
    pub lagged: AtomicU64,
    /// Images perdues, l'encodeur ne suivant pas (`SkippedFrames`).
    pub skipped: AtomicU64,
    /// `congestion` (0 à 1).
    pub congestion: Mutex<f32>,
    pub state: Mutex<Option<State>>,
    pub error: Mutex<Option<(String, String)>>,
    /// Fils terminés.
    pub finished: AtomicBool,
    /// Reconnexion réussie (message à afficher une fois).
    pub reconnected: AtomicBool,
    /// Première connexion établie.
    pub was_live: AtomicBool,
}

impl StreamStats {
    pub fn state(&self) -> Option<State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_state(&self, s: Option<State>) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    fn fail(&self, title: &str, msg: String) {
        self.error.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert((title.to_owned(), msg));
    }
}

/// Flux d'une connexion : pistes vidéo et audio.
const MAX_STREAMS: usize = 32;

#[derive(Default)]
struct Q {
    /// Paquets retenus par le délai, avec l'instant où ils partent.
    delayed: VecDeque<(Instant, Packet)>,
    /// Paquets prêts à partir.
    ready: VecDeque<Packet>,
    /// Encodeurs terminés : plus rien n'arrivera.
    closed: bool,
    /// Arrêt immédiat : la file est abandonnée.
    force: bool,
    /// `min_priority` de chaque flux : images abandonnées jusqu'à cette
    /// priorité.
    min_priority: [u8; MAX_STREAMS],
    /// Connexion rétablie : rien ne part avant une image clé.
    wait_key: bool,
    /// `last_dts_usec` de la dernière image mise en file.
    last_video_dts: i64,
    /// Connexion établie (sinon la file est vidée, hors délai préservé).
    connected: bool,
    has_video: bool,
}

/// File des paquets encodés, partagée par les fils d'encodage et d'envoi.
#[derive(Default)]
struct PacketQueue {
    q: Mutex<Q>,
    cv: Condvar,
    /// Images clés demandées aux encodeurs (reconnexions).
    keys: AtomicU64,
}

enum Pop {
    Packet(Packet),
    Idle,
    End,
}

/// Priorité d'abandon d'un paquet (`drop_priority`).
fn priority(p: &Packet) -> u8 {
    if !p.video || p.key { PRIORITY_HIGHEST } else { p.priority }
}

impl PacketQueue {
    fn lock(&self) -> MutexGuard<'_, Q> {
        self.q.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, p: Packet, delay: Duration) {
        let mut q = self.lock();
        q.delayed.push_back((Instant::now() + delay, p));
        drop(q);
        self.cv.notify_all();
    }

    fn close(&self, force: bool) {
        let mut q = self.lock();
        q.closed = true;
        q.force |= force;
        drop(q);
        self.cv.notify_all();
    }

    /// `check_to_drop_frames` : `true` pour le seuil des images non clés.
    fn check_to_drop(q: &mut Q, pframes: bool, stats: &StreamStats) {
        let Some(first) = q.ready.iter().find(|p| p.video).map(Packet::dts_usec) else {
            if !pframes {
                *stats.congestion.lock().unwrap_or_else(|e| e.into_inner()) = 0.0;
            }
            return;
        };
        let duration = q.last_video_dts - first;
        let threshold = if pframes { PFRAME_DROP_THRESHOLD_USEC } else { DROP_THRESHOLD_USEC };
        if !pframes {
            *stats.congestion.lock().unwrap_or_else(|e| e.into_inner()) =
                (duration as f32 / threshold as f32).clamp(0.0, 1.0);
        }
        if duration > threshold {
            // `drop_frames` : seules les images de priorité suffisante restent.
            let keep = if pframes { PRIORITY_HIGHEST } else { PRIORITY_HIGH };
            let before = q.ready.len();
            q.ready.retain(|p| !p.video || priority(p) >= keep);
            stats.dropped.fetch_add((before - q.ready.len()) as u64, Ordering::Relaxed);
            q.min_priority = [keep; MAX_STREAMS];
        }
    }

    /// `add_video_packet` / `add_packet`.
    fn add_ready(q: &mut Q, p: Packet, stats: &StreamStats) {
        if p.video {
            Self::check_to_drop(q, false, stats);
            Self::check_to_drop(q, true, stats);
            let lane = p.stream.min(MAX_STREAMS - 1);
            if priority(&p) < q.min_priority[lane] {
                stats.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            }
            q.min_priority[lane] = 0;
            q.last_video_dts = p.dts_usec();
            q.wait_key = false;
        } else if q.wait_key {
            return;
        }
        q.ready.push_back(p);
    }

    /// Prochain paquet à envoyer ; attend au plus `wait`.
    fn pop(&self, wait: Duration, stats: &StreamStats) -> Pop {
        let mut q = self.lock();
        let deadline = Instant::now() + wait;
        loop {
            if q.force {
                return Pop::End;
            }
            let now = Instant::now();
            while q.delayed.front().is_some_and(|(t, _)| *t <= now) {
                let (_, p) = q.delayed.pop_front().expect("paquet");
                Self::add_ready(&mut q, p, stats);
            }
            if let Some(p) = q.ready.pop_front() {
                return Pop::Packet(p);
            }
            if q.closed && q.delayed.is_empty() {
                return Pop::End;
            }
            let next = q.delayed.front().map_or(deadline, |(t, _)| (*t).min(deadline));
            if now >= deadline {
                return Pop::Idle;
            }
            q = self.cv.wait_timeout(q, next.saturating_duration_since(now)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Hors connexion : les paquets prêts sont abandonnés (le flux reprendra
    /// sur une image clé), sauf si le délai est préservé ; les paquets
    /// retenus partent plus tard d'autant.
    fn disconnected(&self, preserve: bool, stats: &StreamStats) {
        let mut q = self.lock();
        q.connected = false;
        if preserve {
            return;
        }
        let now = Instant::now();
        while q.delayed.front().is_some_and(|(t, _)| *t <= now) {
            let (_, p) = q.delayed.pop_front().expect("paquet");
            Self::add_ready(&mut q, p, stats);
        }
        q.ready.clear();
        q.min_priority = [0; MAX_STREAMS];
        q.wait_key = false;
    }

    /// Connexion rétablie : les paquets retenus partent `outage` plus tard
    /// (délai préservé) ; la file reprend sur une image clé.
    fn reconnected(&self, outage: Duration, preserve: bool) {
        let mut q = self.lock();
        q.connected = true;
        if preserve {
            for (t, _) in &mut q.delayed {
                *t += outage;
            }
        }
        if !q.has_video {
            return;
        }
        // Jusqu'à la première image clé, rien ne part ; chaque piste vidéo
        // reprend ensuite sur la sienne.
        let mut open = [false; MAX_STREAMS];
        let mut started = false;
        q.ready.retain(|p| {
            let lane = p.stream.min(MAX_STREAMS - 1);
            if p.video && p.key {
                open[lane] = true;
                started = true;
            }
            started && (!p.video || open[lane])
        });
        q.wait_key = !started;
        if !started {
            self.keys.fetch_add(1, Ordering::Release);
        }
        for (min, open) in q.min_priority.iter_mut().zip(open) {
            *min = if open { 0 } else { PRIORITY_HIGHEST };
        }
    }

    /// Fin du délai en cours (`s'arrête dans`).
    fn remaining(&self) -> Option<Duration> {
        self.lock().delayed.back().map(|(t, _)| t.saturating_duration_since(Instant::now()))
    }
}

enum Msg {
    Video(Img, u32, u32, i64),
    /// Piste, un plan par canal, position.
    Audio(usize, Vec<Vec<f32>>, i64),
    Stop,
}

/// Sortie des encodeurs vers toutes les connexions : les paquets y sont
/// remis en ordre quand il y a plusieurs pistes vidéo.
struct Fan {
    merge: Mutex<(crate::stream_tracks::Merge, usize)>,
    /// File et nombre de flux qu'elle prend.
    queues: Vec<(Arc<PacketQueue>, usize)>,
    delay: Duration,
}

impl Fan {
    fn send(&self, list: Vec<Packet>) {
        for p in list {
            let Some(((last, n), rest)) = self.queues.split_last() else { return };
            for (q, n) in rest.iter().filter(|(_, n)| p.stream < *n) {
                let _ = n;
                q.push(p.clone(), self.delay);
            }
            if p.stream < *n {
                last.push(p, self.delay);
            }
        }
    }

    fn push(&self, p: Packet) {
        let mut m = self.merge.lock().unwrap_or_else(|e| e.into_inner());
        let out = m.0.push(p);
        // Sous le verrou : les files reçoivent toutes le même ordre.
        self.send(out);
    }

    /// Encodeur terminé ; le dernier ferme les files.
    fn done(&self, video: usize) {
        let mut m = self.merge.lock().unwrap_or_else(|e| e.into_inner());
        let out = m.0.done(video);
        self.send(out);
        m.1 = m.1.saturating_sub(1);
        if m.1 == 0 {
            self.close(false);
        }
    }

    fn close(&self, force: bool) {
        for (q, _) in &self.queues {
            q.close(force);
        }
    }

    /// Images clés demandées jusqu'ici par les connexions rétablies.
    fn keys(&self) -> u64 {
        self.queues.iter().map(|(q, _)| q.keys.load(Ordering::Acquire)).sum()
    }
}

/// Images gardées en attente de chaque encodeur de la vidéo multipiste.
const TRACK_BACKLOG: usize = 30;

/// Encodeurs de la vidéo multipiste.
struct Tracks {
    pump: crate::stream_tracks::MultiPump<obs_video::Readback, Img>,
    /// File de chaque encodeur et ses images en attente.
    txs: Vec<(SyncSender<Msg>, Arc<std::sync::atomic::AtomicUsize>)>,
}

/// Ce qui distingue un encodeur de la vidéo multipiste.
struct TrackEncoder {
    /// Flux de sa vidéo ; son décalage pour les autres paquets.
    offset: usize,
    codec: crate::caption_sei::Codec,
    divisor: u32,
    fps: (u32, u32),
    waiting: Arc<std::sync::atomic::AtomicUsize>,
    /// Heure du rang 0.
    start: chrono::DateTime<chrono::Utc>,
}

/// Une plateforme de plus (multistream) pendant la diffusion.
pub struct ExtraOut {
    pub name: String,
    /// Protocole, vide si la connexion n'a pas pu être préparée.
    pub protocol: String,
    pub stats: Arc<StreamStats>,
    /// Échec déjà signalé à l'écran.
    pub reported: bool,
    queue: Option<Arc<PacketQueue>>,
    sender: Option<JoinHandle<()>>,
}

impl ExtraOut {
    /// Message d'échec (connexion refusée, adresse invalide…).
    pub fn failure(&self) -> Option<String> {
        self.stats
            .error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(_, m)| m.strip_prefix("Échec de la connexion au serveur").unwrap_or(m).trim().to_owned())
    }
}

/// Diffusion en cours.
pub struct Streaming {
    pub plan: StreamPlan,
    tx: SyncSender<Msg>,
    encoders: Vec<JoinHandle<()>>,
    sender: Option<JoinHandle<()>>,
    audio: Option<u64>,
    tracks: Option<Tracks>,
    pub stats: Arc<StreamStats>,
    pub started: Instant,
    queue: Arc<PacketQueue>,
    cancel: Arc<AtomicBool>,
    pump: FramePump<Img>,
    /// Les encodeurs vidéo (le principal, puis chaque qualité de la
    /// vidéo multipiste) prennent leurs images sur le GPU.
    pub gpu: Vec<bool>,
    /// Arrêt demandé (attente de la fin du délai).
    pub stopping: bool,
    /// Sous-titres en attente d'une image (`caption_tracks`) ; le fil
    /// d'envoi en garde aussi une référence.
    #[cfg_attr(not(test), allow(dead_code))]
    captions: Arc<Mutex<crate::caption_sei::Track>>,
    /// Multistream : les autres plateformes.
    pub extras: Vec<ExtraOut>,
}

impl Streaming {
    /// Ouvre les encodeurs et lance la connexion.
    pub fn start(plan: StreamPlan, bin_dir: &Path) -> Result<Self, String> {
        Self::start_with(plan, bin_dir, true)
    }

    /// Diffusion d'essai de l'assistant de configuration (`TestMode`) : ni
    /// son du mixeur ni rendu, l'appelant envoie les images
    /// ([`Self::send_video`]) et le silence ([`Self::send_audio`]).
    pub fn start_test(plan: StreamPlan, bin_dir: &Path) -> Result<Self, String> {
        Self::start_with(plan, bin_dir, false)
    }

    /// Image RGBA de la taille du plan, au rang `pts` ; `false` si la file
    /// de l'encodeur est pleine.
    pub fn send_video(&self, img: Arc<Vec<u8>>, pts: i64) -> bool {
        let (w, h) = self.plan.size;
        self.tx.try_send(Msg::Video(Img::Cpu(img), w, h, pts)).is_ok()
    }

    /// `obs_output_output_caption_text1` : sous-titre affiché deux
    /// secondes, porté par une prochaine image.
    #[cfg(test)]
    pub fn caption_text(&self, text: &str) {
        log::debug!("Caption text: {text}");
        self.captions.lock().unwrap_or_else(|e| e.into_inner()).push(text, crate::caption_sei::DEFAULT_DURATION);
    }

    /// Bloc de son (un plan par canal) à l'échantillon `pts`.
    pub fn send_audio(&self, planes: Vec<Vec<f32>>, pts: i64) -> bool {
        self.tx.try_send(Msg::Audio(0, planes, pts)).is_ok()
    }

    fn start_with(plan: StreamPlan, bin_dir: &Path, mix_audio: bool) -> Result<Self, String> {
        let (encoder, mut streams) = Encoder::open(bin_dir, &plan.spec)?;
        let mut gpu = vec![encoder.gpu_input()];
        // Vidéo multipiste : un encodeur de plus par qualité.
        let mut others = Vec::new();
        if let Some(m) = &plan.multitrack {
            for r in &m.renditions[1..] {
                let spec = Spec { video: Some(r.spec.clone()), audio: Vec::new(), ..plan.spec.clone() };
                let (e, s) = Encoder::open(bin_dir, &spec).map_err(|e| format!("{} : {e}", r.id))?;
                gpu.push(e.gpu_input());
                others.push((e, streams.append(s)));
            }
        }
        // Les autres plateformes : la première vidéo et le son du direct.
        let shared = usize::from(plan.spec.video.is_some()) + 1;
        let head = Arc::new(streams.head(shared)?);
        let streams = Arc::new(streams);
        let stats = Arc::new(StreamStats::default());
        stats.set_state(Some(State::Connecting));
        let new_queue = || {
            let q = Arc::new(PacketQueue::default());
            q.lock().has_video = plan.spec.video.is_some();
            q
        };
        let queue = new_queue();
        let cancel = Arc::new(AtomicBool::new(false));
        // Multistream : une file et un fil d'envoi par plateforme.
        let mut extras = Vec::new();
        let mut queues = vec![(queue.clone(), usize::MAX)];
        let dump = plan.multitrack.as_ref().and_then(|m| m.dump.as_ref()).map(|path| crate::multistream::Extra {
            name: "Copie du flux".into(),
            target: Ok(Target {
                protocol: "FLV".into(),
                url: path.clone(),
                format: if path.ends_with(".mp4") { "mp4" } else { "flv" },
                io: Vec::new(),
                muxer: String::new(),
            }),
            vertical: false,
        });
        for (x, all) in plan.extras.iter().map(|x| (x, false)).chain(dump.iter().map(|x| (x, true))) {
            let st = Arc::new(StreamStats::default());
            let (protocol, queue, sender) = match &x.target {
                Ok(t) => {
                    st.set_state(Some(State::Connecting));
                    let q = new_queue();
                    let mut p = plan.clone();
                    p.target = t.clone();
                    p.service.clone_from(&x.name);
                    p.extras.clear();
                    if !all {
                        p.multitrack = None;
                    }
                    let streams = if all { streams.clone() } else { head.clone() };
                    let (q2, st2, c, bin) = (q.clone(), st.clone(), cancel.clone(), bin_dir.to_owned());
                    let h = std::thread::Builder::new()
                        .name("obs-rs envoi multistream".into())
                        .spawn(move || {
                            let none = Mutex::new(crate::caption_sei::Track::default());
                            send_loop(&bin, &streams, &p, &q2, &st2, &c, &none);
                        })
                        .map_err(|e| e.to_string())?;
                    queues.push((q.clone(), if all { usize::MAX } else { shared }));
                    (t.protocol.clone(), Some(q), Some(h))
                }
                Err(e) => {
                    log::warn!("Multistream: {} skipped: {e}", x.name);
                    st.fail("Échec de la connexion", e.clone());
                    st.finished.store(true, Ordering::Release);
                    (String::new(), None, None)
                }
            };
            extras.push(ExtraOut { name: x.name.clone(), protocol, stats: st, reported: false, queue, sender });
        }
        let (tx, rx) = sync_channel::<Msg>(256);
        let started = Instant::now();
        let videos = plan.videos();
        let lanes: Vec<usize> = videos.iter().map(|v| v.0).collect();
        let fan = Arc::new(Fan {
            merge: Mutex::new((crate::stream_tracks::Merge::new(&lanes), 1 + others.len())),
            queues,
            delay: plan.delay,
        });
        let mut encoders = Vec::new();
        let mut spawn = |enc: Encoder, rx: Receiver<Msg>, track: Option<TrackEncoder>| -> Result<(), String> {
            let (st, fan) = (stats.clone(), fan.clone());
            let h = std::thread::Builder::new()
                .name("obs-rs encodage diffusion".into())
                .spawn(move || encode_loop(enc, &rx, &fan, &st, track))
                .map_err(|e| e.to_string())?;
            encoders.push(h);
            Ok(())
        };
        let tracks = match &plan.multitrack {
            None => {
                spawn(encoder, rx, None)?;
                None
            }
            Some(m) => {
                let start = chrono::Utc::now();
                let mut txs = Vec::new();
                let mut first = Some((encoder, 0usize, tx.clone(), rx));
                let rest = others.into_iter().map(|(e, at)| {
                    let (tx, rx) = sync_channel::<Msg>(256);
                    (e, at, tx, rx)
                });
                for (i, (enc, offset, tx, rx)) in first.take().into_iter().chain(rest).enumerate() {
                    let waiting = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                    let track = TrackEncoder {
                        offset,
                        codec: videos[i].1,
                        divisor: m.renditions[i].divisor,
                        fps: plan.canvas.fps,
                        waiting: waiting.clone(),
                        start,
                    };
                    txs.push((tx, waiting));
                    spawn(enc, rx, Some(track))?;
                }
                let divisors = m.renditions.iter().map(|r| r.divisor).collect();
                Some(Tracks { pump: crate::stream_tracks::MultiPump::new(divisors), txs })
            }
        };
        let captions = Arc::new(Mutex::new(crate::caption_sei::Track::new(lanes.len())));
        if mix_audio {
            // La diffusion du programme : cible des sous-titres reconnus.
            crate::captions::set_stream_track(&captions);
        }
        let send = {
            let (q, st, c, p, bin) = (queue.clone(), stats.clone(), cancel.clone(), plan.clone(), bin_dir.to_owned());
            let cap = captions.clone();
            std::thread::Builder::new()
                .name("obs-rs envoi diffusion".into())
                .spawn(move || send_loop(&bin, &streams, &p, &q, &st, &c, &cap))
                .map_err(|e| e.to_string())?
        };
        let audio = mix_audio.then(|| {
            let sub = audio_subscriber(tx.clone(), plan.mixes.clone(), started, plan.canvas.sample_rate);
            crate::mixbus::hub().subscribe(
                plan.canvas.sample_rate,
                plan.canvas.channels as usize,
                Some(bin_dir.to_owned()),
                sub,
            )
        });
        Ok(Self {
            plan,
            tx,
            encoders,
            sender: Some(send),
            audio,
            tracks,
            stats,
            started,
            queue,
            cancel,
            pump: FramePump::default(),
            gpu,
            stopping: false,
            captions,
            extras,
        })
    }

    /// Files de toutes les connexions : la principale, puis le multistream.
    fn queues(&self) -> impl Iterator<Item = &Arc<PacketQueue>> {
        std::iter::once(&self.queue).chain(self.extras.iter().filter_map(|x| x.queue.as_ref()))
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Image suivante due ? Rang de l'image à rendre maintenant.
    pub fn frame_due(&mut self) -> Option<i64> {
        if self.stopping {
            return None;
        }
        let elapsed = self.elapsed();
        if let Some(t) = &mut self.tracks {
            return t.pump.due(elapsed, self.plan.canvas.fps, &self.stats.lagged);
        }
        self.pump.due(elapsed, self.plan.canvas.fps, &self.stats.lagged)
    }

    pub fn push_frame(&mut self, r: obs_video::Readback, pts: i64) {
        self.pump.push(r, pts);
    }

    /// Vidéo multipiste : ce que chaque qualité demande au rang `rank`
    /// (canevas, taille, mise à l'échelle).
    pub fn track_wants(&self, rank: i64) -> Option<Vec<crate::video::TrackWant>> {
        let (t, m) = (self.tracks.as_ref()?, self.plan.multitrack.as_ref()?);
        Some(
            m.renditions
                .iter()
                .enumerate()
                .map(|(i, r)| t.pump.takes(i, rank).then_some((r.canvas, (r.spec.width, r.spec.height), r.scale_type)))
                .collect(),
        )
    }

    /// Conversion en NV12 de chaque qualité (`None` : relue en RGBA).
    pub fn track_rows(&self) -> Vec<Option<crate::video::Yuv>> {
        self.plan
            .multitrack
            .iter()
            .flat_map(|m| &m.renditions)
            .enumerate()
            .map(|(i, r)| crate::outputs::nv12_rows(Some(&r.spec), self.gpu.get(i).copied().unwrap_or(false)))
            .collect()
    }

    /// Canevas de la vidéo multipiste (`None` : le principal).
    pub fn track_canvases(&self) -> Vec<Option<String>> {
        self.plan.multitrack.iter().flat_map(|m| &m.canvases).map(|c| c.uuid.clone()).collect()
    }

    pub fn push_tracks(&mut self, frames: Vec<Option<obs_video::Readback>>, rank: i64) {
        if let Some(t) = &mut self.tracks {
            t.pump.push(frames, rank);
        }
    }

    pub fn flush(&mut self, read: impl Fn(&obs_video::Readback, bool) -> Option<Img>, wait: bool) {
        if let (Some(t), Some(m)) = (&mut self.tracks, &self.plan.multitrack) {
            let txs = &t.txs;
            t.pump.flush(read, wait, |set| send_set(txs, &m.renditions, set), &self.stats.skipped);
            return;
        }
        let (w, h) = self.plan.size;
        let tx = &self.tx;
        self.pump.flush(read, wait, |img, pts| tx.try_send(Msg::Video(img, w, h, pts)).is_ok(), &self.stats.skipped);
    }

    /// Arrêt : les encodeurs se vident ; avec un délai, l'envoi continue
    /// jusqu'à sa fin, sauf `force` (« Arrêter le streaming (immédiatement) »).
    pub fn request_stop(&mut self, read: impl Fn(&obs_video::Readback, bool) -> Option<Img>, force: bool) {
        if !self.stopping {
            self.flush(read, true);
            self.stopping = true;
            if let Some(id) = self.audio.take() {
                crate::mixbus::hub().unsubscribe(id);
            }
            match &self.tracks {
                Some(t) => {
                    for (tx, _) in &t.txs {
                        let _ = tx.send(Msg::Stop);
                    }
                }
                None => {
                    let _ = self.tx.send(Msg::Stop);
                }
            }
        }
        if force || self.plan.delay.is_zero() {
            for q in self.queues() {
                q.close(force);
            }
        }
        if force {
            self.cancel.store(true, Ordering::Release);
        }
    }

    /// Délai restant avant la fin de l'envoi (arrêt demandé).
    pub fn stopping_in(&self) -> Option<Duration> {
        self.stopping.then(|| self.queue.remaining()).flatten()
    }

    /// Délai restant avant le premier envoi.
    pub fn starting_in(&self) -> Option<Duration> {
        (!self.plan.delay.is_zero()).then(|| (self.started + self.plan.delay).saturating_duration_since(Instant::now()))
    }

    pub fn finished(&self) -> bool {
        self.stats.finished.load(Ordering::Acquire)
    }

    /// Fils rejoints ; l'erreur éventuelle.
    pub fn join(mut self) -> Option<(String, String)> {
        self.cancel.store(true, Ordering::Release);
        for q in self.queues() {
            q.close(true);
        }
        if let Some(id) = self.audio.take() {
            crate::mixbus::hub().unsubscribe(id);
        }
        let _ = self.tx.try_send(Msg::Stop);
        // Lâchées, les files arrêtent aussi leurs encodeurs.
        self.tracks = None;
        for e in self.encoders.drain(..) {
            let _ = e.join();
        }
        if let Some(s) = self.sender.take() {
            let _ = s.join();
        }
        for x in &mut self.extras {
            if let Some(s) = x.sender.take() {
                let _ = s.join();
            }
        }
        self.stats.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Streaming {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        for q in self.queues() {
            q.close(true);
        }
        if let Some(id) = self.audio.take() {
            crate::mixbus::hub().unsubscribe(id);
        }
    }
}

/// Images d'un rang vers les encodeurs de la vidéo multipiste ; faux si
/// l'un d'eux ne suit pas (aucun n'en reçoit alors).
fn send_set(
    txs: &[(SyncSender<Msg>, Arc<std::sync::atomic::AtomicUsize>)],
    renditions: &[crate::multitrack::Rendition],
    set: Vec<(usize, Img, i64)>,
) -> bool {
    if set.iter().any(|(i, ..)| txs[*i].1.load(Ordering::Acquire) >= TRACK_BACKLOG) {
        return false;
    }
    for (i, img, pts) in set {
        let (tx, waiting) = &txs[i];
        let v = &renditions[i].spec;
        waiting.fetch_add(1, Ordering::AcqRel);
        if tx.try_send(Msg::Video(img, v.width, v.height, pts)).is_err() {
            waiting.fetch_sub(1, Ordering::AcqRel);
        }
    }
    true
}

/// Son de la diffusion : ses pistes, depuis son début.
fn audio_subscriber(tx: SyncSender<Msg>, mixes: Vec<usize>, started: Instant, rate: u32) -> crate::mixbus::Subscriber {
    let mut written: Option<i64> = None;
    Box::new(move |tracks, at| {
        if at < started {
            return true;
        }
        let w = written.get_or_insert_with(|| (at.duration_since(started).as_secs_f64() * f64::from(rate)) as i64);
        for (i, mix) in mixes.iter().enumerate() {
            if let Err(TrySendError::Disconnected(_)) = tx.try_send(Msg::Audio(i, tracks[*mix].clone(), *w)) {
                return false;
            }
        }
        *w += AUDIO_BLOCK as i64;
        true
    })
}

/// Mesures de diffusion d'un encodeur de la vidéo multipiste.
#[derive(Default)]
struct Bpm {
    metrics: crate::bpm::Metrics,
    /// Images demandées : `pts`, heures de composition et de demande.
    asked: VecDeque<(i64, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>,
    input: u32,
    encoded: u32,
}

impl Bpm {
    fn ask(&mut self, t: &TrackEncoder, pts: i64) {
        let rank = pts * i64::from(t.divisor);
        let ms = rank as f64 * f64::from(t.fps.1) * 1000.0 / f64::from(t.fps.0.max(1));
        let cts = t.start + chrono::Duration::microseconds((ms * 1000.0) as i64);
        self.asked.push_back((pts, cts, chrono::Utc::now()));
        // Images abandonnées par l'encodeur : oubliées.
        while self.asked.len() > 256 {
            self.asked.pop_front();
        }
        self.input += 1;
    }

    fn inject(&mut self, t: &TrackEncoder, p: &mut Packet, stats: &StreamStats) {
        self.encoded += 1;
        let Some(at) = self.asked.iter().position(|a| a.0 == p.pts) else { return };
        let Some((pts, cts, fer)) = self.asked.remove(at) else { return };
        if !p.key {
            return;
        }
        let now = chrono::Utc::now();
        let n = |v: &AtomicU64| v.load(Ordering::Relaxed) as u32;
        let counters = crate::bpm::Counters {
            rendered: (pts * i64::from(t.divisor) + 1) as u32,
            lagged: n(&stats.lagged),
            dropped: n(&stats.dropped),
            output: n(&stats.frames),
            input: self.input,
            skipped: n(&stats.skipped),
            encoded: self.encoded,
        };
        let times = crate::bpm::Times { cts, fer, ferc: now, pir: now };
        self.metrics.inject(&mut p.data, t.codec, &times, counters, pts == 0);
    }
}

/// Fil d'encodage : images et son vers l'encodeur, paquets vers les files.
fn encode_loop(mut enc: Encoder, rx: &Receiver<Msg>, fan: &Fan, stats: &StreamStats, track: Option<TrackEncoder>) {
    // Vidéo multipiste : les pistes partagent le rang 0.
    let mut v0: Option<i64> = track.as_ref().map(|_| 0);
    let lane = track.as_ref().map_or(0, |t| t.offset);
    let mut bpm = Bpm::default();
    let mut keys = 0;
    let push = |mut p: Packet, bpm: &mut Bpm| {
        if p.video {
            stats.frames.fetch_add(1, Ordering::Relaxed);
            if let Some(t) = &track {
                bpm.inject(t, &mut p, stats);
            }
        }
        p.stream += lane;
        fan.push(p);
    };
    let fail = |e: String| {
        log::warn!("Stream encoder error: {e}");
        stats.fail("Erreur d'encodage", format!("Une erreur d'encodeur s'est produite durant le streaming :\n\n{e}"));
        fan.close(true);
    };
    while let Ok(msg) = rx.recv() {
        let r = match msg {
            Msg::Video(img, w, h, pts) => {
                let base = *v0.get_or_insert(pts);
                if let Some(t) = &track {
                    t.waiting.fetch_sub(1, Ordering::AcqRel);
                    bpm.ask(t, pts);
                }
                let want = fan.keys();
                if want != keys {
                    keys = want;
                    enc.key_frame();
                }
                img.encode(&mut enc, w, h, pts - base)
            }
            Msg::Audio(track, planes, pts) => {
                let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
                enc.audio(track, &refs, pts)
            }
            Msg::Stop => break,
        };
        if let Err(e) = r {
            fail(e);
            return;
        }
        for p in enc.take() {
            push(p, &mut bpm);
        }
    }
    match enc.finish() {
        Ok(rest) => {
            for p in rest {
                push(p, &mut bpm);
            }
        }
        Err(e) => log::warn!("Stream encoder flush: {e}"),
    }
    fan.done(lane);
}

/// Attend `d`, ou moins si l'arrêt est demandé.
fn sleep_unless(d: Duration, cancel: &AtomicBool) {
    let end = Instant::now() + d;
    while !cancel.load(Ordering::Acquire) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50).min(end.saturating_duration_since(Instant::now())));
    }
}

/// Décalage d'horodatage d'une connexion, dans la base du paquet.
fn shift(p: &mut Packet, offset_usec: i64) {
    let off = (i128::from(offset_usec) * i128::from(p.tb.1) / (1_000_000 * i128::from(p.tb.0.max(1)))) as i64;
    p.pts -= off;
    p.dts -= off;
}

/// Sortie WHIP (`whip_output` d'OBS) : pair WebRTC de libdatachannel, offre
/// postée au serveur, réponse appliquée ; la ressource rendue par
/// `Location` est supprimée (DELETE) à la fin.
struct Whip {
    peer: obs_platform::whip::Peer,
    resource: String,
    token: String,
    audio: Option<usize>,
}

/// En-tête `User-Agent` d'OBS (`generate_user_agent`).
fn whip_user_agent() -> String {
    format!("Mozilla/5.0 (OBS-Studio/{}; Windows x86_64; {})", crate::journal::version_string(), crate::langue::tag())
}

fn whip_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        // `CURLOPT_UNRESTRICTED_AUTH` : le jeton suit les redirections.
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
        .build()
        .new_agent()
}

/// Codec WHIP d'un encodeur vidéo (`libx264`, `hevc_nvenc`, `av1_amf`…).
fn whip_codec(encoder: &str) -> Option<obs_platform::whip::VideoCodec> {
    use obs_platform::whip::VideoCodec;
    let e = encoder.to_ascii_lowercase();
    if e.contains("264") {
        Some(VideoCodec::H264)
    } else if e.contains("hevc") || e.contains("265") {
        Some(VideoCodec::Hevc)
    } else if e.contains("av1") {
        Some(VideoCodec::Av1)
    } else {
        None
    }
}

/// Adresse de la ressource : `Location` absolue, ou chemin posé sur
/// l'adresse effective, sans requête (comme OBS avec `curl_url`).
fn whip_resource(effective: &str, location: &str) -> Option<String> {
    let location = location.trim();
    if location.starts_with("http") {
        return Some(location.to_owned());
    }
    let (scheme, rest) = effective.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let path = if location.starts_with('/') { location.to_owned() } else { format!("/{location}") };
    Some(format!("{scheme}://{authority}{path}"))
}

/// Serveurs ICE annoncés par les en-têtes `Link` (`ParseLinkHeader`).
fn whip_link_servers(value: &str) -> Vec<String> {
    value
        .split(',')
        .filter_map(|part| {
            let url = part.split(';').next()?.trim();
            let url = url.strip_prefix('<')?.strip_suffix('>')?;
            (url.starts_with("stun:") || url.starts_with("turn:") || url.starts_with("turns:")).then(|| url.to_owned())
        })
        .collect()
}

impl Whip {
    fn open(bin: &Path, plan: &StreamPlan, cancel: &AtomicBool) -> Result<Self, String> {
        use obs_platform::whip::{Peer, State};
        let t = &plan.target;
        let token = t.io.iter().find(|(k, _)| k == "bearer_token").map(|(_, v)| v.clone()).unwrap_or_default();
        let video = match &plan.spec.video {
            Some(v) => {
                Some(whip_codec(&v.codec).ok_or_else(|| format!("Codec vidéo non pris en charge : {}", v.codec))?)
            }
            None => None,
        };
        let audio = (!plan.spec.audio.is_empty()).then_some(usize::from(video.is_some()));
        let (peer, offer) = Peer::open(bin, video, audio.is_some())?;
        let agent = whip_agent();
        let mut req =
            agent.post(&t.url).header("Content-Type", "application/sdp").header("User-Agent", whip_user_agent());
        if !token.is_empty() {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        let mut resp = req.send(offer.as_bytes()).map_err(|e| format!("Échec de la connexion : {e}"))?;
        let code = resp.status().as_u16();
        if code != 201 {
            return Err(format!("Le serveur WHIP a répondu {code} au lieu de 201."));
        }
        let header = |name: &str| -> Vec<String> {
            resp.headers().get_all(name).iter().filter_map(|v| v.to_str().ok().map(str::to_owned)).collect()
        };
        let location = header("location").pop();
        let links: Vec<String> = header("link").iter().flat_map(|v| whip_link_servers(v)).collect();
        let effective = ureq::ResponseExt::get_uri(&resp).to_string();
        let body = resp.body_mut().read_to_string().map_err(|e| format!("Réponse du serveur WHIP illisible : {e}"))?;
        if body.trim().is_empty() {
            return Err("Le serveur WHIP n'a pas envoyé de réponse SDP.".into());
        }
        let location = location.ok_or("Le serveur WHIP n'a pas donné l'adresse de la ressource (en-tête Location).")?;
        let resource = whip_resource(&effective, &location)
            .ok_or("Le serveur WHIP a donné une adresse de ressource invalide (en-tête Location).")?;
        if !links.is_empty() {
            // Les serveurs relais ne servent qu'à un nouveau rassemblement
            // de candidats, absent de l'API C de libdatachannel.
            log::info!("WHIP: {} ICE server(s) announced by Link headers", links.len());
        }
        let mut me = Self { peer, resource, token, audio };
        let answer = &body[body.find("v=0").unwrap_or(0)..];
        me.peer.set_answer(answer).map_err(|e| format!("Le serveur WHIP a répondu un SDP invalide : {e}"))?;
        let t0 = Instant::now();
        loop {
            match me.peer.state() {
                State::Connected => break,
                State::Failed | State::Disconnected | State::Closed => {
                    return Err("La connexion WebRTC a échoué (ICE ou DTLS).".into());
                }
                _ => {}
            }
            if cancel.load(Ordering::Acquire) {
                return Err("Connexion annulée.".into());
            }
            if t0.elapsed() > Duration::from_secs(15) {
                return Err("La connexion WebRTC n'a pas abouti à temps.".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(me)
    }

    fn write(&mut self, p: &Packet) -> Result<(), String> {
        use obs_platform::whip::State;
        if matches!(self.peer.state(), State::Failed | State::Disconnected | State::Closed) {
            return Err("connexion WebRTC perdue".into());
        }
        if p.video {
            if p.stream == 0 {
                return self.peer.send_video(&p.data, p.dts, p.tb);
            }
        } else if Some(p.stream) == self.audio {
            return self.peer.send_audio(&p.data, p.dts, p.tb);
        }
        Ok(())
    }
}

impl Drop for Whip {
    /// `StopThread` puis `SendDelete`.
    fn drop(&mut self) {
        let mut req = whip_agent().delete(&self.resource).header("User-Agent", whip_user_agent());
        if !self.token.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.token));
        }
        match req.call() {
            Ok(r) if r.status().as_u16() == 200 => {
                log::debug!("Successfully performed DELETE request for resource URL")
            }
            Ok(r) => log::warn!("DELETE request for resource URL failed. HTTP Code: {}", r.status().as_u16()),
            Err(e) => log::warn!("DELETE request for resource URL failed: {e}"),
        }
    }
}

/// Destination d'une connexion : conteneur de FFmpeg ou pair WHIP.
enum Sink {
    Mux(Box<Muxer>),
    Whip(Whip),
}

impl Sink {
    fn write(&mut self, p: &Packet) -> Result<(), String> {
        match self {
            Self::Mux(m) => m.write(p),
            Self::Whip(w) => w.write(p),
        }
    }

    fn bytes(&self) -> u64 {
        match self {
            Self::Mux(m) => m.bytes(),
            Self::Whip(w) => w.peer.bytes(),
        }
    }

    fn finish(self) -> Result<(), String> {
        match self {
            Self::Mux(m) => m.finish(),
            Self::Whip(_) => Ok(()),
        }
    }
}

/// Fil d'envoi : connexion, envoi, reconnexion (`output_reconnect`).
fn send_loop(
    bin: &Path,
    streams: &Streams,
    plan: &StreamPlan,
    q: &PacketQueue,
    stats: &StreamStats,
    cancel: &Arc<AtomicBool>,
    captions: &Mutex<crate::caption_sei::Track>,
) {
    let t = &plan.target;
    let videos = plan.videos();
    let mut short_lives = 0;
    let mut attempt: u32 = 0;
    let mut retry_ms: f64 = 0.0;
    let mut lost_at: Option<Instant> = None;
    loop {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if attempt > 0 {
            stats.set_state(Some(State::Retrying { attempt }));
        }
        let opened = if t.format == "whip" {
            Whip::open(bin, plan, cancel).map(Sink::Whip)
        } else {
            Muxer::open(bin, streams, &t.url, Some(t.format), &t.muxer, &t.io, cancel.clone())
                .map(|m| Sink::Mux(Box::new(m)))
        };
        let mut mux = match opened {
            Ok(m) => m,
            Err(e) => {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                log::warn!("Stream connection failed: {e}");
                if !stats.was_live.load(Ordering::Acquire) || plan.reconnect.is_none() {
                    stats.fail("Échec de la connexion", format!("Échec de la connexion au serveur\n\n{e}"));
                    break;
                }
                if !wait_retry(plan, &mut attempt, &mut retry_ms, q, stats, cancel) {
                    break;
                }
                continue;
            }
        };
        log::info!("Connection to {} successful", t.protocol);
        if let Some(at) = lost_at.take() {
            q.reconnected(at.elapsed(), plan.preserve && !plan.delay.is_zero());
            stats.reconnected.store(true, Ordering::Release);
        } else {
            q.lock().connected = true;
        }
        stats.was_live.store(true, Ordering::Release);
        stats.set_state(Some(State::Live));
        captions.lock().unwrap_or_else(|e| e.into_inner()).restart();
        attempt = 0;
        let up = Instant::now();
        let mut offset: Option<i64> = None;
        let mut sent_before = 0u64;
        let lost = loop {
            match q.pop(Duration::from_millis(100), stats) {
                Pop::Packet(mut p) => {
                    let off = *offset.get_or_insert_with(|| if p.video { p.dts_usec() } else { 0 });
                    if !p.video && p.dts_usec() < off {
                        continue;
                    }
                    shift(&mut p, off);
                    if let Some((lane, (_, codec, prio))) =
                        videos.iter().enumerate().find(|(_, v)| p.video && v.0 == p.stream)
                    {
                        // `send_interleaved` : l'image porte le sous-titre dû.
                        let seconds = (p.pts * i64::from(p.tb.0)) as f64 / f64::from(p.tb.1);
                        let priority = if *prio { p.priority } else { 0 };
                        captions.lock().unwrap_or_else(|e| e.into_inner()).on_video(
                            lane,
                            &mut p.data,
                            seconds,
                            priority,
                            *codec,
                        );
                    }
                    if let Err(e) = mux.write(&p) {
                        log::warn!("Stream send failed: {e}");
                        break true;
                    }
                    let b = mux.bytes();
                    stats.bytes.fetch_add(b - sent_before, Ordering::Relaxed);
                    sent_before = b;
                }
                Pop::Idle => {
                    if cancel.load(Ordering::Acquire) {
                        break false;
                    }
                }
                Pop::End => break false,
            }
        };
        if !lost {
            if !cancel.load(Ordering::Acquire) {
                let _ = mux.finish();
                // SRT, RIST : laisser partir les derniers paquets.
                if matches!(t.protocol.as_str(), "SRT" | "RIST") {
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            break;
        }
        drop(mux);
        // `MAX_RECONNECT_ATTEMPTS` : la configuration de la vidéo multipiste
        // ne vaut que pour une diffusion ; une clé refusée n'est pas
        // redemandée sans fin.
        short_lives = if up.elapsed() < Duration::from_secs(5) { short_lives + 1 } else { 0 };
        if plan.multitrack.is_some() && short_lives > 5 {
            stats.fail("Échec de la connexion", "Déconnecté du serveur.".into());
            break;
        }
        lost_at = Some(Instant::now());
        q.disconnected(plan.preserve && !plan.delay.is_zero(), stats);
        if plan.reconnect.is_none() {
            stats.fail("Échec de la connexion", "Déconnecté du serveur.".into());
            break;
        }
        if !wait_retry(plan, &mut attempt, &mut retry_ms, q, stats, cancel) {
            break;
        }
    }
    stats.set_state(None);
    stats.finished.store(true, Ordering::Release);
}

/// `output_reconnect` : attente avant l'essai suivant ; faux quand les
/// essais sont épuisés ou l'arrêt demandé.
fn wait_retry(
    plan: &StreamPlan,
    attempt: &mut u32,
    retry_ms: &mut f64,
    q: &PacketQueue,
    stats: &StreamStats,
    cancel: &AtomicBool,
) -> bool {
    let Some((retry_sec, max)) = plan.reconnect else { return false };
    if *attempt >= max {
        stats.fail("Échec de la connexion", "Déconnecté du serveur.".into());
        return false;
    }
    if *attempt == 0 {
        *retry_ms = f64::from(retry_sec) * 1000.0;
    } else {
        let mut jitter = [0u8; 1];
        let _ = getrandom::fill(&mut jitter);
        *retry_ms = (*retry_ms * (RETRY_BASE_EXP + f64::from(jitter[0]) / 255.0 * 0.05)).min(RETRY_MAX_MSEC);
    }
    *attempt += 1;
    let wait = Duration::from_millis(*retry_ms as u64);
    log::info!("Reconnecting in {:.2} seconds..", wait.as_secs_f64());
    stats.set_state(Some(State::Reconnecting { attempt: *attempt, at: Instant::now() + wait }));
    let end = Instant::now() + wait;
    while Instant::now() < end && !cancel.load(Ordering::Acquire) {
        sleep_unless(Duration::from_millis(100), cancel);
        q.disconnected(plan.preserve && !plan.delay.is_zero(), stats);
    }
    !cancel.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresses_par_protocole() {
        let t = target("RTMP", "rtmp://live.example.com/app/", "cle", None, 2).unwrap();
        assert_eq!((t.url.as_str(), t.format), ("rtmp://live.example.com/app", "flv"));
        assert!(t.io.contains(&opt("rtmp_app", "app")) && t.io.contains(&opt("rtmp_playpath", "cle")));
        let t = target("RTMP", "rtmp://h:1935/a/b", "k", Some(("moi", "m p")), 2).unwrap();
        assert_eq!(t.url, "rtmp://moi:m%20p@h:1935/a/b");
        assert!(t.io.contains(&opt("rtmp_app", "a/b")));
        let t = target("RTMPS", "rtmps://x.example.com:443/app", "k", None, 2).unwrap();
        assert_eq!((t.protocol.as_str(), t.format), ("RTMPS", "flv"));
        let t = target("SRT", "srt://h:9000", "id", Some(("", "secret")), 2).unwrap();
        assert_eq!(t.format, "mpegts");
        assert!(t.io.contains(&opt("streamid", "id")) && t.io.contains(&opt("passphrase", "secret")));
        let t = target("RIST", "rist://h:5000", "k", Some(("u", "p")), 2).unwrap();
        assert_eq!(t.url, "rist://h:5000?username=u&password=p");
        let t = target("WHIP", "https://w.example.com/whip", "jeton", None, 2).unwrap();
        assert_eq!((t.format, t.muxer.as_str()), ("whip", ""));
        assert_eq!(t.io, [("bearer_token".to_owned(), "jeton".to_owned())]);
        let t = target("HLS", "https://u.example.com/hls?cid={stream_key}", "abc", None, 2).unwrap();
        assert_eq!(t.url, "https://u.example.com/hls?cid=abc");
        assert!(t.muxer.contains("method=PUT") && t.muxer.ends_with("hls_time=2"));
        assert!(target("RTMP", "", "k", None, 2).is_err());
        assert!(target("RTMP", "pas-une-adresse", "k", None, 2).is_err());
    }

    #[test]
    fn recommandations_du_service() {
        let rec: Value = serde_json::from_str(
            r#"{"keyint": 2, "profile": "main", "max audio bitrate": 160, "bframes": 2, "x264opts": "scenecut=0"}"#,
        )
        .unwrap();
        let mut d = Data::new();
        d.set_int("bitrate", 9000);
        d.set_string("x264opts", "a=1");
        let mut a = 320;
        apply_service(&rec, 6000, &mut d, &mut a);
        assert_eq!((d.get_int("bitrate"), d.get_int("buffer_size"), d.get_int("keyint_sec")), (6000, 6000, 2));
        assert_eq!((d.get_int("bf"), d.get_string("x264opts"), a), (2, "a=1 scenecut=0", 160));
        assert_eq!(d.get_string("rate_control"), "CBR");
    }

    fn pkt(video: bool, key: bool, prio: u8, ms: i64) -> Packet {
        Packet {
            stream: usize::from(!video),
            data: vec![0; 10],
            pts: ms,
            dts: ms,
            duration: 0,
            key,
            video,
            priority: prio,
            tb: (1, 1000),
        }
    }

    /// `drop_frames` : au-delà de 700 ms en attente, les images jetables
    /// partent ; au-delà de 900 ms, toutes les images non clés, puis les
    /// suivantes jusqu'à une image clé. Le son reste.
    #[test]
    fn abandon_sous_congestion() {
        let q = PacketQueue::default();
        let stats = StreamStats::default();
        q.push(pkt(true, true, 3, 0), Duration::ZERO);
        for i in 1..=24 {
            q.push(pkt(true, false, if i % 2 == 0 { 0 } else { 2 }, i * 33), Duration::ZERO);
            q.push(pkt(false, true, 3, i * 33), Duration::ZERO);
        }
        // Rien n'a été envoyé : 25 images (792 ms) en attente.
        let mut q2 = q.lock();
        let now = Instant::now();
        while q2.delayed.front().is_some_and(|(t, _)| *t <= now) {
            let (_, p) = q2.delayed.pop_front().unwrap();
            PacketQueue::add_ready(&mut q2, p, &stats);
        }
        let video: Vec<u8> = q2.ready.iter().filter(|p| p.video).map(|p| p.priority).collect();
        assert!(stats.dropped.load(Ordering::Relaxed) > 0);
        assert!(!video.contains(&0), "images jetables abandonnées : {video:?}");
        assert_eq!(q2.ready.iter().filter(|p| !p.video).count(), 24, "le son reste");
        assert!(*stats.congestion.lock().unwrap() > 0.9);
        // Au-delà de 900 ms : seules les images clés restent, la suivante
        // non clé est refusée.
        for i in 25..=30 {
            PacketQueue::add_ready(&mut q2, pkt(true, false, 2, i * 33), &stats);
        }
        assert!(q2.ready.iter().filter(|p| p.video).all(|p| p.key), "seule l'image clé reste");
        assert_eq!(q2.min_priority[0], PRIORITY_HIGHEST);
        PacketQueue::add_ready(&mut q2, pkt(true, true, 3, 1000), &stats);
        assert_eq!(q2.min_priority[0], 0);
    }

    /// Délai : un paquet ne part qu'après `delay` ; l'arrêt forcé abandonne
    /// la file.
    #[test]
    fn delai_puis_arret() {
        let q = PacketQueue::default();
        let stats = StreamStats::default();
        q.push(pkt(true, true, 3, 0), Duration::from_millis(150));
        assert!(matches!(q.pop(Duration::from_millis(20), &stats), Pop::Idle));
        let t0 = Instant::now();
        assert!(matches!(q.pop(Duration::from_millis(500), &stats), Pop::Packet(_)));
        assert!(t0.elapsed() >= Duration::from_millis(100));
        q.push(pkt(true, false, 2, 33), Duration::from_secs(60));
        q.close(false);
        assert!(matches!(q.pop(Duration::from_millis(20), &stats), Pop::Idle), "le délai est attendu");
        q.close(true);
        assert!(matches!(q.pop(Duration::from_millis(20), &stats), Pop::End));
    }

    /// Reconnexion : la file reprend sur une image clé.
    #[test]
    fn reprise_sur_image_cle() {
        let q = PacketQueue::default();
        q.lock().has_video = true;
        let stats = StreamStats::default();
        for p in [pkt(false, true, 3, 0), pkt(true, false, 2, 10), pkt(true, true, 3, 20), pkt(false, true, 3, 21)] {
            q.lock().ready.push_back(p);
        }
        q.reconnected(Duration::from_secs(1), false);
        match q.pop(Duration::ZERO, &stats) {
            Pop::Packet(p) => assert!(p.video && p.key),
            _ => panic!("paquet attendu"),
        }
        // Rien encore d'utile : le son attend aussi la prochaine image clé,
        // et chaque piste vidéo la sienne.
        let q = PacketQueue::default();
        q.lock().has_video = true;
        q.reconnected(Duration::from_secs(1), false);
        let on = |stream: usize, p: Packet| Packet { stream, ..p };
        for p in [
            pkt(false, true, 3, 0),
            pkt(true, false, 2, 10),
            pkt(true, true, 3, 20),
            on(2, pkt(true, false, 2, 20)),
            pkt(false, true, 3, 21),
            on(2, pkt(true, true, 3, 30)),
        ] {
            q.push(p, Duration::ZERO);
        }
        let mut got = Vec::new();
        while let Pop::Packet(p) = q.pop(Duration::ZERO, &stats) {
            got.push((p.stream, p.dts));
        }
        assert_eq!(got, [(0, 20), (1, 21), (2, 30)]);
    }

    /// Relais TCP : la première connexion part vers `ports[0]` et est
    /// coupée après `cut` ; la suivante part vers `ports[1]`.
    fn relais_coupe(l: &std::net::TcpListener, ports: [u16; 2], cut: Duration) {
        use std::io::{ErrorKind, Read, Write};
        for (i, port) in ports.into_iter().enumerate() {
            let (mut a, _) = l.accept().unwrap();
            let mut b = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            let tick = Some(Duration::from_millis(5));
            a.set_read_timeout(tick).unwrap();
            b.set_read_timeout(tick).unwrap();
            let start = Instant::now();
            let mut buf = vec![0u8; 64 * 1024];
            let idle = |e: &std::io::Error| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut);
            'relais: loop {
                if i == 0 && start.elapsed() >= cut {
                    break;
                }
                for dir in 0..2 {
                    let (from, to) = if dir == 0 { (&mut a, &mut b) } else { (&mut b, &mut a) };
                    match from.read(&mut buf) {
                        Ok(0) => break 'relais,
                        Ok(n) => {
                            if to.write_all(&buf[..n]).is_err() {
                                break 'relais;
                            }
                        }
                        Err(e) if idle(&e) => {}
                        Err(_) => break 'relais,
                    }
                }
            }
            let _ = a.shutdown(std::net::Shutdown::Both);
            let _ = b.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Reconnexion réelle : le serveur coupe la connexion en pleine
    /// diffusion ; après `RetryDelay`, la diffusion reprend vers un second
    /// serveur, depuis une image clé.
    #[test]
    fn reconnexion_reelle() {
        let Some(bin) = crate::outputs::bin_dir() else { return };
        let dir = std::env::temp_dir().join(format!("obs-rs-reconnexion-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let relay = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let rport = relay.local_addr().unwrap().port();
        std::fs::write(
            dir.join("basic.ini"),
            "[Video]
BaseCX=320
BaseCY=180
OutputCX=160
OutputCY=90
FPSCommon=30

             [Output]
Mode=Simple
Reconnect=true
RetryDelay=1
MaxRetries=3

             [SimpleOutput]
StreamEncoder=x264
VBitrate=600
ABitrate=128
",
        )
        .unwrap();
        std::fs::write(
            dir.join("service.json"),
            format!(r#"{{"type":"rtmp_custom","settings":{{"server":"rtmp://127.0.0.1:{rport}/live","key":"cle"}}}}"#),
        )
        .unwrap();
        let c = obs_config::Config::open(dir.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
        let p = plan(&c, &dir, None, (30, 1)).unwrap();
        assert_eq!(p.reconnect, Some((1, 3)));
        let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let ports = [free(), free()];
        let listeners: Vec<_> = ports
            .iter()
            .map(|&port| {
                let b = bin.clone();
                std::thread::spawn(move || {
                    let url = format!("rtmp://127.0.0.1:{port}/live/cle");
                    obs_platform::encode::probe_with(&b, &url, &[("listen", "1"), ("timeout", "20")])
                })
            })
            .collect();
        std::thread::sleep(Duration::from_millis(300));
        let relay = std::thread::spawn(move || relais_coupe(&relay, ports, Duration::from_millis(1200)));
        let s = Streaming::start(p, &bin).unwrap();
        let (w, h) = s.plan.size;
        let img = Arc::new(vec![120u8; (w * h * 4) as usize]);
        let mut states = Vec::new();
        for i in 0..150 {
            s.tx.send(Msg::Video(Img::Cpu(img.clone()), w, h, i)).unwrap();
            if let Some(st) = s.stats.state() {
                let name = match st {
                    State::Connecting => "connexion",
                    State::Live => "direct",
                    State::Reconnecting { .. } => "attente",
                    State::Retrying { .. } => "essai",
                };
                if states.last() != Some(&name) {
                    states.push(name);
                }
            }
            std::thread::sleep(Duration::from_millis(33));
        }
        assert!(s.stats.reconnected.load(Ordering::Acquire), "{states:?}");
        let mut s = s;
        s.request_stop(|_, _| None, false);
        let t0 = Instant::now();
        while !s.finished() {
            assert!(t0.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(s.join(), None);
        relay.join().unwrap();
        let got: Vec<_> = listeners.into_iter().map(|l| l.join().unwrap().expect("réception")).collect();
        let _ = std::fs::remove_dir_all(&dir);
        let frames = |i: usize| got[i].1.iter().find(|(n, _)| n == "h264").map_or(0, |v| v.1);
        assert!(frames(0) > 10 && frames(1) > 10, "{got:?}");
        assert!(states.contains(&"attente") && states.ends_with(&["direct"]), "{states:?}");
    }

    /// Vidéo multipiste complète : la configuration donnée par la personne,
    /// trois qualités et deux pistes de son envoyées à un vrai serveur RTMP
    /// (FFmpeg), et leur copie dans un fichier.
    #[test]
    fn multipiste_reelle() {
        use crate::multitrack::tests::sample;
        let Some(bin) = crate::outputs::bin_dir() else { return };
        let dir = std::env::temp_dir().join(format!("obs-rs-multipiste-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let url = format!("rtmp://127.0.0.1:{port}/live");
        std::fs::write(
            dir.join("basic.ini"),
            format!(
                "[Video]\nBaseCX=640\nBaseCY=360\nOutputCX=320\nOutputCY=180\nFPSCommon=30\n\
                 [Output]\nMode=Simple\nReconnect=false\n\
                 [SimpleOutput]\nStreamEncoder=x264\nVBitrate=600\nABitrate=128\nVodTrackEnabled=true\n\
                 FilePath={}\n\
                 [Stream1]\nEnableMultitrackVideo=true\nMultitrackVideoStreamDumpEnabled=true\n\
                 MultitrackVideoConfigOverrideEnabled=true\n",
                dir.display().to_string().replace('\\', "/"),
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("service.json"),
            format!(r#"{{"type":"rtmp_custom","settings":{{"server":"{url}","key":"cle"}}}}"#),
        )
        .unwrap();
        std::fs::write(dir.join("user.ini"), "[General]\nEnableCustomServerVodTrack=true\n").unwrap();
        let mut c = obs_config::Config::open(dir.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
        let text = serde_json::json!({ "text": sample(&url).to_string() }).to_string();
        c.set_string("Stream1", "MultitrackVideoConfigOverride", &text);
        // « Continuer sans » : la diffusion ordinaire, avec sa piste VOD.
        let simple = prepare(&c, &dir, Some(&dir), (30, 1), &[], false).unwrap();
        assert!(simple.multitrack.is_none());
        assert_eq!((simple.spec.audio.len(), simple.mixes.clone()), (2, vec![0, 1]));
        let p = prepare(&c, &dir, Some(&dir), (30, 1), &[], true).unwrap();
        let m = p.multitrack.as_ref().unwrap();
        assert_eq!(
            m.renditions.iter().map(|r| (r.spec.width, r.divisor)).collect::<Vec<_>>(),
            [(320, 1), (160, 1), (96, 2)]
        );
        assert_eq!(p.mixes, [0, 1]);
        assert!(p.own_video.is_some());
        let dump = m.dump.clone().unwrap();
        let listener = {
            let b = bin.clone();
            std::thread::spawn(move || {
                let url = format!("rtmp://127.0.0.1:{port}/live/cle");
                obs_platform::encode::probe_with(&b, &url, &[("listen", "1"), ("timeout", "20")])
            })
        };
        std::thread::sleep(Duration::from_millis(400));
        let mut s = Streaming::start_test(p, &bin).unwrap();
        let m = s.plan.multitrack.clone().unwrap();
        let imgs: Vec<_> =
            m.renditions.iter().map(|r| Arc::new(vec![110u8; (r.spec.width * r.spec.height * 4) as usize])).collect();
        let (rate, ch) = (f64::from(s.plan.canvas.sample_rate), s.plan.canvas.channels as usize);
        let block = AUDIO_BLOCK as i64;
        let (start, mut v, mut a) = (Instant::now(), 0i64, 0i64);
        while start.elapsed() < Duration::from_secs(5) {
            let el = start.elapsed().as_secs_f64();
            while v <= (el * 30.0) as i64 {
                let set = (0..imgs.len())
                    .filter(|&i| v % i64::from(m.renditions[i].divisor) == 0)
                    .map(|i| (i, Img::Cpu(imgs[i].clone()), v / i64::from(m.renditions[i].divisor)))
                    .collect();
                assert!(send_set(&s.tracks.as_ref().unwrap().txs, &m.renditions, set));
                v += 1;
            }
            while a + block <= (el * rate) as i64 {
                for i in 0..2 {
                    s.tx.send(Msg::Audio(i, vec![vec![0.0; block as usize]; ch], a)).unwrap();
                }
                a += block;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.stats.state(), Some(State::Live));
        s.request_stop(|_, _| None, false);
        let t0 = Instant::now();
        while !s.finished() {
            assert!(t0.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(s.join(), None);
        let count = |got: &[(String, u64)], n: &str| got.iter().filter(|t| t.0 == n).map(|t| t.1).collect::<Vec<_>>();
        let (_, got) = listener.join().unwrap().expect("réception");
        let (_, file) = obs_platform::encode::probe_with(&bin, &dump, &[]).expect("copie du flux");
        let _ = std::fs::remove_dir_all(&dir);
        for list in [&got, &file] {
            let (h, a) = (count(list, "h264"), count(list, "aac"));
            assert_eq!((h.len(), a.len()), (3, 2), "{got:?} {file:?}");
            assert!(h[0] >= 130 && h[1] >= 130 && (60..=90).contains(&h[2]), "{list:?}");
            assert!(a[0] > 200 && a[1] > 200, "{list:?}");
        }
    }

    /// Sous-titre dans une vraie diffusion RTMP : un serveur FFmpeg local
    /// enregistre le flux, puis le décodeur de sous-titres d'FFmpeg
    /// (`subcc`) relit le texte porté par les SEI.
    ///
    /// Comme OBS, le SEI suit l'image dans le paquet ; le décodeur H.264
    /// d'FFmpeg ignore ces SEI tardifs (« Late SEI is not implemented »),
    /// alors l'essai les replace devant leur image avant de relire.
    #[test]
    fn sous_titres_dans_le_flux() {
        let Some(bin) = crate::outputs::bin_dir() else { return };
        let Ok(probe) = std::process::Command::new("ffmpeg").arg("-version").output() else { return };
        if !probe.status.success() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("obs-rs-cc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let url = format!("rtmp://127.0.0.1:{port}/live");
        let quiet = || std::process::Stdio::null();
        let mut server = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-listen", "1", "-i", &format!("{url}/essai")])
            .args(["-c", "copy", "-y", "cc.flv"])
            .current_dir(&dir)
            .stdin(quiet())
            .stdout(quiet())
            .stderr(quiet())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let fps = (30u32, 1u32);
        let mut d = Data::new();
        d.set_string("rate_control", "CBR");
        d.set_int("bitrate", 1000);
        d.set_string("preset", "veryfast");
        d.set_int("keyint_sec", 1);
        // Sans images B, le H.264 brut relu garde ses horodatages.
        d.set_int("bf", 0);
        let (vcodec, vopts) = video_encoder("obs_x264", &d, fps).unwrap();
        let mut canvas = Canvas::load(&obs_config::Config::parse(""), fps).unwrap();
        canvas.output = (320, 240);
        let target = target("RTMP", &url, "essai", None, 1).unwrap();
        let plan = StreamPlan {
            spec: Spec {
                url: target.url.clone(),
                format: Some(target.format.to_owned()),
                muxer: String::new(),
                video: Some(VideoSpec {
                    codec: vcodec,
                    width: 320,
                    height: 240,
                    fps,
                    options: vopts,
                    color: canvas.color,
                    full_range: canvas.full_range,
                    pix_fmt: canvas.pix_fmt.to_owned(),
                }),
                audio: vec![AudioSpec {
                    codec: "aac".into(),
                    sample_rate: canvas.sample_rate,
                    channels: canvas.channels,
                    bitrate: 64,
                    title: String::new(),
                    options: Vec::new(),
                }],
            },
            target,
            size: (320, 240),
            scale_type: canvas.scale_type,
            mixes: vec![0],
            canvas: canvas.clone(),
            delay: Duration::ZERO,
            preserve: false,
            reconnect: None,
            service: "RTMP".into(),
            encoder_priority: false,
            extras: Vec::new(),
            vertical: Vec::new(),
            multitrack: None,
            own_video: None,
        };
        let mut s = Streaming::start_test(plan, &bin).unwrap();
        let img = Arc::new(vec![128u8; 320 * 240 * 4]);
        let start = Instant::now();
        let (mut v, mut a) = (0i64, 0i64);
        let block = AUDIO_BLOCK as i64;
        let mut said = [false; 2];
        while start.elapsed() < Duration::from_secs(5) {
            let el = start.elapsed().as_secs_f64();
            while v <= (el * 30.0) as i64 {
                s.send_video(img.clone(), v);
                v += 1;
            }
            while a + block <= (el * f64::from(canvas.sample_rate)) as i64 {
                s.send_audio(vec![vec![0.0; block as usize]; canvas.channels as usize], a);
                a += block;
            }
            if s.stats.state() == Some(State::Live) {
                if !said[0] {
                    s.caption_text("Bonjour à tous, ceci est un essai");
                    said[0] = true;
                } else if !said[1] && el > 3.0 {
                    s.caption_text("Deuxième ligne");
                    said[1] = true;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        s.request_stop(|_, _| None, false);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !s.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let err = s.join();
        let _ = server.wait();
        assert!(err.is_none(), "{err:?}");
        let ffmpeg = |args: &[&str]| {
            std::process::Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap()
        };
        ffmpeg(&["-i", "cc.flv", "-c:v", "copy", "-an", "-bsf:v", "h264_mp4toannexb", "-f", "h264", "cc.h264"]);
        let raw = std::fs::read(dir.join("cc.h264")).unwrap();
        let starts: Vec<usize> = raw.windows(3).enumerate().filter(|(_, w)| *w == [0, 0, 1]).map(|(i, _)| i).collect();
        let mut nals: Vec<&[u8]> = Vec::new();
        for (k, &st) in starts.iter().enumerate() {
            let end = starts.get(k + 1).map_or(raw.len(), |&n| if raw[n - 1] == 0 { n - 1 } else { n });
            nals.push(&raw[st + 3..end]);
        }
        let mut fixed: Vec<&[u8]> = Vec::new();
        let mut moved = 0;
        for n in nals {
            if n[0] & 0x1F == 6 && n.get(1) == Some(&4) {
                let slice = fixed.iter().rposition(|x| matches!(x[0] & 0x1F, 1 | 5)).unwrap();
                fixed.insert(slice, n);
                moved += 1;
            } else {
                fixed.push(n);
            }
        }
        assert_eq!(moved, 2);
        let annexb: Vec<u8> = fixed.iter().flat_map(|n| [&[0u8, 0, 0, 1][..], n].concat()).collect();
        std::fs::write(dir.join("fixed.h264"), annexb).unwrap();
        ffmpeg(&["-framerate", "30", "-i", "fixed.h264", "-c", "copy", "fixed.mkv"]);
        let out = ffmpeg(&["-f", "lavfi", "-i", "movie=fixed.mkv[out0+subcc]", "-map", "0:1", "-f", "srt", "-"]);
        let _ = std::fs::remove_dir_all(&dir);
        let srt = String::from_utf8_lossy(&out.stdout).into_owned();
        // Écran de 32 colonnes : le texte passe à la ligne.
        let lines: Vec<&str> = srt.lines().map(str::trim).collect();
        assert!(
            lines.windows(2).any(|w| w[0].ends_with("Bonjour à tous, ceci est un") && w[1].starts_with("essai")),
            "{srt}
{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(srt.contains("Deuxième ligne"), "{srt}");
    }

    /// Offre WHIP réelle : le multiplexeur WHIP du FFmpeg d'OBS envoie au
    /// serveur du service « WHIP » (`whip_custom`) un POST `application/sdp`
    /// avec le jeton porteur, et l'offre annonce H.264 et Opus. Le serveur
    /// local de l'essai lit la requête puis refuse : la diffusion s'arrête
    /// sur une erreur.
    #[test]
    fn whip_offre_reelle() {
        use std::io::{Read, Write};
        let Some(bin) = crate::outputs::bin_dir() else { return };
        let dir = std::env::temp_dir().join(format!("obs-rs-whip-offre-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let got = Arc::new(Mutex::new(None::<String>));
        let seen = got.clone();
        std::thread::spawn(move || {
            let Ok((mut c, _)) = server.accept() else { return };
            let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
            let mut req = Vec::new();
            let mut buf = [0u8; 8192];
            while let Ok(n) = c.read(&mut buf) {
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req);
                if let Some(h) = text.find("\r\n\r\n") {
                    let len = text[..h]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().to_owned())
                        })
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    if req.len() >= h + 4 + len {
                        break;
                    }
                }
            }
            *seen.lock().unwrap() = Some(String::from_utf8_lossy(&req).into_owned());
            let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        });
        std::fs::write(
            dir.join("basic.ini"),
            "[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=320\nOutputCY=180\nFPSCommon=30\n\n\
             [Output]\nMode=Simple\n\n[SimpleOutput]\nStreamEncoder=x264\nVBitrate=800\nABitrate=128\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("service.json"),
            format!(
                r#"{{"type":"whip_custom","settings":{{"server":"http://127.0.0.1:{port}/direct/whip","bearer_token":"jeton-essai"}}}}"#
            ),
        )
        .unwrap();
        let c = obs_config::Config::open(dir.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
        let p = plan(&c, &dir, None, (30, 1)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((p.target.protocol.as_str(), p.target.format), ("WHIP", "whip"));
        assert_eq!(p.spec.audio[0].codec, "libopus");
        let (rate, channels) = (p.canvas.sample_rate, p.canvas.channels as usize);
        let mut s = Streaming::start_test(p, &bin).unwrap();
        let img = Arc::new(vec![90u8; 320 * 180 * 4]);
        let block = AUDIO_BLOCK as i64;
        let start = Instant::now();
        let (mut v, mut a) = (0i64, 0i64);
        while got.lock().unwrap().is_none() && !s.finished() && start.elapsed() < Duration::from_secs(10) {
            let el = start.elapsed().as_secs_f64();
            while v <= (el * 30.0) as i64 {
                s.send_video(img.clone(), v);
                v += 1;
            }
            while a + block <= (el * f64::from(rate)) as i64 {
                s.send_audio(vec![vec![0.0; block as usize]; channels], a);
                a += block;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let t0 = Instant::now();
        while !s.finished() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        s.request_stop(|_, _| None, false);
        while !s.finished() {
            assert!(t0.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
        let live = s.stats.was_live.load(Ordering::Acquire);
        let err = s.join();
        assert!(!live, "aucun direct quand le serveur refuse");
        let req = got.lock().unwrap().clone().expect("requête WHIP reçue");
        let (head, body) = req.split_once("\r\n\r\n").unwrap();
        let lower = head.to_ascii_lowercase();
        assert!(head.starts_with("POST /direct/whip HTTP/1.1\r\n"), "{head}");
        assert!(lower.contains("\r\ncontent-type: application/sdp"), "{head}");
        assert!(lower.contains("\r\nauthorization: bearer jeton-essai"), "{head}");
        assert!(lower.contains("\r\nuser-agent: mozilla/5.0 (obs-studio/"), "{head}");
        assert!(body.starts_with("v=0"), "{body}");
        let video = body.split("m=").find(|m| m.starts_with("video")).expect("piste vidéo");
        let audio = body.split("m=").find(|m| m.starts_with("audio")).expect("piste audio");
        assert!(video.contains("H264/90000"), "{body}");
        assert!(audio.contains("opus/48000/2"), "{body}");
        assert!(body.contains("a=fingerprint:sha-256") && body.contains("a=ice-ufrag:"), "{body}");
        assert!(err.is_some(), "le refus du serveur arrête la diffusion");
    }

    /// WHIP complet, sans serveur extérieur : un récepteur WebRTC écrit en
    /// Rust (webrtc-rs) sert de serveur WHIP. La sortie poste son offre SDP
    /// avec le jeton porteur, reçoit la réponse (201, `Location`), puis
    /// l'échange va jusqu'au bout : ICE (STUN), DTLS, SRTP. Le récepteur
    /// compte les paquets RTP déchiffrés de chaque piste : images H.264 et
    /// son Opus ; l'arrêt envoie le DELETE de fin de session.
    #[test]
    fn whip_echange_complet() {
        use std::io::{Read, Write};
        use webrtc::peer_connection::{
            MediaEngine, PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder,
            RTCPeerConnectionState, RTCSessionDescription, Registry, SettingEngineBuilder,
            register_default_interceptors,
        };
        let Some(bin) = crate::outputs::bin_dir() else { return };

        #[derive(Default)]
        struct Seen {
            packets: Mutex<std::collections::HashMap<String, usize>>,
            video_ts: Mutex<Vec<u32>>,
            connected: AtomicBool,
        }
        struct Handler(Arc<Seen>);
        #[async_trait::async_trait]
        impl PeerConnectionEventHandler for Handler {
            async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
                if state == RTCPeerConnectionState::Connected {
                    self.0.connected.store(true, Ordering::Release);
                }
            }
            async fn on_track(&self, track: Arc<dyn webrtc::media_stream::track_remote::TrackRemote>) {
                let seen = self.0.clone();
                tokio::spawn(async move {
                    while let Some(e) = track.poll().await {
                        if let webrtc::media_stream::track_remote::TrackRemoteEvent::OnRtpPacket(p) = e {
                            let mime = match track.codec(p.header.ssrc).await {
                                Some(c) => c.mime_type.to_ascii_lowercase(),
                                None => format!("pt{}", p.header.payload_type),
                            };
                            let mut packets = seen.packets.lock().unwrap();
                            if mime == "video/h264" {
                                // NAL entier (pas de FU-A) de type 7 : SPS.
                                if p.payload.first().is_some_and(|b| b & 0x1f == 7) {
                                    *packets.entry("sps".into()).or_default() += 1;
                                }
                                let mut ts = seen.video_ts.lock().unwrap();
                                if ts.last() != Some(&p.header.timestamp) {
                                    ts.push(p.header.timestamp);
                                }
                            }
                            *packets.entry(mime).or_default() += 1;
                        }
                    }
                });
            }
        }

        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let seen = Arc::new(Seen::default());
        let pc = rt.block_on(async {
            let mut media = MediaEngine::default();
            media.register_default_codecs().unwrap();
            let registry = register_default_interceptors(Registry::new(), &mut media).unwrap();
            PeerConnectionBuilder::new()
                .with_configuration(RTCConfigurationBuilder::new().build())
                .with_media_engine(media)
                // ICE-lite, comme les serveurs WHIP (MediaMTX, Cloudflare).
                .with_setting_engine(SettingEngineBuilder::new().with_lite(true).build())
                .with_interceptor_registry(registry)
                .with_handler(Arc::new(Handler(seen.clone())) as Arc<dyn PeerConnectionEventHandler>)
                .with_udp_addrs(vec!["127.0.0.1:0"])
                .build()
                .await
                .unwrap()
        });
        let pc = Arc::new(pc);

        // Serveur WHIP : POST (offre -> réponse), DELETE (fin).
        let http = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = http.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let (log, pc2, handle) = (asked.clone(), pc.clone(), rt.handle().clone());
        std::thread::spawn(move || {
            for c in http.incoming() {
                let Ok(mut c) = c else { break };
                let mut req = Vec::new();
                let mut buf = [0u8; 8192];
                let _ = c.set_read_timeout(Some(Duration::from_secs(3)));
                let mut split = None;
                while let Ok(n) = c.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                    if let Some(h) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&req[..h]).to_ascii_lowercase();
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().to_owned()))
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(0);
                        if req.len() >= h + 4 + len {
                            split = Some(h);
                            break;
                        }
                    }
                }
                let Some(h) = split else { continue };
                let head = String::from_utf8_lossy(&req[..h]).into_owned();
                let body = String::from_utf8_lossy(&req[h + 4..]).into_owned();
                log.lock().unwrap().push((head.clone(), body.clone()));
                if head.starts_with("POST ") {
                    let pc = pc2.clone();
                    let answer = handle.block_on(async move {
                        pc.set_remote_description(RTCSessionDescription::offer(body).ok()?).await.ok()?;
                        let answer = pc.create_answer(None).await.ok()?;
                        pc.set_local_description(answer).await.ok()?;
                        // Réponse envoyée une fois les candidats rassemblés.
                        for _ in 0..100 {
                            if let Some(d) = pc.local_description().await
                                && d.sdp.contains("a=candidate:")
                            {
                                return Some(d.sdp);
                            }
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                        None
                    });
                    let reply = match answer {
                        Some(sdp) => format!(
                            "HTTP/1.1 201 Created\r\nContent-Type: application/sdp\r\nLocation: /direct/whip/session\r\n\
                             Content-Length: {}\r\nConnection: close\r\n\r\n{sdp}",
                            sdp.len()
                        ),
                        None => "HTTP/1.1 500 Erreur\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    };
                    let _ = c.write_all(reply.as_bytes());
                } else {
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        });

        let dir = std::env::temp_dir().join(format!("obs-rs-whip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("basic.ini"),
            "[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=320\nOutputCY=180\nFPSCommon=30\n\n\
             [Output]\nMode=Simple\n\n[SimpleOutput]\nStreamEncoder=x264\nVBitrate=800\nABitrate=128\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("service.json"),
            format!(
                r#"{{"type":"whip_custom","settings":{{"server":"http://127.0.0.1:{port}/direct/whip","bearer_token":"jeton-essai"}}}}"#
            ),
        )
        .unwrap();
        let c = obs_config::Config::open(dir.join("basic.ini"), obs_config::OpenType::Existing).unwrap();
        let p = plan(&c, &dir, None, (30, 1)).unwrap();
        assert_eq!((p.target.protocol.as_str(), p.target.format), ("WHIP", "whip"));
        let (rate, channels) = (p.canvas.sample_rate, p.canvas.channels as usize);
        let s = Streaming::start_test(p, &bin).unwrap();
        let img = Arc::new(vec![90u8; 320 * 180 * 4]);
        let block = AUDIO_BLOCK as i64;
        let start = Instant::now();
        let (mut v, mut a) = (0i64, 0i64);
        while start.elapsed() < Duration::from_secs(6) {
            let el = start.elapsed().as_secs_f64();
            while v <= (el * 30.0) as i64 {
                s.send_video(img.clone(), v);
                v += 1;
            }
            while a + block <= (el * f64::from(rate)) as i64 {
                let tone: Vec<f32> = (a..a + block)
                    .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.3)
                    .collect();
                s.send_audio(vec![tone; channels], a);
                a += block;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let live = s.stats.was_live.load(Ordering::Acquire);
        let mut s = s;
        s.request_stop(|_, _| None, false);
        let t0 = Instant::now();
        while !s.finished() {
            assert!(t0.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
        let err = s.join();
        assert!(live, "pas de direct : {err:?}");
        std::thread::sleep(Duration::from_millis(300));
        let packets = seen.packets.lock().unwrap().clone();
        let asked = asked.lock().unwrap().clone();
        rt.block_on(async { pc.close().await.ok() });
        let _ = std::fs::remove_dir_all(&dir);
        assert!(err.is_none(), "{err:?}");
        let (head, offer) = asked.iter().find(|(h, _)| h.starts_with("POST ")).expect("offre WHIP");
        assert!(head.starts_with("POST /direct/whip HTTP/1.1\r\n"), "{head}");
        assert!(head.contains("Bearer jeton-essai") && head.to_ascii_lowercase().contains("application/sdp"), "{head}");
        assert!(offer.contains("H264") && offer.contains("opus"), "{offer}");
        assert!(seen.connected.load(Ordering::Acquire), "ICE et DTLS n'ont pas abouti : {packets:?}");
        let count = |m: &str| packets.get(m).copied().unwrap_or(0);
        assert!(count("video/h264") > 100 && count("audio/opus") > 100, "{packets:?}");
        // En-têtes répétés aux images clés (`repeat_headers`).
        assert!(count("sps") >= 1, "{packets:?}");
        // Une image tous les 1/30 s : 3000 pas de l'horloge à 90 kHz.
        let ts = seen.video_ts.lock().unwrap().clone();
        let steps: Vec<u32> = ts.windows(2).map(|w| w[1].wrapping_sub(w[0])).collect();
        assert!(steps.len() > 60 && steps.iter().filter(|&&d| d == 3000).count() * 10 > steps.len() * 9, "{steps:?}");
        assert!(asked.iter().any(|(h, _)| h.starts_with("DELETE /direct/whip/session")), "fin de session : {asked:?}");
    }
}
