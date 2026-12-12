//! Enregistrement : réglages du profil traduits comme le fait OBS
//! (`SimpleOutput`, `AdvancedOutput`, encodeurs d'`obs-x264`, `obs-nvenc`,
//! `texture-amf`, `obs-ffmpeg-av1`), puis écrits par le FFmpeg d'OBS
//! (`obs_platform::encode`).
//!
//! L'image du programme est rendue à la taille de sortie à chaque échéance
//! de la fréquence d'images, relue sans attendre le GPU et envoyée au fil
//! d'écriture ; une échéance manquée répète l'image précédente (images
//! « perdues à cause du rendu »). Le son vient du bus des sources
//! ([`crate::mixbus`]), retiré avec 200 ms de marge par un fil à part.

use crate::encoder_props::NvCaps;
use crate::mixbus::AUDIO_BLOCK;
use obs_data::Data;
use obs_platform::encode::{AudioSpec, ColorSpace, Spec, VideoSpec, Writer};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Options « clé=valeur » séparées par des espaces (`obs_parse_options`,
/// `av_dict_parse_string`) ; les mots sans « = » sont ignorés.
pub fn parse_options(s: &str) -> Vec<(String, String)> {
    s.split_whitespace()
        .filter_map(|w| w.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

fn opt(k: &str, v: impl ToString) -> (String, String) {
    (k.to_owned(), v.to_string())
}

/// Intervalle d'images clés en images (`keyint_sec` × i/s).
fn keyint(s: &Data, fps: (u32, u32)) -> i64 {
    s.get_int("keyint_sec") * i64::from(fps.0) / i64::from(fps.1.max(1))
}

/// Encodeur d'avcodec et ses réglages pour un encodeur vidéo d'OBS et ses
/// réglages effectifs (défauts compris).
pub fn video_encoder(id: &str, s: &Data, fps: (u32, u32)) -> Result<(String, Vec<(String, String)>), String> {
    let mut o = Vec::new();
    let rc = s.get_string("rate_control").to_ascii_uppercase();
    let bitrate = s.get_int("bitrate");
    match id {
        // `obs-x264` : `update_params`, `override_base_params`.
        "obs_x264" => {
            let mut preset = s.get_string("preset").to_owned();
            let mut profile = s.get_string("profile").to_owned();
            let mut tune = s.get_string("tune").to_owned();
            let mut params = Vec::new();
            for (k, v) in parse_options(s.get_string("x264opts")) {
                match k.to_ascii_lowercase().as_str() {
                    "preset" => preset = v,
                    "profile" => profile = v,
                    "tune" => tune = v,
                    _ => params.push(format!("{k}={v}")),
                }
            }
            let crf = s.get_int("crf");
            let mut buffer = s.get_int("buffer_size");
            if !s.get_bool("use_bufsize") {
                buffer = bitrate;
            }
            for (k, v) in [("preset", &preset), ("profile", &profile), ("tune", &tune)] {
                if !v.is_empty() {
                    o.push(opt(k, v));
                }
            }
            let k = keyint(s, fps);
            if k > 0 {
                o.push(opt("g", k));
            }
            if s.has_user_value("bf") {
                o.push(opt("bf", s.get_int("bf")));
            }
            match rc.as_str() {
                "CRF" => o.push(opt("crf", crf)),
                "VBR" => {
                    o.push(opt("crf", crf));
                    o.push(opt("maxrate", bitrate * 1000));
                    o.push(opt("bufsize", buffer * 1000));
                }
                // CBR et ABR : débit moyen, plafond égal ; CBR avec bourrage.
                _ => {
                    o.push(opt("b", bitrate * 1000));
                    o.push(opt("maxrate", bitrate * 1000));
                    o.push(opt("bufsize", buffer * 1000));
                    if rc != "ABR" {
                        params.insert(0, "filler=1".into());
                    }
                }
            }
            if !params.is_empty() {
                o.push(opt("x264-params", params.join(":")));
            }
            Ok(("libx264".into(), o))
        }
        // `obs-nvenc` : `init_encoder_base`.
        "obs_nvenc_h264_tex"
        | "obs_nvenc_hevc_tex"
        | "obs_nvenc_av1_tex"
        | "obs_nvenc_h264_soft"
        | "obs_nvenc_hevc_soft"
        | "obs_nvenc_av1_soft"
        | "jim_nvenc"
        | "jim_hevc_nvenc"
        | "jim_av1_nvenc"
        | "ffmpeg_nvenc"
        | "ffmpeg_hevc_nvenc" => {
            let codec = if id.contains("hevc") {
                "hevc_nvenc"
            } else if id.contains("av1") {
                "av1_nvenc"
            } else {
                "h264_nvenc"
            };
            let preset = s.get_string(if id.starts_with("ffmpeg_") { "preset2" } else { "preset" });
            if preset.starts_with('p') {
                o.push(opt("preset", preset));
            }
            let lossless = s.get_string("rate_control") == "lossless";
            let tune = if lossless { "lossless" } else { s.get_string("tune") };
            if !tune.is_empty() {
                o.push(opt("tune", tune));
            }
            let multipass = if lossless { "disabled" } else { s.get_string("multipass") };
            if !multipass.is_empty() {
                o.push(opt("multipass", multipass));
            }
            let profile = s.get_string("profile");
            if !profile.is_empty() {
                // `av1_nvenc` de FFmpeg 8 n'a pas de nom pour ses profils :
                // le numéro d'`AV_PROFILE_AV1_*` (celui d'obs-nvenc).
                let profile = match (codec, profile) {
                    ("av1_nvenc", "main") => "0",
                    ("av1_nvenc", "high") => "1",
                    (_, p) => p,
                };
                o.push(opt("profile", profile));
            }
            // Reconnexion : une image clé demandée est une vraie reprise.
            o.push(opt("forced-idr", 1));
            let k = keyint(s, fps);
            o.push(opt("g", if k > 0 { k } else { 250 }));
            o.push(opt("bf", s.get_int("bf")));
            if s.get_bool("adaptive_quantization") && !lossless {
                o.push(opt("spatial-aq", 1));
                o.push(opt("aq-strength", 8));
            }
            if s.get_bool("lookahead") {
                o.push(opt("rc-lookahead", 8));
            }
            if s.get_bool("disable_scenecut") {
                o.push(opt("no-scenecut", 1));
            }
            let max = s.get_int("max_bitrate");
            match rc.as_str() {
                "CQP" | "LOSSLESS" => {
                    let qp = if lossless { 0 } else { s.get_int("cqp") };
                    o.push(opt("rc", "constqp"));
                    o.push(opt("qp", if codec == "av1_nvenc" { qp * 4 } else { qp }));
                }
                "VBR" => {
                    o.push(opt("rc", "vbr"));
                    o.push(opt("b", bitrate * 1000));
                    o.push(opt("maxrate", max * 1000));
                    o.push(opt("bufsize", bitrate * 1000));
                }
                "CQVBR" => {
                    o.push(opt("rc", "vbr"));
                    o.push(opt("cq", s.get_int("target_quality")));
                    o.push(opt("b", 0));
                    o.push(opt("maxrate", max * 1000));
                }
                _ => {
                    o.push(opt("rc", "cbr"));
                    o.push(opt("b", bitrate * 1000));
                    o.push(opt("maxrate", bitrate * 1000));
                    o.push(opt("bufsize", bitrate * 1000));
                }
            }
            Ok((codec.into(), o))
        }
        // `texture-amf.cpp` : contrôle du débit et préréglage.
        "h264_texture_amf" | "h265_texture_amf" | "av1_texture_amf" | "h264_fallback_amf" | "h265_fallback_amf"
        | "av1_fallback_amf" => {
            let codec = if id.starts_with("h265") {
                "hevc_amf"
            } else if id.starts_with("av1") {
                "av1_amf"
            } else {
                "h264_amf"
            };
            let quality = match s.get_string("preset") {
                "highQuality" if codec == "av1_amf" => "high_quality",
                "highQuality" | "quality" => "quality",
                "speed" => "speed",
                _ => "balanced",
            };
            o.push(opt("quality", quality));
            if codec == "h264_amf" && !s.get_string("profile").is_empty() {
                o.push(opt("profile", s.get_string("profile")));
            }
            let k = keyint(s, fps);
            o.push(opt("g", if k > 0 { k } else { 250 }));
            if codec != "hevc_amf" && s.has_user_value("bf") || codec == "h264_amf" {
                o.push(opt("bf", s.get_int("bf")));
            }
            let cqp = s.get_int("cqp");
            match rc.as_str() {
                "CQP" => {
                    o.push(opt("rc", "cqp"));
                    o.push(opt("qp_i", cqp));
                    o.push(opt("qp_p", cqp));
                    if codec != "hevc_amf" {
                        o.push(opt("qp_b", cqp));
                    }
                }
                other => {
                    let mode = match other {
                        "VBR" => "vbr_peak",
                        "VBR_LAT" => "vbr_latency",
                        "QVBR" => "qvbr",
                        "HQVBR" => "hqvbr",
                        "HQCBR" => "hqcbr",
                        _ => "cbr",
                    };
                    o.push(opt("rc", mode));
                    if mode == "qvbr" {
                        o.push(opt("qvbr_quality_level", cqp));
                    }
                    o.push(opt("b", bitrate * 1000));
                    o.push(opt("maxrate", bitrate * 1000));
                }
            }
            Ok((codec.into(), o))
        }
        // `obs-ffmpeg-av1.c`.
        "ffmpeg_svt_av1" | "ffmpeg_aom_av1" => {
            let svt = id == "ffmpeg_svt_av1";
            let k = keyint(s, fps);
            if k > 0 {
                o.push(opt("g", k));
            }
            o.push(opt(if svt { "preset" } else { "cpu-used" }, s.get_int("preset")));
            match rc.as_str() {
                "CQP" => {
                    o.push(opt("crf", s.get_int("cqp")));
                    if !svt {
                        o.push(opt("b", 0));
                    }
                }
                "VBR" => o.push(opt("b", bitrate * 1000)),
                _ => {
                    o.push(opt("b", bitrate * 1000));
                    o.push(opt("maxrate", bitrate * 1000));
                    if !svt {
                        o.push(opt("minrate", bitrate * 1000));
                    }
                    o.push(opt("bufsize", bitrate * 1000));
                }
            }
            Ok((if svt { "libsvtav1" } else { "libaom-av1" }.into(), o))
        }
        i if i.starts_with("obs_qsv11") => {
            Err("Intel Quick Sync n'est pas dans le FFmpeg livré avec OBS : choisissez un autre encodeur".into())
        }
        other => Err(format!("encodeur « {other} » pas encore pris en charge")),
    }
}

/// Encodeur audio d'avcodec d'un encodeur d'OBS.
pub fn audio_encoder(id: &str) -> Result<&'static str, String> {
    Ok(match id {
        "ffmpeg_aac" | "CoreAudio_AAC" | "mf_aac" | "libfdk_aac" | "aac" | "" => "aac",
        "ffmpeg_opus" | "opus" => "libopus",
        "ffmpeg_pcm_s16le" => "pcm_s16le",
        "ffmpeg_pcm_s24le" => "pcm_s24le",
        "ffmpeg_pcm_f32le" => "pcm_f32le",
        "ffmpeg_alac" => "alac",
        "ffmpeg_flac" => "flac",
        other => return Err(format!("encodeur audio « {other} » pas encore pris en charge")),
    })
}

/// Vidéo et audio du profil (`[Video]`, `[Audio]`).
#[derive(Clone, Debug)]
pub struct Canvas {
    pub base: (u32, u32),
    pub output: (u32, u32),
    pub fps: (u32, u32),
    /// `enum obs_scale_type` de `ScaleType`.
    pub scale_type: i64,
    pub color: ColorSpace,
    pub full_range: bool,
    pub pix_fmt: &'static str,
    /// `ColorFormat` tel qu'écrit (`%VF`).
    pub format: String,
    pub sample_rate: u32,
    pub channels: u32,
}

/// Lignes de la conversion en NV12 par le GPU pour un flux dont
/// l'encodeur est en 4:2:0 8 bits (`NV12`, `I420`) ; `None` : l'image est
/// relue en RGBA et convertie par swscale (4:4:4, 10 bits, alpha).
/// `gpu` : l'encodeur prend ses images sur le GPU ([`Img::Gpu`]).
pub fn nv12_rows(v: Option<&VideoSpec>, gpu: bool) -> Option<crate::video::Yuv> {
    let v = v?;
    matches!(v.pix_fmt.as_str(), "yuv420p" | "nv12")
        .then(|| crate::video::Yuv { rows: crate::vcam::yuv_rows(v.color, v.full_range), gpu })
}

/// `enum obs_scale_type` d'un nom de `ScaleType`.
pub fn scale_type(name: &str) -> i64 {
    match name {
        "point" => 1,
        "bilinear" => 3,
        "lanczos" => 4,
        "area" => 5,
        _ => 2,
    }
}

impl Canvas {
    pub fn load(c: &obs_config::Config, fps: (u32, u32)) -> Result<Self, String> {
        let int = |s: &str, k: &str, d: i64| if c.get_string(s, k).is_some() { c.get_int(s, k) } else { d };
        let st = |s: &str, k: &str, d: &str| c.get_string(s, k).filter(|v| !v.is_empty()).unwrap_or(d).to_owned();
        let base = (int("Video", "BaseCX", 1920) as u32, int("Video", "BaseCY", 1080) as u32);
        let mut output = (int("Video", "OutputCX", 0) as u32, int("Video", "OutputCY", 0) as u32);
        if output.0 == 0 || output.1 == 0 {
            output = base;
        }
        let format = st("Video", "ColorFormat", "NV12");
        let pix_fmt = match format.as_str() {
            "NV12" | "I420" => "yuv420p",
            "I444" => "yuv444p",
            "P010" | "I010" => "yuv420p10le",
            other => return Err(format!("format des couleurs {other} pas encore pris en charge")),
        };
        let color = match st("Video", "ColorSpace", "709").as_str() {
            "601" => ColorSpace::Bt601,
            "sRGB" => ColorSpace::Srgb,
            "709" => ColorSpace::Bt709,
            other => return Err(format!("espace colorimétrique {other} (HDR) pas encore pris en charge")),
        };
        let channels = match st("Audio", "ChannelSetup", "Stereo").as_str() {
            "Mono" => 1,
            "2.1" => 3,
            "4.0" => 4,
            "4.1" => 5,
            "5.1" => 6,
            "7.1" => 8,
            _ => 2,
        };
        Ok(Self {
            base,
            output,
            fps,
            scale_type: scale_type(&st("Video", "ScaleType", "bicubic")),
            color,
            full_range: st("Video", "ColorRange", "Partial") == "Full",
            pix_fmt,
            format,
            sample_rate: int("Audio", "SampleRate", 48000) as u32,
            channels,
        })
    }

    pub(crate) fn names(&self) -> crate::rec_names::NameInfo {
        crate::rec_names::NameInfo { fps: self.fps, base: self.base, output: self.output, format: self.format.clone() }
    }
}

/// Découpage automatique (`RecSplitFile`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    Time(Duration),
    Size(u64),
    Manual,
    /// Durée et taille à la fois (« Source Record »).
    Auto {
        time: Option<Duration>,
        size: Option<u64>,
    },
}

/// Ce qu'un enregistrement va écrire.
#[derive(Clone, Debug)]
pub struct RecPlan {
    pub spec: Spec,
    /// Taille encodée (mise à l'échelle comprise).
    pub size: (u32, u32),
    /// `enum obs_scale_type` de la mise à l'échelle.
    pub scale_type: i64,
    /// Piste du bus de chaque flux audio.
    pub mixes: Vec<usize>,
    /// Pause permise (`UpdateIsRecordingPausable`).
    pub pausable: bool,
    /// Conversion en MP4 à la fin (`AutoRemux`).
    pub remux: Option<String>,
    pub split: Option<Split>,
    /// Pour renommer les morceaux découpés : dossier, conteneur, sans
    /// espaces, écrasement, format du nom.
    pub naming: Option<(String, String, bool, bool, String)>,
    /// MP4 / MOV hybride : écrit en fragments (lisible après un arrêt
    /// brutal), réécrit en fichier ordinaire à sa fermeture.
    pub hybrid: bool,
    pub canvas: Canvas,
}

/// Réglages d'encodeur effectifs : ceux du profil sur les défauts.
pub(crate) fn effective(id: &str, file: Option<&Path>, caps: &NvCaps) -> Data {
    let mut d = file.and_then(|p| Data::from_json_file_safe(p, Some("bak")).ok()).unwrap_or_default();
    crate::encoder_props::defaults(id, caps, &mut d);
    d
}

/// `SimpleOutput::CalcCRF`.
pub fn calc_crf(crf: i64, output: (u32, u32), low_cpu: bool) -> i64 {
    let crf = if low_cpu { crf - 2 } else { crf };
    let (cx, cy) = (f64::from(output.0), f64::from(output.1));
    let cross = (cx * cx + cy * cy).sqrt();
    let reduction = (1.0 - cross.min(2000.0) / 2000.0) * 10.0;
    crf - reduction as i64
}

pub(crate) fn res_of(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x')?;
    let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Conteneur d'avformat et réglages du multiplexeur pour un format
/// d'OBS (`RecFormat2`) : MP4 et MOV « hybrides » ou fragmentés sont
/// écrits en fragments (`movflags`), lisibles même après un arrêt brutal.
pub(crate) fn container(format: &str, mux: &str) -> (Option<String>, String) {
    let frag = matches!(format, "fragmented_mp4" | "fragmented_mov" | "hybrid_mp4" | "hybrid_mov");
    let name = match format {
        "mkv" => Some("matroska"),
        "fragmented_mp4" | "hybrid_mp4" | "mp4" => Some("mp4"),
        "fragmented_mov" | "hybrid_mov" | "mov" => Some("mov"),
        "flv" => Some("flv"),
        "mpegts" => Some("mpegts"),
        "hls" => Some("hls"),
        "avi" => Some("avi"),
        _ => None,
    };
    let mux = if frag && !mux.contains("movflags") {
        format!("movflags=frag_keyframe+empty_moov+delay_moov {mux}").trim().to_owned()
    } else {
        mux.to_owned()
    };
    (name.map(str::to_owned), mux)
}

/// Prépare l'enregistrement du profil `profile_dir` (`basic.ini`).
pub fn plan(
    c: &obs_config::Config,
    profile_dir: &Path,
    obs_dir: Option<&Path>,
    fps: (u32, u32),
) -> Result<RecPlan, String> {
    use crate::settings_output::{OutputForm, fit_bitrate, simple_encoder_id};
    let canvas = Canvas::load(c, fps)?;
    let encoders = crate::encoders::Encoders::load(obs_dir);
    let form = OutputForm::load(c, profile_dir, encoders, canvas.base, canvas.output, false);
    let v = &form.now;
    let caps = crate::encoder_props::nvenc_caps().unwrap_or_default();
    // `GetFormatString(filenameFormat, nullptr, nullptr)`.
    let filename = crate::rec_names::format_string(
        c.get_string("Output", "FilenameFormatting").unwrap_or("%CCYY-%MM-%DD %hh-%mm-%ss"),
        "",
        "",
    );
    let overwrite = c.get_string("Output", "OverwriteIfExists").is_some() && c.get_bool("Output", "OverwriteIfExists");
    let auto_remux = c.get_string("Video", "AutoRemux").is_none() || c.get_bool("Video", "AutoRemux");
    let surround = canvas.channels > 2;
    let aac_for = |enc: &str, kbps: i64| -> Result<AudioSpec, String> {
        Ok(AudioSpec {
            codec: audio_encoder(enc)?.to_owned(),
            sample_rate: canvas.sample_rate,
            channels: canvas.channels,
            bitrate: kbps as u32,
            title: String::new(),
            options: Vec::new(),
        })
    };
    let bits = |mask: i64| (0..6usize).filter(move |i| mask & (1 << i) != 0);

    let mut size = canvas.output;
    let mut rescale_type = canvas.scale_type;
    let mut split = None;
    let mut pausable = true;
    let mut remux_ok = true;
    let (path, no_space, format, mux, video, audio, mixes);
    if !v.advanced {
        let s = &v.simple;
        path = s.path.clone();
        no_space = s.no_space;
        match s.quality.as_str() {
            "Stream" => {
                pausable = false;
                let id = simple_encoder_id(&s.stream_enc, &form.encoders);
                let mut d = Data::new();
                crate::encoder_props::defaults(id, &caps, &mut d);
                let (key, preset) = match s.stream_enc.as_str() {
                    "qsv" | "qsv_av1" => ("preset", &s.qsv_preset),
                    "amd" | "amd_hevc" => ("preset", &s.amd_preset),
                    "amd_av1" => ("preset", &s.amd_av1_preset),
                    e if e.starts_with("nvenc") => {
                        (if id.starts_with("ffmpeg_") { "preset2" } else { "preset" }, &s.nvenc_preset)
                    }
                    _ => ("preset", &s.preset),
                };
                if !preset.is_empty() {
                    d.set_string(key, preset);
                }
                d.set_string("rate_control", "CBR");
                d.set_int("bitrate", s.vbitrate);
                if s.use_advanced {
                    d.set_string("x264opts", &s.custom);
                }
                video = Some(video_encoder(id, &d, fps)?);
                audio = vec![aac_for(&s.stream_aenc, s.abitrate)?];
                mixes = vec![0];
                format = s.format.clone();
                mux = s.mux.clone();
            }
            "Lossless" => {
                // `LoadRecordingPreset_Lossless` : AVI, UT Video, PCM.
                remux_ok = false;
                video = Some(("utvideo".to_owned(), Vec::new()));
                mixes = bits(s.tracks).collect::<Vec<_>>();
                audio = mixes
                    .iter()
                    .map(|_| AudioSpec { bitrate: 0, ..aac_for("ffmpeg_pcm_s16le", 0).expect("pcm") })
                    .collect();
                format = "avi".to_owned();
                mux = String::new();
            }
            q => {
                let hq = q == "HQ";
                let low = s.rec_enc == "x264_lowcpu";
                let id = simple_encoder_id(&s.rec_enc, &form.encoders);
                let crf = calc_crf(if hq { 16 } else { 23 }, canvas.output, low);
                let mut d = Data::new();
                crate::encoder_props::defaults(id, &caps, &mut d);
                if s.rec_enc.starts_with("x264") {
                    d.set_int("crf", crf);
                    d.set_bool("use_bufsize", true);
                    d.set_string("rate_control", "CRF");
                    d.set_string("profile", "high");
                    d.set_string("preset", if low { "ultrafast" } else { "veryfast" });
                } else if s.rec_enc.starts_with("amd") {
                    d.set_string("rate_control", "CQP");
                    d.set_string("profile", "high");
                    d.set_string("preset", "quality");
                    d.set_int("cqp", crf);
                } else if s.rec_enc.starts_with("nvenc") {
                    d.set_string("rate_control", "CQP");
                    d.set_string("profile", if s.rec_enc == "nvenc" { "high" } else { "main" });
                    d.set_int("cqp", crf);
                }
                video = Some(video_encoder(id, &d, fps)?);
                let kbps = fit_bitrate(192 * i64::from(canvas.channels) / 2, surround);
                let aenc = if s.rec_aenc == "opus" { "ffmpeg_opus" } else { "ffmpeg_aac" };
                mixes = if s.format == "flv" { vec![0] } else { bits(s.tracks).collect() };
                audio = mixes.iter().map(|_| aac_for(aenc, kbps)).collect::<Result<_, _>>()?;
                format = s.format.clone();
                mux = s.mux.clone();
            }
        }
    } else if v.rec.ffmpeg {
        // `SetupFFmpeg` : encodeurs et conteneur d'avcodec choisis à la main.
        let f = &v.ff;
        pausable = !f.to_file;
        if !f.to_file {
            return Err("sortie FFmpeg vers une adresse : passez par la diffusion".into());
        }
        path = f.path.clone();
        no_space = f.no_space;
        let ext = c.get_string("AdvOut", "FFExtension").unwrap_or("").to_owned();
        format = ext;
        mux = f.mux.clone();
        if f.rescale
            && let Some(r) = res_of(&f.rescale_res)
        {
            size = r;
        }
        video = (!f.vencoder.is_empty() && f.vencoder_id != 0).then(|| {
            let mut o = Vec::new();
            if f.vbitrate > 0 {
                o.push(opt("b", f.vbitrate * 1000));
            }
            o.push(opt("g", f.gop));
            o.extend(parse_options(&f.vcustom));
            (f.vencoder.clone(), o)
        });
        if !f.aencoder.is_empty() && f.aencoder_id != 0 {
            mixes = bits(f.mixes).collect::<Vec<_>>();
            audio = mixes
                .iter()
                .map(|&i| AudioSpec {
                    codec: f.aencoder.clone(),
                    sample_rate: canvas.sample_rate,
                    channels: canvas.channels,
                    bitrate: f.abitrate as u32,
                    title: v.track_name[i].clone(),
                    options: parse_options(&f.acustom),
                })
                .collect();
        } else {
            mixes = Vec::new();
            audio = Vec::new();
        }
        if video.is_none() && audio.is_empty() {
            return Err("aucun encodeur choisi pour la sortie FFmpeg".into());
        }
        let ff_format = (!f.format.is_empty()).then(|| f.format.clone());
        let url = crate::rec_names::output_filename(&path, &format, no_space, overwrite, &filename, &canvas.names())
            .ok_or_else(bad_path)?;
        return Ok(RecPlan {
            spec: Spec {
                url,
                format: ff_format,
                muxer: mux,
                video: video.map(|(codec, options)| VideoSpec {
                    codec,
                    width: size.0,
                    height: size.1,
                    fps,
                    options,
                    color: canvas.color,
                    full_range: canvas.full_range,
                    pix_fmt: canvas.pix_fmt.to_owned(),
                }),
                audio,
            },
            size,
            scale_type: rescale_type,
            mixes,
            pausable,
            remux: None,
            split: None,
            naming: None,
            hybrid: false,
            canvas,
        });
    } else {
        let r = &v.rec;
        path = r.path.clone();
        no_space = r.no_space;
        let shared = r.encoder == "none";
        pausable = !shared;
        let (id, file, filter, res) = if shared {
            (&v.stream.encoder, "streamEncoder.json", v.stream.rescale_filter, &v.stream.rescale_res)
        } else {
            (&r.encoder, "recordEncoder.json", r.rescale_filter, &r.rescale_res)
        };
        let d = effective(id, Some(&profile_dir.join(file)), &caps);
        video = Some(video_encoder(id, &d, fps)?);
        if filter != 0
            && let Some(rr) = res_of(res)
        {
            size = rr;
            rescale_type = filter;
        }
        let aenc = if r.aencoder.is_empty() { v.stream.aencoder.clone() } else { r.aencoder.clone() };
        mixes = if r.format == "flv" { vec![(r.flv_track.max(1) - 1) as usize] } else { bits(r.tracks).collect() };
        audio = mixes
            .iter()
            .map(|&i| {
                let mut a = aac_for(&aenc, fit_bitrate(v.track_bitrate[i], surround))?;
                a.title = v.track_name[i].clone();
                Ok(a)
            })
            .collect::<Result<_, String>>()?;
        format = r.format.clone();
        mux = r.mux.clone();
        if r.split {
            split = Some(match r.split_type {
                0 => Split::Time(Duration::from_secs(r.split_time.max(1) as u64 * 60)),
                1 => Split::Size(r.split_size.max(1) as u64 * 1024 * 1024),
                _ => Split::Manual,
            });
        }
    }
    if audio.is_empty() && format != "avi" {
        return Err("Vous devez sélectionner au moins une piste".into());
    }
    let container_name = crate::rec_names::auto_remux(&format, auto_remux && remux_ok).to_owned();
    let remux = (auto_remux && remux_ok && container_name != format).then(|| "mp4".to_owned());
    let url =
        crate::rec_names::output_filename(&path, &container_name, no_space, overwrite, &filename, &canvas.names())
            .ok_or_else(bad_path)?;
    let (fmt, muxer) = container(&container_name, &mux);
    Ok(RecPlan {
        spec: Spec {
            url,
            format: fmt,
            muxer,
            video: video.map(|(codec, options)| VideoSpec {
                codec,
                width: size.0,
                height: size.1,
                fps,
                options,
                color: canvas.color,
                full_range: canvas.full_range,
                pix_fmt: canvas.pix_fmt.to_owned(),
            }),
            audio,
        },
        size,
        scale_type: rescale_type,
        mixes,
        pausable,
        remux,
        split,
        naming: Some((path, container_name.clone(), no_space, overwrite, filename)),
        hybrid: container_name.starts_with("hybrid_"),
        canvas,
    })
}

/// « Output.BadPath.Text ».
pub(crate) fn bad_path() -> String {
    "Le chemin d'enregistrement configuré n'a pas pu être ouvert. Veuillez vérifier votre chemin \
     d'enregistrement dans Réglages → Sortie → Enregistrement."
        .into()
}

/// Image d'une sortie : relue (NV12 ou RGBA), ou restée sur le GPU pour
/// un encodeur qui la copie sur place.
#[derive(Clone)]
pub enum Img {
    Cpu(Arc<Vec<u8>>),
    #[cfg(windows)]
    Gpu(GpuImage),
}

/// Ce qui encode les images d'une sortie ([`Writer`],
/// [`obs_platform::encode::Encoder`]).
pub trait VideoSink {
    fn video(&mut self, data: &[u8], w: u32, h: u32, pts: i64) -> Result<(), String>;
    #[cfg(windows)]
    fn video_gpu(&mut self, f: &dyn obs_platform::encode::GpuFrame, pts: i64) -> Result<(), String>;
}

impl VideoSink for Writer {
    fn video(&mut self, data: &[u8], w: u32, h: u32, pts: i64) -> Result<(), String> {
        Writer::video(self, data, w, h, pts)
    }
    #[cfg(windows)]
    fn video_gpu(&mut self, f: &dyn obs_platform::encode::GpuFrame, pts: i64) -> Result<(), String> {
        Writer::video_gpu(self, f, pts)
    }
}

impl VideoSink for obs_platform::encode::Encoder {
    fn video(&mut self, data: &[u8], w: u32, h: u32, pts: i64) -> Result<(), String> {
        obs_platform::encode::Encoder::video(self, data, w, h, pts)
    }
    #[cfg(windows)]
    fn video_gpu(&mut self, f: &dyn obs_platform::encode::GpuFrame, pts: i64) -> Result<(), String> {
        obs_platform::encode::Encoder::video_gpu(self, f, pts)
    }
}

impl Img {
    /// Encode l'image (`w` × `h`) au rang `pts`.
    pub fn encode(&self, sink: &mut impl VideoSink, w: u32, h: u32, pts: i64) -> Result<(), String> {
        match self {
            Self::Cpu(data) => sink.video(data, w, h, pts),
            #[cfg(windows)]
            Self::Gpu(g) => sink.video_gpu(g, pts),
        }
    }
}

enum Msg {
    Video(Img, u32, u32, i64),
    Audio(Vec<Vec<Vec<f32>>>, i64),
    Split,
    /// Repère à la prochaine image (nom, ou aucun).
    Chapter(Option<String>),
    Stop,
}

/// Mesures partagées avec les fils.
#[derive(Default)]
pub struct Stats {
    pub bytes: AtomicU64,
    /// Octets des morceaux déjà fermés (découpage).
    pub closed_bytes: AtomicU64,
    pub frames: AtomicU64,
    /// Images répétées faute de rendu à temps (`MissedFrames`).
    pub lagged: AtomicU64,
    /// Images perdues, l'encodeur ne suivant pas (`SkippedFrames`).
    pub skipped: AtomicU64,
    pub error: Mutex<Option<String>>,
    /// Fichiers écrits, dans l'ordre.
    pub files: Mutex<Vec<String>>,
    pub stopped: AtomicBool,
}

/// Image en attente d'envoi : relue (en cours) ou répétition de la
/// précédente.
enum Pending {
    Read(obs_video::Readback, i64),
    Dup(i64),
}

/// Image NV12 restée sur le GPU ([`obs_video::SharedFrame`]), que
/// l'encodeur copie sur place.
#[cfg(windows)]
#[derive(Clone)]
pub struct GpuImage(pub Arc<obs_video::SharedFrame>);

#[cfg(windows)]
impl obs_platform::encode::GpuFrame for GpuImage {
    fn texture(&self) -> &obs_platform::encode::d3d11::ID3D11Texture2D {
        &self.0.texture
    }
    fn ready(&self) -> (&obs_platform::encode::d3d11::ID3D11Fence, u64) {
        (&self.0.fence, self.0.value)
    }
    fn size(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }
    fn copied(&self, ctx: &obs_platform::encode::d3d11::ID3D11DeviceContext4) {
        self.0.copied(ctx);
    }
}

/// Cadence des images d'une sortie : rang dû selon l'horloge, échéances
/// manquées répétées (comptées comme images manquées), relectures rendues
/// dans l'ordre.
pub struct FramePump<I = Arc<Vec<u8>>> {
    next_frame: i64,
    pending: VecDeque<Pending>,
    last: Option<I>,
}

impl<I> Default for FramePump<I> {
    fn default() -> Self {
        Self { next_frame: 0, pending: VecDeque::new(), last: None }
    }
}

impl<I: Clone> FramePump<I> {
    /// Rang de l'image à rendre maintenant, s'il y en a une.
    pub fn due(&mut self, elapsed: Duration, fps: (u32, u32), lagged: &AtomicU64) -> Option<i64> {
        let (n, d) = fps;
        let due = (elapsed.as_secs_f64() * f64::from(n) / f64::from(d.max(1))) as i64;
        if due < self.next_frame {
            return None;
        }
        // Échéances manquées : l'image précédente est répétée.
        for pts in self.next_frame..due {
            self.pending.push_back(Pending::Dup(pts));
            lagged.fetch_add(1, Ordering::Relaxed);
        }
        self.next_frame = due + 1;
        Some(due)
    }

    pub fn push(&mut self, r: obs_video::Readback, pts: i64) {
        self.pending.push_back(Pending::Read(r, pts));
    }

    /// Rend les images relues, dans l'ordre ; `send` faux : image perdue,
    /// comptée dans `lagged` (l'encodeur ne suit pas).
    pub fn flush(
        &mut self,
        read: impl Fn(&obs_video::Readback, bool) -> Option<I>,
        wait: bool,
        mut send: impl FnMut(I, i64) -> bool,
        lagged: &AtomicU64,
    ) {
        while let Some(p) = self.pending.front() {
            let (img, pts) = match p {
                Pending::Read(r, pts) => match read(r, wait) {
                    Some(img) => (img, *pts),
                    None => return,
                },
                Pending::Dup(pts) => match &self.last {
                    Some(img) => (img.clone(), *pts),
                    None => {
                        self.pending.pop_front();
                        continue;
                    }
                },
            };
            self.pending.pop_front();
            self.last = Some(img.clone());
            if !send(img, pts) {
                // Encodage trop lent : l'image est perdue (comptée).
                lagged.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Enregistrement en cours.
pub struct Recording {
    pub plan: RecPlan,
    tx: SyncSender<Msg>,
    writer: Option<JoinHandle<()>>,
    /// Abonnement au son des sorties.
    audio: Option<u64>,
    pub stats: Arc<Stats>,
    pub started: Instant,
    paused: Arc<Mutex<Option<Instant>>>,
    paused_total: Arc<Mutex<Duration>>,
    pump: FramePump<Img>,
    /// L'encodeur vidéo prend ses images sur le GPU.
    pub gpu: bool,
}

impl Recording {
    /// Ouvre la sortie et lance les fils ; le bus commence à garder le son.
    pub fn start(plan: RecPlan, bin_dir: &Path) -> Result<Self, String> {
        let writer = Writer::open(bin_dir, &plan.spec)?;
        let gpu = writer.gpu_input();
        let stats = Arc::new(Stats::default());
        stats.files.lock().unwrap_or_else(|e| e.into_inner()).push(plan.spec.url.clone());
        let (tx, rx) = sync_channel::<Msg>(256);
        let started = Instant::now();
        let paused = Arc::new(Mutex::new(None));
        let paused_total = Arc::new(Mutex::new(Duration::ZERO));
        let w = {
            let (stats, plan, bin) = (stats.clone(), plan.clone(), bin_dir.to_owned());
            std::thread::Builder::new()
                .name("obs-rs enregistrement".into())
                .spawn(move || write_loop(writer, rx, &stats, &plan, &bin, started))
                .map_err(|e| e.to_string())?
        };
        let a = (!plan.mixes.is_empty()).then(|| {
            let sub =
                audio_subscriber(tx.clone(), paused.clone(), plan.mixes.clone(), started, plan.canvas.sample_rate);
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
            writer: Some(w),
            audio: a,
            stats,
            started,
            paused,
            paused_total,
            pump: FramePump::default(),
            gpu,
        })
    }

    /// Durée enregistrée (pauses retirées).
    pub fn elapsed(&self) -> Duration {
        let total = *self.paused_total.lock().unwrap_or_else(|e| e.into_inner());
        let now = self.paused.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or_else(Instant::now);
        now.duration_since(self.started).saturating_sub(total)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// `obs_output_pause`.
    pub fn set_paused(&mut self, on: bool) {
        let mut p = self.paused.lock().unwrap_or_else(|e| e.into_inner());
        match (on, *p) {
            (true, None) => *p = Some(Instant::now()),
            (false, Some(t)) => {
                *self.paused_total.lock().unwrap_or_else(|e| e.into_inner()) += t.elapsed();
                *p = None;
            }
            _ => {}
        }
    }

    /// Image suivante due ? Rang de l'image à rendre maintenant.
    pub fn frame_due(&mut self) -> Option<i64> {
        if self.is_paused() {
            return None;
        }
        let elapsed = self.elapsed();
        self.pump.due(elapsed, self.plan.canvas.fps, &self.stats.lagged)
    }

    /// Image rendue pour le rang `pts`, en cours de relecture.
    pub fn push_frame(&mut self, r: obs_video::Readback, pts: i64) {
        self.pump.push(r, pts);
    }

    /// Envoie au fil d'écriture les images relues, dans l'ordre.
    pub fn flush(&mut self, read: impl Fn(&obs_video::Readback, bool) -> Option<Img>, wait: bool) {
        let (w, h) = self.plan.size;
        let tx = &self.tx;
        self.pump.flush(read, wait, |img, pts| tx.try_send(Msg::Video(img, w, h, pts)).is_ok(), &self.stats.skipped);
    }

    /// Découpage manuel (`obs_output_split`).
    pub fn split(&self) {
        let _ = self.tx.send(Msg::Split);
    }

    /// Repère (`add_chapter` de la sortie MP4 hybride d'OBS).
    pub fn chapter(&self, name: Option<&str>) {
        let _ = self.tx.send(Msg::Chapter(name.map(str::to_owned)));
    }

    /// Erreur survenue pendant l'écriture.
    pub fn error(&self) -> Option<String> {
        self.stats.error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Le fil d'écriture s'est arrêté (erreur).
    pub fn failed(&self) -> bool {
        self.stats.stopped.load(Ordering::Acquire)
    }

    /// Arrête : dernières images, fin des fils, fichier fermé. Rend les
    /// fichiers écrits et l'erreur éventuelle.
    pub fn stop(mut self, read: impl Fn(&obs_video::Readback, bool) -> Option<Img>) -> StopResult {
        self.flush(read, true);
        if let Some(id) = self.audio.take() {
            crate::mixbus::hub().unsubscribe(id);
        }
        let _ = self.tx.send(Msg::Stop);
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
        StopResult {
            files: self.stats.files.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            error: self.error(),
            remux: self.plan.remux.clone(),
        }
    }
}

/// Fin d'un enregistrement.
#[derive(Debug, Clone)]
pub struct StopResult {
    pub files: Vec<String>,
    pub error: Option<String>,
    /// Extension de conversion automatique.
    pub remux: Option<String>,
}

fn set_error(stats: &Stats, e: String) {
    stats.error.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(e);
    stats.stopped.store(true, Ordering::Release);
}

/// Fil d'écriture : encode, découpe, ferme.
fn write_loop(writer: Writer, rx: Receiver<Msg>, stats: &Stats, plan: &RecPlan, bin: &Path, started: Instant) {
    let mut writer = Some(writer);
    let mut url = plan.spec.url.clone();
    // Origine du morceau en cours : rangs d'image et d'échantillon.
    let (mut v0, mut a0): (Option<i64>, Option<i64>) = (None, None);
    let mut piece_start = started;
    let mut want_split = false;
    let fps = plan.canvas.fps;
    // Repères demandés, puis ceux du morceau en cours (secondes, nom).
    let mut asked: Vec<Option<String>> = Vec::new();
    let mut marks: Vec<crate::markers::Mark> = Vec::new();
    while let Ok(msg) = rx.recv() {
        let Some(w) = writer.as_mut() else {
            if matches!(msg, Msg::Stop) {
                break;
            }
            continue;
        };
        let res = match msg {
            Msg::Video(img, wd, ht, pts) => {
                // Un découpage attend une image : le nouveau morceau commence
                // par une image clé (nouvel encodeur).
                let split_now = want_split
                    || match plan.split {
                        Some(Split::Time(d)) => piece_start.elapsed() >= d,
                        Some(Split::Size(b)) => w.bytes() >= b,
                        Some(Split::Auto { time, size }) => {
                            time.is_some_and(|d| piece_start.elapsed() >= d) || size.is_some_and(|b| w.bytes() >= b)
                        }
                        _ => false,
                    };
                if split_now && plan.naming.is_some() && v0.is_some() {
                    want_split = false;
                    match reopen(writer.take(), &url, plan, bin, stats, &std::mem::take(&mut marks)) {
                        Ok((nw, next)) => {
                            writer = Some(nw);
                            url = next;
                            v0 = Some(pts);
                            a0 = None;
                            piece_start = Instant::now();
                        }
                        Err(e) => {
                            set_error(stats, e);
                            continue;
                        }
                    }
                }
                let w = writer.as_mut().expect("sortie ouverte");
                let base = *v0.get_or_insert(pts);
                for name in asked.drain(..) {
                    let at = (pts - base) as f64 * f64::from(fps.1) / f64::from(fps.0.max(1));
                    // Nom d'OBS quand il n'y en a pas (« Sans nom 1 »).
                    let name = name.unwrap_or_else(|| format!("Sans nom {}", marks.len() + 1));
                    log::info!("Adding chapter \"{name}\" at {at:.3} s");
                    marks.push(crate::markers::Mark { at, name });
                }
                let r = img.encode(w, wd, ht, pts - base);
                stats.frames.fetch_add(1, Ordering::Relaxed);
                r
            }
            Msg::Audio(tracks, pts) => {
                let base = *a0.get_or_insert_with(|| {
                    // Le son du morceau commence avec sa première image.
                    v0.map_or(pts, |v| {
                        let at = v as f64 * f64::from(fps.1) / f64::from(fps.0.max(1));
                        pts.min((at * f64::from(plan.canvas.sample_rate)) as i64)
                    })
                });
                let mut r = Ok(());
                for (k, planes) in tracks.iter().enumerate() {
                    let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
                    if let Err(e) = w.audio(k, &refs, pts - base) {
                        r = Err(e);
                    }
                }
                r
            }
            Msg::Split => {
                want_split = true;
                Ok(())
            }
            Msg::Chapter(name) => {
                asked.push(name);
                Ok(())
            }
            Msg::Stop => break,
        };
        if let Some(w) = writer.as_ref() {
            stats.bytes.store(w.bytes(), Ordering::Relaxed);
        }
        if let Err(e) = res {
            set_error(stats, e);
            if let Some(w) = writer.take() {
                let _ = close(w, &url, plan, bin, &marks);
            }
        }
    }
    if let Some(w) = writer.take()
        && let Err(e) = close(w, &url, plan, bin, &marks)
    {
        set_error(stats, e);
    }
}

/// Ferme un fichier ; un hybride est ensuite réécrit sans fragments, à
/// la place du fichier fragmenté (gardé si la réécriture échoue). Les
/// repères sont écrits à côté de la vidéo, et en chapitres dans un hybride.
fn close(w: Writer, url: &str, plan: &RecPlan, bin: &Path, marks: &[crate::markers::Mark]) -> Result<(), String> {
    w.finish()?;
    if !marks.is_empty()
        && let Err(e) = crate::markers::write(Path::new(url), marks)
    {
        log::warn!("Repères de l'enregistrement : {e}");
    }
    if plan.hybrid {
        finalize_hybrid(bin, url, marks);
    }
    Ok(())
}

/// Réécrit un MP4 / MOV fragmenté en fichier ordinaire (index complet en
/// fin de fichier), comme le multiplexeur hybride d'OBS à l'arrêt.
fn finalize_hybrid(bin: &Path, url: &str, marks: &[crate::markers::Mark]) -> bool {
    let p = Path::new(url);
    let (Some(stem), Some(ext)) = (p.file_stem(), p.extension()) else { return false };
    let tmp = p.with_file_name(format!("{}.finalisation.{}", stem.to_string_lossy(), ext.to_string_lossy()));
    let tmp_s = tmp.to_string_lossy().into_owned();
    let chapters = crate::markers::chapters(marks);
    if obs_platform::remux::remux_with_chapters(bin, url, &tmp_s, &chapters, &mut |_| true)
        && std::fs::rename(&tmp, p).is_ok()
    {
        return true;
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// Ferme le morceau en cours et ouvre le suivant sous un nouveau nom.
fn reopen(
    old: Option<Writer>,
    old_url: &str,
    plan: &RecPlan,
    bin: &Path,
    stats: &Stats,
    marks: &[crate::markers::Mark],
) -> Result<(Writer, String), String> {
    if let Some(w) = old {
        stats.closed_bytes.fetch_add(w.bytes(), Ordering::Relaxed);
        close(w, old_url, plan, bin, marks)?;
    }
    let (path, container, no_space, overwrite, format) = plan.naming.clone().expect("noms");
    let url = crate::rec_names::output_filename(&path, &container, no_space, overwrite, &format, &plan.canvas.names())
        .ok_or_else(bad_path)?;
    let mut spec = plan.spec.clone();
    spec.url = url.clone();
    let w = Writer::open(bin, &spec)?;
    stats.files.lock().unwrap_or_else(|e| e.into_inner()).push(url.clone());
    Ok((w, url))
}

/// Son d'un enregistrement : les blocs captés avant son début sont
/// ignorés ; pendant une pause, le son est jeté.
fn audio_subscriber(
    tx: SyncSender<Msg>,
    paused: Arc<Mutex<Option<Instant>>>,
    mixes: Vec<usize>,
    started: Instant,
    rate: u32,
) -> crate::mixbus::Subscriber {
    let mut written: Option<i64> = None;
    Box::new(move |tracks, at| {
        if at < started {
            return true;
        }
        // Premier bloc : sa place depuis le début de la sortie.
        let written =
            written.get_or_insert_with(|| (at.duration_since(started).as_secs_f64() * f64::from(rate)) as i64);
        if paused.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return true;
        }
        let out: Vec<Vec<Vec<f32>>> = mixes.iter().map(|&m| tracks[m].clone()).collect();
        match tx.try_send(Msg::Audio(out, *written)) {
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => return false,
            // Fil d'écriture en retard : le bloc manque, le trou devient du silence.
            _ => *written += AUDIO_BLOCK as i64,
        }
        true
    })
}

/// Dossier des DLL d'OBS (FFmpeg).
pub fn bin_dir() -> Option<PathBuf> {
    crate::encoder_props::obs_bin_dir()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn data(json: &str) -> Data {
        Data::from_json(json).expect("json")
    }

    #[test]
    fn x264_comme_obs() {
        let mut d =
            data(r#"{"rate_control": "CBR", "bitrate": 2500, "keyint_sec": 2, "x264opts": "tune=film bframes=2 bad"}"#);
        crate::encoder_props::defaults("obs_x264", &NvCaps::default(), &mut d);
        let (c, o) = video_encoder("obs_x264", &d, (30, 1)).unwrap();
        assert_eq!(c, "libx264");
        let get = |k: &str| o.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
        assert_eq!(get("preset"), Some("veryfast"));
        assert_eq!(get("tune"), Some("film"));
        assert_eq!(get("g"), Some("60"));
        assert_eq!(get("b"), Some("2500000"));
        assert_eq!(get("bufsize"), Some("2500000"));
        assert_eq!(get("x264-params"), Some("filler=1:bframes=2"));
        let d = data(r#"{"rate_control": "CRF", "crf": 18, "bitrate": 0}"#);
        let (_, o) = video_encoder("obs_x264", &d, (30, 1)).unwrap();
        assert!(o.contains(&opt("crf", 18)) && !o.iter().any(|(k, _)| k == "b"));
    }

    #[test]
    fn nvenc_et_amf() {
        let mut d = data(r#"{"rate_control": "CQP", "cqp": 20}"#);
        crate::encoder_props::defaults("obs_nvenc_av1_tex", &NvCaps::default(), &mut d);
        let (c, o) = video_encoder("obs_nvenc_av1_tex", &d, (60, 1)).unwrap();
        assert_eq!(c, "av1_nvenc");
        assert!(o.contains(&opt("rc", "constqp")) && o.contains(&opt("qp", 80)));
        assert!(o.contains(&opt("preset", "p5")) && o.contains(&opt("g", 250)));
        let mut d = Data::new();
        crate::encoder_props::defaults("h264_texture_amf", &NvCaps::default(), &mut d);
        let (c, o) = video_encoder("h264_texture_amf", &d, (30, 1)).unwrap();
        assert_eq!(c, "h264_amf");
        assert!(o.contains(&opt("rc", "cbr")) && o.contains(&opt("b", 6_000_000)));
        assert!(video_encoder("obs_qsv11_v2", &d, (30, 1)).is_err());
    }

    /// NVENC H.264, HEVC et AV1 sur la vraie carte : 2 s en 1080p60 à
    /// 6000 kb/s (CBR, réglages par défaut d'OBS), fichier relu et première
    /// image décodée. Passé quand OBS ou NVENC manque.
    #[test]
    fn nvenc_encodage_reel() {
        use obs_platform::encode::{ColorSpace, Spec, VideoSpec, Writer};
        let Some(bin) = crate::encoder_props::obs_bin_dir() else {
            eprintln!("OBS introuvable : essai passé");
            return;
        };
        let (w, h, frames) = (1920u32, 1080u32, 120i64);
        let dir = std::env::temp_dir().join("obs-rs-nvenc");
        let _ = std::fs::create_dir_all(&dir);
        let ids = [
            "obs_nvenc_h264_tex",
            "obs_nvenc_hevc_tex",
            "obs_nvenc_av1_tex",
            "h264_texture_amf",
            "h265_texture_amf",
            "av1_texture_amf",
        ];
        for id in ids {
            let amd = id.contains("amf");
            let mut d = data(r#"{"rate_control": "CBR", "bitrate": 6000}"#);
            crate::encoder_props::defaults(id, &NvCaps::default(), &mut d);
            let (codec, options) = video_encoder(id, &d, (60, 1)).unwrap();
            if obs_platform::encode::encoders_available(&bin, &[codec.as_str()]).is_empty() {
                eprintln!("{codec} absent : passé");
                continue;
            }
            let file = dir.join(format!("{codec}.mp4"));
            let spec = Spec {
                url: file.to_string_lossy().into_owned(),
                format: None,
                muxer: String::new(),
                video: Some(VideoSpec {
                    codec: codec.clone(),
                    width: w,
                    height: h,
                    fps: (60, 1),
                    options,
                    color: ColorSpace::Bt709,
                    full_range: false,
                    pix_fmt: "yuv420p".into(),
                }),
                audio: Vec::new(),
            };
            let mut wr = match Writer::open(&bin, &spec) {
                Ok(w) => w,
                // AMF : la puce AMD de la machine peut ne pas savoir
                // encoder ce format.
                Err(e) if amd => {
                    eprintln!("{codec} refusé par la carte : {e}");
                    continue;
                }
                Err(e) => panic!("{codec} : {e}"),
            };
            let mut img = vec![0u8; (w * h * 4) as usize];
            let start = std::time::Instant::now();
            for f in 0..frames {
                // Moitié gauche rouge, moitié droite bleue, une bande qui
                // défile.
                for y in 0..h {
                    for x in 0..w {
                        let i = ((y * w + x) * 4) as usize;
                        let band = (x as i64 + f * 16) % 256 < 32;
                        let px = if band {
                            [255, 255, 255, 255]
                        } else if x < w / 2 {
                            [220, 20, 20, 255]
                        } else {
                            [20, 20, 220, 255]
                        };
                        img[i..i + 4].copy_from_slice(&px);
                    }
                }
                wr.video(&img, w, h, f).unwrap_or_else(|e| panic!("{codec} : {e}"));
            }
            wr.finish().unwrap();
            let took = start.elapsed();
            let (_, streams) = obs_platform::encode::probe(&bin, &spec.url).expect("relu");
            assert_eq!(streams.len(), 1, "{codec}");
            assert_eq!(streams[0].1, frames as u64, "{codec} : {streams:?}");
            let (fw, fh, px) = obs_platform::encode::first_frame(&bin, &spec.url).expect("image");
            assert_eq!((fw, fh), (w, h));
            // Pixel de la moitié gauche (hors de la bande) : rouge.
            let at = |x: u32, y: u32| {
                let i = ((y * w + x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2]]
            };
            let (l, r) = (at(400, 540), at(1500, 540));
            assert!(l[0] > 180 && l[2] < 60, "{codec} : gauche {l:?}");
            assert!(r[2] > 180 && r[0] < 60, "{codec} : droite {r:?}");
            let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            eprintln!("{codec} : {frames} images en {took:?}, {} ko", size / 1024);
            let _ = std::fs::remove_file(&file);
        }
    }

    /// Les essais qui choisissent le périphérique partagé des encodeurs
    /// (réglage global) passent l'un après l'autre.
    pub(crate) static GPU_DEVICE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Entrée GPU de NVENC (texture NV12 partagée, sans relecture) : le
    /// fichier relu a toutes ses images et les mêmes couleurs que le chemin
    /// par relecture du même rendu.
    #[test]
    fn nvenc_entree_gpu() {
        entree_gpu_comme_relue(obs_video::Engine::headless(), "obs_nvenc_h264_tex");
    }

    /// AMF de même, rendu sur la carte AMD (DX12) pour que l'encodeur et
    /// le rendu partagent le périphérique.
    #[test]
    fn amf_entree_gpu() {
        for id in ["h264_texture_amf", "h265_texture_amf"] {
            let e =
                obs_video::Engine::headless_on(|i| i.vendor == 0x1002 && i.backend == obs_video::wgpu::Backend::Dx12);
            entree_gpu_comme_relue(e, id);
        }
    }

    /// Rendu sur une autre carte qu'AMF (RTX et puce AMD ici) : AMF n'a
    /// pas le périphérique (comme OBS, qui ne donne ses textures qu'à une
    /// carte AMD), l'encodeur s'ouvre et prend les images relues.
    #[test]
    fn amf_sur_une_autre_carte() {
        use obs_platform::encode::{ColorSpace, Spec, VideoSpec, Writer};
        let Some(bin) = crate::encoder_props::obs_bin_dir() else { return };
        let Some(mut e) =
            obs_video::Engine::headless_on(|i| i.vendor != 0x1002 && i.backend == obs_video::wgpu::Backend::Dx12)
        else {
            return;
        };
        if obs_platform::encode::encoders_available(&bin, &["h264_amf"]).is_empty() {
            return;
        }
        let _lock = GPU_DEVICE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(dev) = e.shared_device() else { return };
        let mut d = data("{}");
        crate::encoder_props::defaults("h264_texture_amf", &NvCaps::default(), &mut d);
        let (codec, options) = video_encoder("h264_texture_amf", &d, (60, 1)).unwrap();
        let file = std::env::temp_dir().join("obs-rs-amf-autre-carte.mp4");
        let spec = Spec {
            url: file.to_string_lossy().into_owned(),
            format: None,
            muxer: String::new(),
            video: Some(VideoSpec {
                codec,
                width: 640,
                height: 360,
                fps: (60, 1),
                options,
                color: ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: Vec::new(),
        };
        obs_platform::encode::set_gpu_device(Some(dev));
        let wr = Writer::open(&bin, &spec);
        obs_platform::encode::set_gpu_device(None);
        let mut wr = wr.expect("AMF ouvert par la relecture");
        assert!(!wr.gpu_input());
        let img = vec![16u8; 640 * 360 * 3 / 2];
        for f in 0..10 {
            wr.video(&img, 640, 360, f).expect("image");
        }
        wr.finish().unwrap();
        let _ = std::fs::remove_file(&file);
        eprintln!("AMF sur une autre carte : repli sur la relecture");
        drop(e);
    }

    fn entree_gpu_comme_relue(e: Option<obs_video::Engine>, id: &str) {
        use obs_platform::encode::{ColorSpace, Spec, VideoSpec, Writer};
        use obs_scene::Affine2;
        use obs_video::{Blend, Node};
        let (Some(bin), Some(mut e)) = (crate::encoder_props::obs_bin_dir(), e) else {
            eprintln!("{id} : pas de carte ou pas d'OBS, passé");
            return;
        };
        let _lock = GPU_DEVICE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(dev) = e.shared_device() else {
            eprintln!("{id} : pas de partage D3D11, passé");
            return;
        };
        let probe = data("{}");
        let (name, _) = video_encoder(id, &probe, (60, 1)).unwrap();
        if obs_platform::encode::encoders_available(&bin, &[&name]).is_empty() {
            eprintln!("{name} absent : passé");
            return;
        }
        let (w, h, frames) = (1280u32, 720u32, 90i64);
        let rows = crate::vcam::yuv_rows(ColorSpace::Bt709, false);
        let target = e.create_target(w, h);
        let dir = std::env::temp_dir().join("obs-rs-nvenc-gpu");
        let _ = std::fs::create_dir_all(&dir);
        let mut pixels = Vec::new();
        for gpu in [true, false] {
            let mut d = data(r#"{"rate_control": "CQP", "cqp": 18}"#);
            crate::encoder_props::defaults(id, &NvCaps::default(), &mut d);
            let (codec, options) = video_encoder(id, &d, (60, 1)).unwrap();
            let file = dir.join(format!("{id}-gpu-{gpu}.mp4"));
            let spec = Spec {
                url: file.to_string_lossy().into_owned(),
                format: None,
                muxer: String::new(),
                video: Some(VideoSpec {
                    codec,
                    width: w,
                    height: h,
                    fps: (60, 1),
                    options,
                    color: ColorSpace::Bt709,
                    full_range: false,
                    pix_fmt: "yuv420p".into(),
                }),
                audio: Vec::new(),
            };
            obs_platform::encode::set_gpu_device(gpu.then(|| dev.clone()));
            let mut wr = Writer::open(&bin, &spec).expect("encodeur");
            obs_platform::encode::set_gpu_device(None);
            assert_eq!(wr.gpu_input(), gpu, "{id}");
            for f in 0..frames {
                let solid = |x: f32, width: f32, color: [f32; 4]| Node::Solid {
                    xf: Affine2 { tx: x, ..Affine2::IDENTITY },
                    width,
                    height: h as f32,
                    color,
                    blend: Blend::Straight,
                    srgb: true,
                };
                let nodes = vec![
                    // Couleurs linéaires (sRGB ≈ 220 et 20).
                    solid(0.0, w as f32 / 2.0, [0.72, 0.007, 0.007, 1.0]),
                    solid(w as f32 / 2.0, w as f32 / 2.0, [0.007, 0.007, 0.72, 1.0]),
                    solid((f * 8 % i64::from(w)) as f32, 32.0, [1.0, 1.0, 1.0, 1.0]),
                ];
                e.render(&target, &nodes);
                if gpu {
                    let img = GpuImage(Arc::new(e.gpu_start_nv12(&target, &rows).expect("texture partagée")));
                    wr.video_gpu(&img, f).expect("image");
                } else {
                    let rb = e.read_start_nv12(&target, &rows).expect("NV12");
                    let img = e.read_finish(&rb, true).expect("relu");
                    wr.video(&img, w, h, f).expect("image");
                }
            }
            wr.finish().unwrap();
            let (_, streams) = obs_platform::encode::probe(&bin, &spec.url).expect("relu");
            assert_eq!(streams[0].1, frames as u64, "{streams:?}");
            let (fw, fh, px) = obs_platform::encode::first_frame(&bin, &spec.url).expect("image");
            assert_eq!((fw, fh), (w, h));
            let at = |x: u32, y: u32| {
                let i = ((y * w + x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2]]
            };
            let (l, r) = (at(300, 360), at(1000, 360));
            assert!(l[0] > 180 && l[2] < 60, "{id} gpu={gpu} : gauche {l:?}");
            assert!(r[2] > 180 && r[0] < 60, "{id} gpu={gpu} : droite {r:?}");
            pixels.push(px);
            let _ = std::fs::remove_file(&file);
        }
        // Même entrée NV12 : mêmes images décodées.
        let diff: u64 = pixels[0].iter().zip(&pixels[1]).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
        let mean = diff as f64 / pixels[0].len() as f64;
        assert!(mean < 0.5, "{id} : écart moyen {mean}");
        eprintln!("{id} : entrée GPU, écart moyen {mean:.3} avec la relecture");
    }

    /// Temps processeur cumulé du programme (ms).
    fn cpu_ms() -> u64 {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let pid = Pid::from_u32(std::process::id());
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().with_cpu(),
        );
        sys.process(pid).map_or(0, |p| p.accumulated_cpu_time())
    }

    /// Banc d'essai (à lancer en `--release --ignored`) : 3 s d'images qui
    /// bougent, rendues par le GPU, relues et encodées en NVENC H.264 à
    /// 1080p60 puis 4K60 ; ancien chemin (RGBA relu, swscale) face au NV12
    /// converti par le GPU. Temps par image et processeur consommé.
    #[test]
    #[ignore]
    fn perf_sortie_rgba_contre_nv12() {
        use obs_platform::encode::{ColorSpace, Spec, VideoSpec, Writer};
        use obs_scene::Affine2;
        use obs_video::{Blend, Node};
        let (Some(bin), Some(mut e)) = (crate::encoder_props::obs_bin_dir(), obs_video::Engine::headless()) else {
            return;
        };
        let rows = crate::vcam::yuv_rows(ColorSpace::Bt709, false);
        let _lock = GPU_DEVICE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("obs-rs-perf");
        let _ = std::fs::create_dir_all(&dir);
        for (w, h) in [(1920u32, 1080u32), (3840, 2160)] {
            let mut seed = 0x9e37_79b9_u32;
            let noise: Vec<u8> = (0..w * h)
                .flat_map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    [(seed & 0xff) as u8, (seed >> 8 & 0xff) as u8, (seed >> 16 & 0xff) as u8, 255]
                })
                .collect();
            e.upload(7, w, h, &noise);
            let target = e.create_target(w, h);
            for mode in 0..3 {
                let (nv12, gpu) = (mode >= 1, mode == 2);
                if gpu {
                    let Some(dev) = e.shared_device() else {
                        eprintln!("pas de partage D3D11 : entrée GPU passée");
                        continue;
                    };
                    obs_platform::encode::set_gpu_device(Some(dev));
                }
                let mut d = data(r#"{"rate_control": "CBR", "bitrate": 40000}"#);
                crate::encoder_props::defaults("obs_nvenc_h264_tex", &NvCaps::default(), &mut d);
                let (codec, options) = video_encoder("obs_nvenc_h264_tex", &d, (60, 1)).unwrap();
                let file = dir.join(format!("perf-{w}-{mode}.mp4"));
                let spec = Spec {
                    url: file.to_string_lossy().into_owned(),
                    format: None,
                    muxer: String::new(),
                    video: Some(VideoSpec {
                        codec,
                        width: w,
                        height: h,
                        fps: (60, 1),
                        options,
                        color: ColorSpace::Bt709,
                        full_range: false,
                        pix_fmt: "yuv420p".into(),
                    }),
                    audio: Vec::new(),
                };
                let mut wr = Writer::open(&bin, &spec).expect("encodeur");
                obs_platform::encode::set_gpu_device(None);
                assert_eq!(wr.gpu_input(), gpu);
                let frames = 180i64;
                let (mut t_gpu, mut t_enc) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
                let (cpu0, t0) = (cpu_ms(), std::time::Instant::now());
                for f in 0..frames {
                    let s = std::time::Instant::now();
                    let shift = (f * 13) as f32;
                    let nodes = vec![
                        Node::Texture {
                            xf: Affine2 { tx: -shift, ..Affine2::IDENTITY },
                            width: w as f32 * 2.0,
                            height: h as f32,
                            tex: 7,
                            blend: Blend::Premultiplied,
                            srgb: true,
                            point: false,
                        },
                        Node::Solid {
                            xf: Affine2 { tx: shift * 3.0 % w as f32, ..Affine2::IDENTITY },
                            width: 200.0,
                            height: h as f32,
                            color: [1.0, 1.0, 1.0, 1.0],
                            blend: Blend::Straight,
                            srgb: true,
                        },
                    ];
                    e.render(&target, &nodes);
                    if gpu {
                        let img = GpuImage(Arc::new(e.gpu_start_nv12(&target, &rows).expect("texture partagée")));
                        let m = std::time::Instant::now();
                        t_gpu += m - s;
                        wr.video_gpu(&img, f).expect("image");
                        t_enc += m.elapsed();
                        continue;
                    }
                    let rb =
                        if nv12 { e.read_start_nv12(&target, &rows).expect("NV12") } else { e.read_start(&target) };
                    let img = e.read_finish(&rb, true).expect("relu");
                    let m = std::time::Instant::now();
                    t_gpu += m - s;
                    wr.video(&img, w, h, f).expect("image");
                    t_enc += m.elapsed();
                }
                wr.finish().unwrap();
                let (total, cpu) = (t0.elapsed(), cpu_ms() - cpu0);
                let n = frames as f64;
                eprintln!(
                    "{w}×{h} {} : {:.2} ms/image (rendu + relecture {:.2}, encodeur {:.2}), {:.0} images/s, processeur {:.2} ms/image",
                    ["RGBA+sws", "NV12 relu", "NV12 GPU "][mode],
                    total.as_secs_f64() * 1000.0 / n,
                    t_gpu.as_secs_f64() * 1000.0 / n,
                    t_enc.as_secs_f64() * 1000.0 / n,
                    n / total.as_secs_f64(),
                    cpu as f64 / n,
                );
                let _ = std::fs::remove_file(&file);
            }
        }
    }

    #[test]
    fn crf_selon_la_resolution() {
        // 1920×1080 : diagonale 2203 > 2000, pas de réduction.
        assert_eq!(calc_crf(23, (1920, 1080), false), 23);
        // 1280×720 : diagonale 1468, réduction de 2.
        assert_eq!(calc_crf(23, (1280, 720), false), 21);
        assert_eq!(calc_crf(16, (1280, 720), true), 12);
    }

    #[test]
    fn conteneurs() {
        assert_eq!(container("mkv", ""), (Some("matroska".into()), String::new()));
        let (f, m) = container("hybrid_mp4", "");
        assert_eq!(f.as_deref(), Some("mp4"));
        assert!(m.starts_with("movflags=frag_keyframe"));
        assert_eq!(container("fragmented_mov", "movflags=faststart").1, "movflags=faststart");
        assert_eq!(parse_options("a=1 b c=2=3"), vec![opt("a", 1), opt("c", "2=3")]);
    }

    /// Un hybride écrit en fragments devient un MP4 ordinaire, aux mêmes
    /// images, quand il est fermé.
    #[test]
    fn hybride_finalise() {
        let Some(bin) = bin_dir() else { return };
        let dir = std::env::temp_dir().join(format!("obs-rs-hybride-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let url = dir.join("essai.mp4").to_string_lossy().into_owned();
        let (format, muxer) = container("hybrid_mp4", "");
        let spec = Spec {
            url: url.clone(),
            format,
            muxer,
            video: Some(VideoSpec {
                codec: "libx264".into(),
                width: 64,
                height: 64,
                fps: (30, 1),
                options: vec![opt("preset", "ultrafast")],
                color: obs_platform::encode::ColorSpace::Bt709,
                full_range: false,
                pix_fmt: "yuv420p".into(),
            }),
            audio: vec![],
        };
        let mut w = Writer::open(&bin, &spec).unwrap();
        let img = vec![128u8; 64 * 64 * 4];
        for i in 0..20 {
            w.video(&img, 64, 64, i).unwrap();
        }
        w.finish().unwrap();
        let has_moof = |p: &str| std::fs::read(p).unwrap().windows(4).any(|b| b == b"moof");
        assert!(has_moof(&url));
        // Un repère à 0,5 s : deux chapitres, avec celui du début.
        let mark = crate::markers::Mark { at: 0.5, name: "Beau but".into() };
        assert!(finalize_hybrid(&bin, &url, &[mark]));
        assert!(!has_moof(&url));
        let holds = |p: &str, w: &[u8]| std::fs::read(p).unwrap().windows(w.len()).any(|b| b == w);
        assert!(holds(&url, b"Beau but") && holds(&url, "Démarrer".as_bytes()) && holds(&url, b"chpl"));
        let (_, streams) = obs_platform::encode::probe(&bin, &url).unwrap();
        assert_eq!(streams[0], ("h264".to_owned(), 20));
        // Convertir un fichier à chapitres les garde.
        let mkv = dir.join("essai.mkv").to_string_lossy().into_owned();
        assert!(obs_platform::remux::remux(&bin, &url, &mkv, &mut |_| true));
        assert!(holds(&mkv, b"Beau but"));
        let (_, streams) = obs_platform::encode::probe(&bin, &mkv).unwrap();
        assert_eq!(streams, vec![("h264".to_owned(), 20)]);
        std::fs::remove_file(&mkv).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
