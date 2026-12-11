//! Vidéo multipiste (« Enhanced Broadcasting » de Twitch), comme
//! `MultitrackVideoOutput.cpp` et `GoLiveAPI_*.cpp` : le service reçoit la
//! description de l'ordinateur et du canevas, répond par la liste des
//! qualités à encoder, et toutes partent dans une seule connexion (RTMP
//! étendu : une piste vidéo par qualité, plus la piste audio de la VOD).
//!
//! Rien ne part tant que la personne n'a pas coché la vidéo multipiste
//! dans Paramètres > Stream. La clé de stream est envoyée au service,
//! comme le fait OBS ; elle n'apparaît dans aucun journal.

use crate::encoders::Encoders;
use crate::outputs::{Canvas, video_encoder};
use obs_data::Data;
use obs_platform::encode::{AudioSpec, ColorSpace, VideoSpec};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// `MAX_OUTPUT_VIDEO_ENCODERS`.
pub const MAX_TRACKS: usize = 10;
/// Délai de la requête de configuration.
const TIMEOUT: Duration = Duration::from_secs(5);

/// `MultitrackVideoError`.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Message, puis « continuer sans la vidéo multipiste ? ».
    Warning(String),
    /// Message seul : la diffusion ne part pas.
    Critical(String),
}

/// Taille d'un canevas offert au service.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasInfo {
    /// Uuid du canevas en plus ; `None` : le principal.
    pub uuid: Option<String>,
    pub output: (u32, u32),
    pub base: (u32, u32),
}

/// Une qualité à encoder.
#[derive(Clone, Debug)]
pub struct Rendition {
    /// Encodeur d'OBS demandé par le service.
    pub id: String,
    pub spec: VideoSpec,
    /// `gpu_scale_type`.
    pub scale_type: i64,
    /// Une image rendue sur `divisor` est encodée.
    pub divisor: u32,
    /// Rang dans les canevas du plan.
    pub canvas: usize,
    pub encoder_priority: bool,
}

/// Ce que la vidéo multipiste ajoute à un plan de diffusion.
#[derive(Clone, Debug)]
pub struct Plan {
    pub name: String,
    pub renditions: Vec<Rendition>,
    pub canvases: Vec<CanvasInfo>,
    /// Avertissement du service à confirmer avant de partir.
    pub confirm: Option<String>,
    /// Copie du flux dans un fichier (`MultitrackVideoStreamDumpEnabled`).
    pub dump: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Meta {
    config_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Status {
    result: Value,
    html_en_us: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Endpoint {
    protocol: String,
    url_template: String,
    authentication: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
struct Fps {
    numerator: u32,
    denominator: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct VideoConfig {
    #[serde(rename = "type")]
    kind: String,
    width: u32,
    height: u32,
    framerate: Option<Fps>,
    gpu_scale_type: Option<String>,
    colorspace: Option<String>,
    range: Option<String>,
    format: Option<String>,
    settings: Value,
    canvas_index: usize,
}

#[derive(Clone, Debug, Deserialize)]
struct AudioConfig {
    #[serde(default)]
    channels: u32,
    #[serde(default)]
    settings: Value,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct AudioConfigs {
    live: Vec<AudioConfig>,
    vod: Option<Vec<AudioConfig>>,
}

/// Réponse du service (`GoLiveApi::Config`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    meta: Meta,
    status: Option<Status>,
    ingest_endpoints: Vec<Endpoint>,
    encoder_configurations: Vec<VideoConfig>,
    audio_configurations: AudioConfigs,
}

/// Ce que le service doit savoir du profil.
pub struct Preferences<'a> {
    pub key: &'a str,
    pub max_bitrate: Option<i64>,
    pub max_tracks: Option<i64>,
    pub vod: bool,
    pub canvases: &'a [CanvasInfo],
    pub fps: (u32, u32),
    pub sample_rate: u32,
    pub channels: u32,
    pub adapter: i64,
    /// `LowLatencyAudioBuffering`.
    pub low_latency: bool,
}

/// Requête envoyée au service (`constructGoLivePost`).
pub fn post_data(p: &Preferences, encoders: &Encoders, capabilities: Value) -> Value {
    let mut codecs = Vec::new();
    for e in encoders.video() {
        let c = match crate::encoders::codec_of(&e.id) {
            Some("h264") => "h264",
            Some("hevc") => "h265",
            Some("av1") => "av1",
            _ => continue,
        };
        if !codecs.contains(&c) {
            codecs.push(c);
        }
    }
    // `obs_reset_audio2` : la mémoire tampon en blocs de 1024 échantillons.
    let ticks = if p.low_latency { (20 * u64::from(p.sample_rate) / 1000).div_ceil(1024) } else { 45 };
    let buffering = ticks * 1024 * 1000 / u64::from(p.sample_rate.max(1));
    json!({
        "service": "IVS",
        "schema_version": "2025-01-25",
        "authentication": p.key,
        "client": {
            "name": "obs-studio",
            "version": crate::doc::libobs_version(),
            "supported_codecs": codecs,
        },
        "capabilities": capabilities,
        "preferences": {
            "maximum_aggregate_bitrate": p.max_bitrate,
            "maximum_video_tracks": p.max_tracks.map(|n| n.min(MAX_TRACKS as i64)),
            "vod_track_audio": p.vod,
            "composition_gpu_index": p.adapter,
            "audio_samples_per_sec": p.sample_rate,
            "audio_channels": p.channels,
            "audio_max_buffering_ms": buffering,
            "audio_fixed_buffering": p.low_latency,
            "canvases": p.canvases.iter().map(|c| json!({
                "width": c.output.0,
                "height": c.output.1,
                "canvas_width": c.base.0,
                "canvas_height": c.base.1,
                "framerate": { "numerator": p.fps.0, "denominator": p.fps.1 },
            })).collect::<Vec<_>>(),
        },
    })
}

/// Description de l'ordinateur (`system_info`).
pub fn capabilities() -> Value {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
    let s = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_frequency())
            .with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    let name = s.cpus().first().map(|c| c.brand().trim().to_owned()).filter(|n| !n.is_empty());
    let speed = s.cpus().first().map(|c| c.frequency()).filter(|&f| f > 0);
    let gpu: Vec<Value> = obs_platform::gpus::list()
        .into_iter()
        .map(|g| {
            json!({
                "model": g.model,
                "vendor_id": g.vendor_id,
                "device_id": g.device_id,
                "dedicated_video_memory": g.dedicated,
                "shared_system_memory": g.shared,
                "driver_version": g.driver,
            })
        })
        .collect();
    json!({
        "cpu": {
            "physical_cores": System::physical_core_count().unwrap_or(0),
            "logical_cores": s.cpus().len(),
            "speed": speed,
            "name": name,
        },
        "memory": { "total": s.total_memory(), "free": s.available_memory() },
        "gaming_features": gaming_features(),
        "system": system_version(),
        "gpu": gpu,
    })
}

/// `get_gaming_features_data`.
#[cfg(windows)]
fn gaming_features() -> Value {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let get = |root, key: &str, name: &str| -> Option<u32> {
        RegKey::predef(root).open_subkey(key).ok()?.get_value::<u32, _>(name).ok()
    };
    let dvr = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
    let bar = r"Software\Microsoft\GameBar";
    let on = |v: Option<u32>| v.map(|v| v != 0);
    json!({
        "game_bar_enabled": on(get(HKEY_CURRENT_USER, dvr, "AppCaptureEnabled")),
        "game_dvr_allowed": on(get(HKEY_CURRENT_USER, r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR")),
        "game_dvr_enabled": on(get(HKEY_CURRENT_USER, r"System\GameConfigStore", "GameDVR_Enabled")),
        "game_dvr_bg_recording": on(get(HKEY_CURRENT_USER, dvr, "HistoricalCaptureEnabled")),
        "game_mode_enabled": on(get(HKEY_CURRENT_USER, bar, "AutoGameModeEnabled")
            .or_else(|| get(HKEY_CURRENT_USER, bar, "AllowAutoGameMode"))),
        // Absent : désactivé ; 1 : désactivé.
        "hags_enabled": get(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode")
            .is_some_and(|v| v != 1),
    })
}

#[cfg(not(windows))]
fn gaming_features() -> Value {
    Value::Null
}

#[cfg(windows)]
fn system_version() -> Value {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let k = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok();
    let num = |n: &str| k.as_ref().and_then(|k| k.get_value::<u32, _>(n).ok()).unwrap_or(0);
    let text = |n: &str| k.as_ref().and_then(|k| k.get_value::<String, _>(n).ok());
    let build: i64 = text("CurrentBuildNumber").and_then(|b| b.parse().ok()).unwrap_or(0);
    let release = text(if build > 19041 { "DisplayVersion" } else { "ReleaseId" });
    json!({
        "version": format!("{}.{}", num("CurrentMajorVersionNumber"), num("CurrentMinorVersionNumber")),
        "name": "Windows",
        "build": build,
        "release": release.unwrap_or_else(|| "unavailable".into()),
        "revision": num("UBR").to_string(),
        "bits": 64,
        "arm": cfg!(target_arch = "aarch64"),
        "armEmulation": false,
    })
}

#[cfg(not(windows))]
fn system_version() -> Value {
    json!({
        "version": "", "name": std::env::consts::OS, "build": 0, "release": "", "revision": "",
        "bits": 64, "arm": cfg!(target_arch = "aarch64"), "armEmulation": false,
    })
}

/// `--config-url` sur la ligne de commande, sinon l'adresse du service
/// (`MultitrackVideoAutoConfigURL`).
pub fn config_url(service: &str) -> String {
    let args: Vec<String> = std::env::args().collect();
    args.windows(2).find(|w| w[0] == "--config-url").map_or_else(|| service.to_owned(), |w| w[1].clone())
}

/// `DownloadGoLiveConfig` : la configuration et l'éventuelle question.
pub fn fetch(url: &str, post: &Value, name: &str) -> Result<(Config, Option<String>), Error> {
    if url.is_empty() {
        return Err(Error::Critical("Aucune URL de configuration disponible pour le service actuel".into()));
    }
    let failed = |e: String| {
        Error::Warning(format!("Nous n'avons pas pu récupérer la configuration de {url}\n\nErreur HTTP: {e}"))
    };
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).build().into();
    let text = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(post.to_string())
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| failed(e.to_string()))?;
    let config: Config = serde_json::from_str(&text).map_err(|e| {
        log::warn!("Failed to parse go live config: {e}");
        Error::Warning(format!("Le démarrage du flux à l'aide de {name} a échoué."))
    })?;
    let confirm = check_status(&config)?;
    Ok((config, confirm))
}

/// Configuration de remplacement du service personnalisé.
pub fn custom(text: &str) -> Result<Config, Error> {
    serde_json::from_str(text).map_err(|e| {
        log::warn!("Failed to parse custom config: {e}");
        Error::Critical("Configuration personnalisée invalide".into())
    })
}

/// `HandleGoLiveApiErrors` : question à poser, ou arrêt.
fn check_status(c: &Config) -> Result<Option<String>, Error> {
    let Some(s) = &c.status else { return Ok(None) };
    let html = || {
        s.html_en_us
            .as_deref()
            .map(plain)
            .unwrap_or_else(|| "La demande de Stream en direct a renvoyé une erreur non spécifiée".into())
    };
    match s.result.as_str() {
        Some("success") => Ok(None),
        Some("warning") if c.encoder_configurations.is_empty() => Err(Error::Warning(html())),
        Some("warning") => Ok(Some(html())),
        Some("error") => Err(Error::Critical(html())),
        _ => Ok(Some(format!("Valeur d'état inconnue reçue '{}'", s.result))),
    }
}

/// Texte d'un message en HTML : balises retirées, liens gardés entre
/// parenthèses.
fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    let mut link: Option<String> = None;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('>') else { break };
        let tag = &rest[i + 1..i + end];
        let low = tag.to_ascii_lowercase();
        if low.starts_with("br") || low.starts_with("/p") || low.starts_with("/li") {
            out.push('\n');
        } else if low.starts_with("a ") {
            link = low
                .find("href=")
                .map(|h| tag[h + 5..].trim_start_matches(['"', '\'']))
                .map(|v| v.split(['"', '\'', ' ']).next().unwrap_or("").to_owned());
        } else if low.starts_with("/a")
            && let Some(l) = link.take()
        {
            out.push_str(&format!(" ({l})"));
        }
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    for (a, b) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        out = out.replace(a, b);
    }
    out.trim().to_owned()
}

/// Adresse et clé de la connexion (`create_service`). `server` : adresse
/// choisie dans les réglages (`None` : celle du service) ; `rtmps` :
/// protocole voulu quand le serveur est « auto ».
pub fn endpoint(c: &Config, server: Option<&str>, key: &str, rtmps: Option<bool>) -> Result<(String, String), Error> {
    let chosen = c.ingest_endpoints.iter().find(|e| {
        let p = e.protocol.to_ascii_uppercase();
        p.starts_with("RTMP") && rtmps.is_none_or(|want| want == (p == "RTMPS"))
    });
    let mut stream_key = key.to_owned();
    if let Some(a) = chosen.and_then(|e| e.authentication.as_deref()).filter(|a| !a.is_empty()) {
        stream_key = a.to_owned();
    }
    let template = match server {
        Some("") => return Err(Error::Warning("URL RTMP personnalisée non spécifiée".into())),
        Some(s) => s,
        None => chosen
            .map(|e| e.url_template.as_str())
            .filter(|u| !u.is_empty())
            .ok_or_else(|| Error::Warning("La configuration ne contient pas l'URL RTMP(S) cible du flux".into()))?,
    };
    let url = template.split("/{stream_key}").next().unwrap_or(template);
    // Paramètres : ceux de l'adresse, ceux de la clé (test de bande
    // passante), puis l'identifiant de la configuration.
    let query = |s: &str| s.split_once('?').map(|(_, q)| q.to_owned()).filter(|q| !q.is_empty());
    let mut q: Vec<String> = [query(template), query(key)].into_iter().flatten().collect();
    if !c.meta.config_id.is_empty() {
        q.push(format!("clientConfigId={}", crate::overlay_themes::encode(&c.meta.config_id)));
    }
    let mut full = stream_key.split('?').next().unwrap_or("").to_owned();
    if !q.is_empty() {
        full.push('?');
        full.push_str(&q.join("&"));
    }
    Ok((url.to_owned(), full))
}

/// Qualités à encoder (`create_video_encoders`).
pub fn renditions(
    c: &Config,
    canvas: &Canvas,
    canvases: usize,
    encoders: &Encoders,
    caps: &crate::encoder_props::NvCaps,
) -> Result<Vec<Rendition>, Error> {
    if c.encoder_configurations.is_empty() {
        return Err(missing());
    }
    if c.encoder_configurations.len() > MAX_TRACKS {
        return Err(invalid());
    }
    c.encoder_configurations
        .iter()
        .enumerate()
        .map(|(i, v)| {
            if v.canvas_index >= canvases {
                log::error!("MultitrackVideoOutput: Invalid canvas index: {}", v.canvas_index);
                return Err(invalid());
            }
            if !encoders.available(&v.kind) {
                log::error!("Encoder type '{}' not available", v.kind);
                return Err(Error::Warning(format!(
                    "NVENC indisponible.\n\nÉchec de la recherche du type d'encodeur « {} »",
                    v.kind
                )));
            }
            let divisor = v.framerate.map_or(1, |f| divisor(canvas.fps, f));
            let fps = (canvas.fps.0, canvas.fps.1 * divisor);
            let mut d = settings(&v.settings);
            d.set_bool("disable_scenecut", true);
            crate::encoder_props::defaults(&v.kind, caps, &mut d);
            let (codec, options) = video_encoder(&v.kind, &d, fps).map_err(|e| {
                log::error!("Failed to create video encoder {i}: {e}");
                Error::Warning(format!(
                    "Échec de la création de l'encodeur vidéo « multitrack video video encoder {i} » (type : « {} »)",
                    v.kind
                ))
            })?;
            let (w, h) = (v.width & !1, v.height & !1);
            if w == 0 || h == 0 {
                return Err(invalid());
            }
            Ok(Rendition {
                id: v.kind.clone(),
                spec: VideoSpec {
                    codec,
                    width: w,
                    height: h,
                    fps,
                    options,
                    color: match v.colorspace.as_deref() {
                        Some("VIDEO_CS_601") => ColorSpace::Bt601,
                        Some("VIDEO_CS_SRGB") => ColorSpace::Srgb,
                        _ => ColorSpace::Bt709,
                    },
                    full_range: v.range.as_deref() == Some("VIDEO_RANGE_FULL"),
                    pix_fmt: match v.format.as_deref() {
                        Some("VIDEO_FORMAT_I444") => "yuv444p",
                        Some("VIDEO_FORMAT_P010" | "VIDEO_FORMAT_I010") => "yuv420p10le",
                        _ => "yuv420p",
                    }
                    .to_owned(),
                },
                scale_type: match v.gpu_scale_type.as_deref() {
                    Some("OBS_SCALE_POINT") => 1,
                    Some("OBS_SCALE_BILINEAR") => 3,
                    Some("OBS_SCALE_LANCZOS") => 4,
                    Some("OBS_SCALE_AREA") => 5,
                    _ => 2,
                },
                divisor,
                canvas: v.canvas_index,
                encoder_priority: crate::streaming::sets_priority(&v.kind),
            })
        })
        .collect()
}

fn missing() -> Error {
    Error::Warning("La configuration du Stream en direct n'incluait pas les configurations d'encodeur".into())
}

fn invalid() -> Error {
    Error::Warning("La configuration du Stream en direct incluait une configuration d'encodeur invalide".into())
}

/// `closest_divisor`.
fn divisor(fps: (u32, u32), want: Fps) -> u32 {
    if want.numerator == 0 || want.denominator == 0 {
        return 1;
    }
    let target = u64::from(want.numerator) * u64::from(fps.1);
    let source = u64::from(fps.0) * u64::from(want.denominator);
    ((source / target) as u32).max(1)
}

/// Réglages d'un encodeur (objet JSON, sinon aucun).
fn settings(v: &Value) -> Data {
    if v.is_object() { Data::from_json(&v.to_string()).unwrap_or_default() } else { Data::new() }
}

/// Nom d'une disposition (`speaker_layout_to_string`).
fn layout(channels: u32) -> &'static str {
    match channels {
        1 => "Mono",
        3 => "2.1",
        4 => "4.0",
        5 => "4.1",
        6 => "5.1",
        8 => "7.1",
        _ => "Stéréo",
    }
}

/// Pistes audio (`create_audio_encoders`) et leur piste du mixeur : celles
/// du direct, puis celles de la VOD. `codec` : encodeur d'avcodec.
pub fn audio(
    c: &Config,
    name: &str,
    codec: &str,
    canvas: &Canvas,
    main: usize,
    vod: Option<usize>,
) -> Result<Vec<(AudioSpec, usize)>, Error> {
    let empty = Vec::new();
    let vods = c.audio_configurations.vod.as_ref().unwrap_or(&empty);
    let mut out = Vec::new();
    let mut wanted: Vec<u32> = Vec::new();
    for (list, mix) in [(&c.audio_configurations.live, Some(main)), (vods, vod)] {
        let Some(mix) = mix else { continue };
        if list.is_empty() {
            return Err(missing());
        }
        for a in list {
            let known = matches!(a.channels, 1..=6 | 8);
            if known && a.channels < canvas.channels && !wanted.contains(&a.channels) {
                wanted.push(a.channels);
            }
            let bitrate = settings(&a.settings).get_int("bitrate");
            out.push((
                AudioSpec {
                    codec: codec.to_owned(),
                    sample_rate: canvas.sample_rate,
                    channels: canvas.channels,
                    // `aac_defaults` : 128 kb/s.
                    bitrate: if bitrate > 0 { bitrate as u32 } else { 128 },
                    title: String::new(),
                    options: Vec::new(),
                },
                mix,
            ));
        }
    }
    // `handle_speaker_layout_issues`.
    if let Some(first) = wanted.first() {
        let more = if wanted.len() == 1 {
            format!("[Audio → Général → Canaux] doit être défini sur « {} »", layout(*first))
        } else {
            format!("{name} nécessite plusieurs paramètres différents pour [Audio → Général → Canaux]")
        };
        return Err(Error::Critical(format!(
            "{name} n'est pas compatible avec [Audio → Général → Canaux] réglé sur « {} », « {more} »",
            layout(canvas.channels)
        )));
    }
    Ok(out)
}

/// Débits d'une configuration, vidéo puis audio du direct puis de la VOD
/// (assistant de configuration).
/// Adresses RTMP de la configuration, sans la clé (assistant).
pub fn addresses(c: &Config) -> Vec<String> {
    c.ingest_endpoints
        .iter()
        .filter(|e| e.protocol.to_ascii_uppercase().starts_with("RTMP"))
        .map(|e| e.url_template.split("/{stream_key}").next().unwrap_or_default().to_owned())
        .collect()
}

pub fn bitrates(c: &Config) -> (i64, i64, i64) {
    let sum = |it: &mut dyn Iterator<Item = &Value>| {
        it.map(|s| s.get("bitrate").and_then(Value::as_i64).unwrap_or(0)).sum::<i64>()
    };
    (
        sum(&mut c.encoder_configurations.iter().map(|e| &e.settings)),
        sum(&mut c.audio_configurations.live.iter().map(|a| &a.settings)),
        sum(&mut c.audio_configurations.vod.iter().flatten().map(|a| &a.settings)),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Réponse d'un service d'essai : trois qualités.
    pub(crate) fn sample(url: &str) -> Value {
        json!({
            "meta": { "service": "IVS", "schema_version": "2025-01-25", "config_id": "essai-1" },
            "status": { "result": "success" },
            "ingest_endpoints": [
                { "protocol": "RTMP", "url_template": format!("{url}/{{stream_key}}") },
                { "protocol": "RTMPS", "url_template": "rtmps://127.0.0.1:1/app/{stream_key}" }
            ],
            "encoder_configurations": [
                { "type": "obs_x264", "width": 320, "height": 180, "framerate": { "numerator": 30, "denominator": 1 },
                  "gpu_scale_type": "OBS_SCALE_BICUBIC", "canvas_index": 0,
                  "settings": { "rate_control": "CBR", "bitrate": 500, "keyint_sec": 1, "preset": "ultrafast",
                                "bf": 2 } },
                { "type": "obs_x264", "width": 160, "height": 90, "framerate": { "numerator": 30, "denominator": 1 },
                  "settings": { "rate_control": "CBR", "bitrate": 200, "keyint_sec": 1, "preset": "ultrafast",
                                "bf": 0 } },
                { "type": "obs_x264", "width": 96, "height": 54, "framerate": { "numerator": 15, "denominator": 1 },
                  "settings": { "rate_control": "CBR", "bitrate": 100, "keyint_sec": 1, "preset": "ultrafast",
                                "bf": 0 } }
            ],
            "audio_configurations": {
                "live": [{ "codec": "aac", "track_id": 0, "channels": 2, "settings": { "bitrate": 96 } }],
                "vod": [{ "codec": "aac", "track_id": 1, "channels": 2, "settings": { "bitrate": 64 } }]
            }
        })
    }

    /// Service d'essai local : rend `answer` à chaque `POST` et donne les
    /// corps reçus.
    pub(crate) fn fake_service(answer: Value) -> (String, std::sync::mpsc::Receiver<Value>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/config", l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                let body = loop {
                    let Ok(n) = s.read(&mut buf) else { break None };
                    req.extend_from_slice(&buf[..n]);
                    if let Some(h) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&req[..h]).to_ascii_lowercase();
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if req.len() >= h + 4 + len {
                            break Some(req[h + 4..h + 4 + len].to_vec());
                        }
                    }
                    if n == 0 {
                        break None;
                    }
                };
                let text = answer.to_string();
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: \
                     close\r\n\r\n{text}",
                    text.len()
                );
                if let Some(v) = body.and_then(|b| serde_json::from_slice(&b).ok())
                    && tx.send(v).is_err()
                {
                    return;
                }
            }
        });
        (url, rx)
    }

    fn config(v: Value) -> Config {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn adresse_et_cle() {
        let c = config(sample("rtmp://serveur/app"));
        assert_eq!(
            endpoint(&c, None, "cle?bandwidthtest=true", Some(false)).unwrap(),
            ("rtmp://serveur/app".into(), "cle?bandwidthtest=true&clientConfigId=essai-1".into())
        );
        assert_eq!(endpoint(&c, None, "cle", Some(true)).unwrap().0, "rtmps://127.0.0.1:1/app");
        // Serveur choisi dans les réglages.
        assert_eq!(endpoint(&c, Some("rtmp://autre/app"), "cle", None).unwrap().0, "rtmp://autre/app");
        assert!(matches!(endpoint(&c, Some(""), "cle", None), Err(Error::Warning(_))));
        // Clé donnée par le service.
        let mut v = sample("rtmp://serveur/app");
        v["ingest_endpoints"][0]["authentication"] = json!("autre");
        v["meta"]["config_id"] = json!("");
        assert_eq!(endpoint(&config(v), None, "cle", Some(false)).unwrap().1, "autre");
        assert!(matches!(endpoint(&Config::default(), None, "cle", None), Err(Error::Warning(_))));
    }

    #[test]
    fn etats_du_service() {
        let with = |s: Value| {
            let mut v = sample("rtmp://s/app");
            v["status"] = s;
            check_status(&config(v))
        };
        assert_eq!(with(Value::Null), Ok(None));
        assert_eq!(with(json!({"result": "success"})), Ok(None));
        let html = "<p>Pilote trop ancien.</p><a href=\"https://exemple.test/aide\">Aide</a> &amp; suite";
        let text = "Pilote trop ancien.\nAide (https://exemple.test/aide) & suite";
        assert_eq!(with(json!({"result": "warning", "html_en_us": html})), Ok(Some(text.into())));
        assert_eq!(with(json!({"result": "error", "html_en_us": html})), Err(Error::Critical(text.into())));
        assert!(with(json!({"result": "autre"})).unwrap().unwrap().contains("\"autre\""));
    }

    #[test]
    fn images_par_seconde() {
        let f = |n, d| Fps { numerator: n, denominator: d };
        assert_eq!(divisor((60, 1), f(60, 1)), 1);
        assert_eq!(divisor((60, 1), f(30, 1)), 2);
        assert_eq!(divisor((60000, 1001), f(30, 1)), 1);
        assert_eq!(divisor((60000, 1001), f(30000, 1001)), 2);
        assert_eq!(divisor((30, 1), f(60, 1)), 1);
        assert_eq!(divisor((30, 1), f(0, 1)), 1);
    }

    #[test]
    fn requete_au_service() {
        let canvases = [CanvasInfo { uuid: None, output: (1280, 720), base: (1920, 1080) }];
        let p = Preferences {
            key: "cle",
            max_bitrate: None,
            max_tracks: Some(40),
            vod: true,
            canvases: &canvases,
            fps: (60, 1),
            sample_rate: 48000,
            channels: 2,
            adapter: 0,
            low_latency: false,
        };
        let v = post_data(&p, &Encoders::fallback(), json!({}));
        assert_eq!(v["authentication"], "cle");
        assert_eq!(v["client"]["supported_codecs"], json!(["h264"]));
        let pref = &v["preferences"];
        assert_eq!(pref["maximum_video_tracks"], 10);
        assert_eq!(pref["maximum_aggregate_bitrate"], Value::Null);
        assert_eq!(pref["audio_max_buffering_ms"], 960);
        assert_eq!(pref["canvases"][0]["canvas_width"], 1920);
        assert_eq!(pref["canvases"][0]["framerate"]["numerator"], 60);
    }

    #[test]
    fn description_de_l_ordinateur() {
        let v = capabilities();
        assert!(v["memory"]["total"].as_u64().unwrap() > 0);
        assert!(v["cpu"]["logical_cores"].as_u64().unwrap() > 0);
        assert!(v["gpu"].is_array());
        #[cfg(windows)]
        assert!(v["system"]["build"].as_i64().unwrap() > 0 && v["gaming_features"].is_object());
    }

    #[test]
    fn debit_total() {
        assert_eq!(bitrates(&config(sample("rtmp://s/app"))), (800, 96, 64));
    }
}
