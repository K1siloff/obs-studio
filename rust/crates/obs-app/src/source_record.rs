//! Filtre « Source Record » d'Exeldro (Source Record 0.5.0,
//! `source-record.c`) : enregistre, garde en relecture ou diffuse une source
//! ou une scène à part, avec ses filtres, à sa taille et avec son propre son,
//! pendant que le programme suit son cours. Le filtre laisse passer l'image
//! telle quelle ; ses sorties ont leurs encodeurs, leur cible GPU et, sans
//! « Autre son », leur piste du mixeur ([`crate::mixbus::Bus::set_lane`]).

use crate::App;
use crate::model::Loaded;
use crate::outputs::{self, Canvas, RecPlan, Recording, Split};
use crate::replay::{ReplayBuffer, ReplayPlan};
use crate::scene_hotkeys::RecordOp;
use crate::streaming::{StreamPlan, Streaming};
use eframe::egui;
use obs_data::Data;
use obs_platform::encode::{AudioSpec, Spec, VideoSpec};
use obs_properties::{ComboFormat, ComboType, GroupType, PathType, Properties, PropertyContainer, TextType};
use obs_scene::Source;
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const ID: &str = "source_record_filter";
/// `source_record_filter_get_name`
pub const NAME: &str = "Source Record";
/// `obs_websocket_register_vendor`
pub const VENDOR: &str = "source-record";

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/source-record.1285/\">Source Record</a> (0.5.0) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

const MODE_NONE: i64 = 0;
const MODE_ALWAYS: i64 = 1;
const MODE_STREAMING: i64 = 2;
const MODE_RECORDING: i64 = 3;
const MODE_STREAMING_OR_RECORDING: i64 = 4;
const MODE_VIRTUAL_CAMERA: i64 = 5;

const TRACK_ALL: i64 = -1;
const TRACK_CUSTOM: i64 = -2;

/// Essais de démarrage avant d'abandonner jusqu'au prochain réglage changé.
const MAX_FAILURES: u32 = 10;

/// Ce que `source_record_filter_defaults` lit dans le profil.
#[derive(Clone, Debug)]
struct ProfileDefaults {
    path: String,
    filename: String,
    rec_format: String,
    encoder: String,
}

static DEFAULTS: Mutex<Option<ProfileDefaults>> = Mutex::new(None);

fn profile_defaults() -> ProfileDefaults {
    DEFAULTS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or(ProfileDefaults {
        path: String::new(),
        filename: "%CCYY-%MM-%DD %hh-%mm-%ss".into(),
        rec_format: "hybrid_mp4".into(),
        encoder: "x264".into(),
    })
}

impl ProfileDefaults {
    fn load(c: &obs_config::Config) -> Self {
        let st = |s: &str, k: &str, d: &str| c.get_string(s, k).filter(|v| !v.is_empty()).unwrap_or(d).to_owned();
        let adv = st("Output", "Mode", "Simple").eq_ignore_ascii_case("Advanced");
        let ffmpeg = adv && st("AdvOut", "RecType", "Standard").eq_ignore_ascii_case("FFmpeg");
        let (section, key) = match (adv, ffmpeg) {
            (true, true) => ("AdvOut", "FFFilePath"),
            (true, false) => ("AdvOut", "RecFilePath"),
            _ => ("SimpleOutput", "FilePath"),
        };
        let encoder = if adv {
            let rec = st("AdvOut", "RecEncoder", "none");
            if rec.eq_ignore_ascii_case("none") { st("AdvOut", "Encoder", "obs_x264") } else { rec }
        } else {
            let quality = st("SimpleOutput", "RecQuality", "Stream");
            if quality.eq_ignore_ascii_case("Stream") {
                st("SimpleOutput", "StreamEncoder", "x264")
            } else if quality.eq_ignore_ascii_case("Lossless") {
                "x264".into()
            } else {
                st("SimpleOutput", "RecEncoder", "x264")
            }
        };
        Self {
            path: st(section, key, &crate::settings_output::default_video_path()),
            filename: st("Output", "FilenameFormatting", "%CCYY-%MM-%DD %hh-%mm-%ss"),
            rec_format: match st(section, "RecFormat2", "hybrid_mp4").as_str() {
                "mpegts" => "ts".into(),
                "hls" => "m3u8".into(),
                f => f.to_owned(),
            },
            encoder,
        }
    }
}

/// `get_encoder_id`
fn encoder_id(name: &str) -> &str {
    match name {
        "" | "x264" | "x264_lowcpu" | "ffmpeg_output" => "obs_x264",
        "qsv" => "obs_qsv11_v2",
        "qsv_av1" => "obs_qsv11_av1",
        "amd" => "h264_texture_amf",
        "amd_hevc" => "h265_texture_amf",
        "amd_av1" => "av1_texture_amf",
        "nvenc" => "obs_nvenc_h264_tex",
        "nvenc_hevc" => "obs_nvenc_hevc_tex",
        "nvenc_av1" => "obs_nvenc_av1_tex",
        id => id,
    }
}

/// Capacités de NVENC, sondées seulement pour un encodeur NVIDIA.
fn caps_of(id: &str) -> crate::encoder_props::NvCaps {
    if id.contains("nvenc") { crate::encoder_props::nvenc_caps().unwrap_or_default() } else { Default::default() }
}

/// `source_record_filter_defaults` et `set_encoder_defaults`.
pub fn defaults(s: &mut Data) {
    let p = profile_defaults();
    s.set_default_string("path", &p.path);
    s.set_default_string("filename_formatting", &p.filename);
    s.set_default_string("replay_filename_formatting", &p.filename);
    s.set_default_string("rec_format", &p.rec_format);
    s.set_default_bool("custom_ffmpeg_output", false);
    s.set_default_string("ff_video_encoder", "prores");
    s.set_default_string("ff_video_settings", "profile=4");
    s.set_default_int("ff_video_bitrate", 10000);
    s.set_default_bool("ff_alpha", true);
    s.set_default_string("ff_audio_encoder", "aac");
    s.set_default_int("ff_audio_bitrate", 160);
    s.set_default_string("ff_audio_settings", "");
    s.set_default_string("ff_muxer_settings", "");
    s.set_default_int("backgroundColor", 0);
    s.set_default_string("encoder", &p.encoder);
    s.set_default_string("audio_encoder", "ffmpeg_aac");
    let id = encoder_id(s.get_string("encoder")).to_owned();
    crate::encoder_props::defaults(&id, &caps_of(&id), s);
    s.set_default_int("audio_bitrate", 128);
    s.set_default_int("replay_duration", 5);
    s.set_default_int("max_size_mb", 2048);
    s.set_default_int("max_time_sec", 15 * 60);
}

/// Ce que les propriétés lisent de l'application.
#[derive(Clone, Debug, Default)]
pub struct PropsCtx {
    /// Encodeurs vidéo que le moteur sait ouvrir (nom, identifiant), puis
    /// audio.
    pub video: Vec<(String, String)>,
    pub audio: Vec<(String, String)>,
    /// Noms des six pistes (« Piste 1 » sans nom).
    pub tracks: Vec<String>,
    /// Sources et scènes qui ont du son.
    pub sources: Vec<String>,
    /// Images par seconde du profil.
    pub fps: f64,
    /// Les autres « Source Record » de la collection.
    pub others: Vec<String>,
    /// Ce que le filtre fait en ce moment.
    pub state: String,
}

fn list<'a>(p: &'a mut Properties, key: &str, label: &str, f: ComboFormat) -> Option<&'a mut obs_properties::Property> {
    p.add_list(key, label, ComboType::List, f)
}

fn modes(p: &mut Properties, key: &str, label: &str) {
    if let Some(l) = list(p, key, label, ComboFormat::Int) {
        for (name, v) in [
            ("Jamais", MODE_NONE),
            ("Toujours", MODE_ALWAYS),
            ("Pendant le stream", MODE_STREAMING),
            ("Pendant l'enregistrement", MODE_RECORDING),
            ("Pendant le stream ou l'enregistrement", MODE_STREAMING_OR_RECORDING),
            ("Avec la caméra virtuelle", MODE_VIRTUAL_CAMERA),
        ] {
            l.list_add_int(name, v);
        }
    }
}

fn int(p: &mut Properties, key: &str, label: &str, (min, max): (i32, i32), suffix: &str) {
    if let Some(x) = p.add_int(key, label, min, max, 1) {
        x.int_set_suffix(Some(suffix));
    }
}

fn help(p: &mut Properties, key: &str, text: &str) {
    if let Some(x) = p.get_mut(key) {
        x.set_long_description(Some(text));
    }
}

/// `source_record_filter_properties`
pub fn properties(s: &Data, ctx: &PropsCtx) -> Properties {
    let mut props = Properties::new();
    if !ctx.state.is_empty() {
        props.add_text("record_state", &ctx.state, TextType::Info);
    }

    let mut g = Properties::new();
    modes(&mut g, "record_mode", "Enregistrer");
    g.add_path("path", "Dossier", PathType::Directory, None, None);
    g.add_text("filename_formatting", "Format du nom de fichier", TextType::Default);
    if let Some(l) = list(&mut g, "rec_format", "Format du fichier", ComboFormat::String) {
        for f in [
            "flv",
            "mp4",
            "hybrid_mp4",
            "hybrid_mov",
            "fragmented_mp4",
            "fragmented_mov",
            "mov",
            "mkv",
            "webm",
            "ts",
            "m3u8",
        ] {
            l.list_add_string(f, f);
        }
    }
    let mut sp = Properties::new();
    int(&mut sp, "max_time_sec", "Durée d'un fichier (0 : sans limite)", (0, 31_536_000), " s");
    int(&mut sp, "max_size_mb", "Taille d'un fichier (0 : sans limite)", (0, 1_073_741_824), " Mo");
    // Le clic est traité par la fenêtre des filtres (`source_record_click`).
    sp.add_button("split_file_now", "Fractionner maintenant", |_, _| false);
    g.add_group("split_file", "Fractionnement automatique du fichier", GroupType::Checkable, sp);
    int(&mut g, "record_max_seconds", "Durée maximale (0 : sans limite)", (0, 31_536_000), " s");
    let mut ff = Properties::new();
    if let Some(l) = list(&mut ff, "ff_video_encoder", "Encodeur vidéo", ComboFormat::String) {
        for (n, v) in [
            ("ProRes 4444", "prores"),
            ("QuickTime Animation (RLE)", "qtrle"),
            ("FFV1 (sans perte)", "ffv1"),
            ("VP9", "libvpx-vp9"),
            ("x264", "libx264"),
            ("ProRes 4444 (prores_ks)", "prores_ks"),
        ] {
            l.list_add_string(n, v);
        }
    }
    help(
        &mut ff,
        "ff_video_encoder",
        "ProRes 4444, QuickTime Animation, FFV1 et VP9 gardent la transparence de la source",
    );
    ff.add_text("ff_video_settings", "Paramètres de l'encodeur vidéo", TextType::Default);
    help(&mut ff, "ff_video_settings", "Options de FFmpeg, « nom=valeur » séparées par des espaces");
    int(&mut ff, "ff_video_bitrate", "Débit vidéo", (0, 100_000_000), " kbps");
    ff.add_bool("ff_alpha", "Garder la transparence");
    help(&mut ff, "ff_alpha", "Le fond de la source reste transparent dans le fichier, sans couleur de fond");
    if let Some(l) = list(&mut ff, "ff_audio_encoder", "Encodeur audio", ComboFormat::String) {
        for (n, v) in [
            ("AAC", "aac"),
            ("Opus", "libopus"),
            ("FLAC", "flac"),
            ("ALAC", "alac"),
            ("PCM 16 bits", "pcm_s16le"),
            ("MP3", "libmp3lame"),
        ] {
            l.list_add_string(n, v);
        }
    }
    int(&mut ff, "ff_audio_bitrate", "Débit audio", (0, 1_000_000), " kbps");
    ff.add_text("ff_audio_settings", "Paramètres de l'encodeur audio", TextType::Default);
    ff.add_text("ff_muxer_settings", "Paramètres du multiplexeur", TextType::Default);
    g.add_group("custom_ffmpeg_output", "Sortie personnalisée (FFmpeg)", GroupType::Checkable, ff);
    props.add_group("record", "Enregistrement", GroupType::Normal, g);

    let mut g = Properties::new();
    int(&mut g, "replay_duration", "Durée", (1, 10000), " s");
    g.add_text("replay_filename_formatting", "Format du nom de fichier", TextType::Default);
    g.add_button("save_replay_now", "Sauvegarder la relecture", |_, _| false);
    props.add_group("replay_buffer", "Tampon de relecture", GroupType::Checkable, g);

    let mut g = Properties::new();
    modes(&mut g, "stream_mode", "Diffuser");
    g.add_text("server", "Serveur", TextType::Default);
    g.add_text("key", "Clé de stream", TextType::Password);
    props.add_group("stream", "Stream", GroupType::Normal, g);

    let mut g = Properties::new();
    g.add_color("backgroundColor", "Couleur de fond");
    props.add_group("background", "Fond", GroupType::Normal, g);

    let mut g = Properties::new();
    let track = |i: usize| ctx.tracks.get(i).cloned().unwrap_or_else(|| format!("Piste {}", i + 1));
    if let Some(l) = list(&mut g, "audio_track", "Piste du mixeur", ComboFormat::Int) {
        l.list_add_int("Aucune (le son de la source)", 0);
        l.list_add_int("Toutes", TRACK_ALL);
        for i in 0..6 {
            l.list_add_int(&track(i), i as i64 + 1);
        }
        l.list_add_int("Au choix", TRACK_CUSTOM);
        l.set_modified_callback(|props, _, s| {
            let on = s.get_int("audio_track") == TRACK_CUSTOM;
            for i in 1..=6 {
                if let Some(p) = props.get_mut(&format!("audio_track_{i}")) {
                    p.set_visible(on);
                }
            }
            true
        });
    }
    for i in 1..=6usize {
        if let Some(p) = g.add_bool(&format!("audio_track_{i}"), &format!("Piste {i}")) {
            p.set_visible(s.get_int("audio_track") == TRACK_CUSTOM);
        }
    }
    if let Some(l) = g.add_list("audio_source", "Source", ComboType::Editable, ComboFormat::String) {
        for n in &ctx.sources {
            l.list_add_string(n, n);
        }
    }
    props.add_group("different_audio", "Autre son", GroupType::Checkable, g);

    let mut g = Properties::new();
    if let Some(l) = g.add_list("resolution", "Résolution", ComboType::Editable, ComboFormat::String) {
        for r in ["640x480", "800x600", "1280x720", "1920x1080", "2560x1440"] {
            l.list_add_string(r, r);
        }
    }
    if let Some(l) = list(&mut g, "scale_type", "Filtre de mise à l'échelle", ComboFormat::Int) {
        for (n, v) in [("Bilinéaire", 3), ("Superficie", 5), ("Bicubique", 2), ("Lanczos", 4)] {
            l.list_add_int(n, v);
        }
    }
    props.add_group("scale", "Mise à l'échelle", GroupType::Checkable, g);

    if let Some(l) = list(&mut props, "frame_rate_divisor", "Images par seconde", ComboFormat::Int) {
        l.list_add_int(&format!("{:.2} i/s", ctx.fps), 0);
        for i in 2..=10 {
            l.list_add_int(&format!("{:.2} i/s (/{i})", ctx.fps / i as f64), i);
        }
    }
    if let Some(l) = list(&mut props, "encoder", "Encodeur vidéo", ComboFormat::String) {
        for (n, v) in &ctx.video {
            l.list_add_string(n, v);
        }
    }
    if let Some(l) = list(&mut props, "audio_encoder", "Encodeur audio", ComboFormat::String) {
        for (n, v) in &ctx.audio {
            l.list_add_string(n, v);
        }
    }
    // `encoder_changed` : les réglages de l'encodeur choisi, gardés dans
    // ceux du filtre.
    let id = encoder_id(s.get_string("encoder"));
    if let Some(p) = crate::encoder_props::properties(id, &caps_of(id)) {
        let name =
            ctx.video.iter().find(|(_, v)| v == s.get_string("encoder")).map_or("Encodeur vidéo", |(n, _)| n.as_str());
        props.add_group("encoder_group", name, GroupType::Normal, p);
    }
    let mut g = Properties::new();
    int(&mut g, "audio_bitrate", "Débit", (32, 1024), " kbps");
    props.add_group("audio_encoder_group", "Son", GroupType::Normal, g);
    if !ctx.others.is_empty() {
        props.add_text("others", &format!("Autres filtres Source Record :\n{}", ctx.others.join("\n")), TextType::Info);
    }
    props.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    props
}

/// `strip_ffmpeg_option` et réglages ajoutés par `start_file_output`.
fn ffmpeg_video_options(encoder: &str, text: &str) -> Vec<(String, String)> {
    let mut o = outputs::parse_options(text);
    o.retain(|(k, _)| k != "pix_fmt");
    let has = |o: &[(String, String)], k: &str| o.iter().any(|(n, _)| n == k);
    if matches!(encoder, "prores" | "prores_ks") {
        if !has(&o, "profile") {
            o.push(("profile".into(), "4".into()));
        }
    } else if text.trim() == "profile=4" {
        // Réglage par défaut de ProRes, resté pour un autre encodeur.
        o.retain(|(k, _)| k != "profile");
    }
    if !has(&o, "threads") {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let n = if cores >= 8 {
            4
        } else if cores >= 4 {
            2
        } else {
            1
        };
        o.push(("threads".into(), n.to_string()));
    }
    o
}

/// Format de pixels que `ffmpeg_output` choisit pour l'encodeur.
fn ffmpeg_pix_fmt(encoder: &str, alpha: bool) -> &'static str {
    match (encoder, alpha) {
        ("prores" | "prores_ks", true) => "yuva444p10le",
        ("prores" | "prores_ks", false) => "yuv444p10le",
        ("qtrle", true) => "argb",
        ("qtrle", false) => "rgb24",
        ("ffv1", true) => "bgra",
        ("libvpx-vp9", true) => "yuva420p",
        _ => "yuv420p",
    }
}

/// `get_ffmpeg_format_name`
fn ffmpeg_format(format: &str) -> &str {
    match format {
        "mkv" => "matroska",
        "ts" => "mpegts",
        "m3u8" => "hls",
        "hybrid_mp4" | "fragmented_mp4" => "mp4",
        "hybrid_mov" | "fragmented_mov" => "mov",
        f => f,
    }
}

/// Le mode demande-t-il la sortie ?
fn wanted(mode: i64, streaming: bool, recording: bool, vcam: bool) -> bool {
    match mode {
        MODE_ALWAYS => true,
        MODE_STREAMING => streaming,
        MODE_RECORDING => recording,
        MODE_STREAMING_OR_RECORDING => streaming || recording,
        MODE_VIRTUAL_CAMERA => vcam,
        _ => false,
    }
}

/// `get_view_format_settings` : sortie avec transparence.
fn alpha(s: &Data) -> bool {
    s.get_bool("custom_ffmpeg_output") && s.get_bool("ff_alpha")
}

/// Source et tout ce qu'elle montre (`obs_source_enum_active_tree`).
fn audio_tree(l: &Loaded, uuid: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut stack = vec![uuid.to_owned()];
    while let Some(u) = stack.pop() {
        if !out.insert(u.clone()) {
            continue;
        }
        let Some(src) = l.source(&u) else { continue };
        if (src.is_scene() || src.is_group())
            && let Some((_, sc)) = l.scene_or_group(&src.name)
        {
            stack.extend(sc.items.iter().filter(|i| i.visible).map(|i| i.source_uuid.clone()));
        }
    }
    out
}

/// Plan commun aux sorties d'un filtre.
struct Base {
    size: (u32, u32),
    canvas: Canvas,
    video: VideoSpec,
    encoder: String,
    keyint: i64,
    scale_type: i64,
    mixes: Vec<usize>,
    audio: Vec<AudioSpec>,
}

impl Base {
    /// `update_encoder` : encodeurs, taille, cadence et pistes. `size` :
    /// taille paire de la source ; `lane` : sa piste du mixeur.
    fn new(s: &Data, c: &obs_config::Config, fps: (u32, u32), size: (u32, u32), lane: usize) -> Result<Self, String> {
        let mut canvas = Canvas::load(c, fps)?;
        let divisor = s.get_int("frame_rate_divisor");
        if divisor > 1 {
            canvas.fps.1 *= divisor as u32;
        }
        let mut out = size;
        let mut scale_type = canvas.scale_type;
        if s.get_bool("scale") {
            if let Some(r) = outputs::res_of(s.get_string("resolution")) {
                out = (r.0 + r.0 % 2, r.1 + r.1 % 2);
            }
            if s.get_int("scale_type") > 0 {
                scale_type = s.get_int("scale_type");
            }
        }
        let id = encoder_id(s.get_string("encoder")).to_owned();
        let mut d = s.clone();
        crate::encoder_props::defaults(&id, &caps_of(&id), &mut d);
        let (codec, options) = outputs::video_encoder(&id, &d, canvas.fps)?;
        let track = if s.get_bool("different_audio") { s.get_int("audio_track") } else { 0 };
        let mixes: Vec<usize> = match track {
            TRACK_ALL => (0..6).collect(),
            TRACK_CUSTOM => (0..6).filter(|i| s.get_bool(&format!("audio_track_{}", i + 1))).collect(),
            t @ 1..=6 => vec![t as usize - 1],
            _ => vec![lane],
        };
        let codec_a = outputs::audio_encoder(s.get_string("audio_encoder"))?;
        let audio = mixes
            .iter()
            .map(|&m| AudioSpec {
                codec: codec_a.to_owned(),
                sample_rate: canvas.sample_rate,
                channels: canvas.channels,
                bitrate: s.get_int("audio_bitrate").clamp(32, 1024) as u32,
                title: c.get_string("AdvOut", &format!("Track{}Name", m + 1)).filter(|_| m < 6).unwrap_or("").into(),
                options: Vec::new(),
            })
            .collect();
        Ok(Self {
            size: out,
            video: VideoSpec {
                codec,
                width: out.0,
                height: out.1,
                fps: canvas.fps,
                options,
                color: canvas.color,
                full_range: canvas.full_range,
                pix_fmt: canvas.pix_fmt.to_owned(),
            },
            keyint: d.get_int("keyint_sec"),
            encoder: id,
            scale_type,
            mixes,
            audio,
            canvas,
        })
    }

    /// `start_file_output`
    fn file(mut self, s: &Data) -> Result<RecPlan, String> {
        let format = match s.get_string("rec_format") {
            "" => "hybrid_mp4".to_owned(),
            f => f.to_owned(),
        };
        let custom = s.get_bool("custom_ffmpeg_output");
        let (container, mut muxer) = outputs::container(&format, "");
        let mut fmt = container;
        let mut hybrid = format.starts_with("hybrid_");
        if custom {
            let codec = match s.get_string("ff_video_encoder") {
                "" => "prores".to_owned(),
                e => e.to_owned(),
            };
            let mut options = ffmpeg_video_options(&codec, s.get_string("ff_video_settings"));
            let kbps = s.get_int("ff_video_bitrate");
            if kbps > 0 {
                options.push(("b".into(), (kbps * 1000).to_string()));
            }
            options.push(("g".into(), "120".into()));
            self.video.pix_fmt = ffmpeg_pix_fmt(&codec, s.get_bool("ff_alpha")).to_owned();
            self.video.options = options;
            self.video.codec = codec;
            let track = if s.get_bool("different_audio") { s.get_int("audio_track") } else { 0 };
            let mix = match track {
                t @ 1..=6 => t as usize - 1,
                0 => self.mixes.first().copied().unwrap_or(0),
                _ => 0,
            };
            self.mixes = vec![mix];
            self.audio = vec![AudioSpec {
                codec: match s.get_string("ff_audio_encoder") {
                    "" => "aac".into(),
                    e => e.to_owned(),
                },
                sample_rate: self.canvas.sample_rate,
                channels: self.canvas.channels,
                bitrate: s.get_int("ff_audio_bitrate").max(0) as u32,
                title: String::new(),
                options: outputs::parse_options(s.get_string("ff_audio_settings")),
            }];
            hybrid = false;
            fmt = Some(ffmpeg_format(&format).to_owned());
            muxer = if format.starts_with("fragmented_") {
                "movflags=+frag_keyframe+empty_moov+default_base_moof".into()
            } else {
                String::new()
            };
            let more = s.get_string("ff_muxer_settings");
            if !more.is_empty() {
                muxer = format!("{muxer} {more}").trim().to_owned();
            }
        }
        let dir = s.get_string("path").to_owned();
        if dir.is_empty() {
            return Err(outputs::bad_path());
        }
        // `ensure_directory`
        let _ = std::fs::create_dir_all(&dir);
        let filename = s.get_string("filename_formatting").to_owned();
        let url = crate::rec_names::output_filename(&dir, &format, false, false, &filename, &self.canvas.names())
            .ok_or_else(outputs::bad_path)?;
        let split = s.get_bool("split_file").then(|| {
            let t = s.get_int("max_time_sec").max(0) as u64;
            let b = s.get_int("max_size_mb").max(0) as u64;
            Split::Auto { time: (t > 0).then(|| Duration::from_secs(t)), size: (b > 0).then(|| b * 1024 * 1024) }
        });
        Ok(RecPlan {
            spec: Spec { url, format: fmt, muxer, video: Some(self.video), audio: self.audio },
            size: self.size,
            scale_type: self.scale_type,
            mixes: self.mixes,
            pausable: true,
            remux: None,
            split,
            naming: Some((dir, format, false, false, filename)),
            hybrid,
            canvas: self.canvas,
        })
    }

    /// `start_replay_output`
    fn replay(self, s: &Data) -> Result<ReplayPlan, String> {
        let dir = s.get_string("path").to_owned();
        if dir.is_empty() {
            return Err(outputs::bad_path());
        }
        let format = match s.get_string("rec_format") {
            "" | "hybrid_mp4" => "mp4",
            "hybrid_mov" => "mov",
            f => f,
        };
        let (container, muxer) = outputs::container(format, "");
        let info = self.canvas.names();
        Ok(ReplayPlan {
            dir,
            format: s.get_string("replay_filename_formatting").to_owned(),
            ext: crate::rec_names::format_ext(format),
            no_space: false,
            container,
            muxer,
            max_time: s.get_int("replay_duration").max(1) * 1_000_000,
            max_size: 10_000 * 1024 * 1024,
            info,
            rec: RecPlan {
                spec: Spec {
                    url: String::new(),
                    format: None,
                    muxer: String::new(),
                    video: Some(self.video),
                    audio: self.audio,
                },
                size: self.size,
                scale_type: self.scale_type,
                mixes: self.mixes,
                pausable: false,
                remux: None,
                split: None,
                naming: None,
                hybrid: false,
                canvas: self.canvas,
            },
        })
    }

    /// `start_stream_output`
    fn stream(mut self, s: &Data, name: &str) -> Result<StreamPlan, String> {
        let server = s.get_string("server");
        let lower = server.trim().to_ascii_lowercase();
        let protocol = if lower.contains("whip") {
            "WHIP"
        } else if lower.starts_with("srt") {
            "SRT"
        } else if lower.starts_with("rist") {
            "RIST"
        } else if lower.starts_with("rtmps") {
            "RTMPS"
        } else {
            "RTMP"
        };
        if protocol == "WHIP" {
            // `WHIPService::ApplyEncoderSettings`.
            self.video.options.retain(|(k, _)| k != "bf");
            self.video.options.push(("bf".into(), "0".into()));
            for a in &mut self.audio {
                a.codec = "libopus".into();
            }
        }
        let target = crate::streaming::target(protocol, server, s.get_string("key"), None, self.keyint)?;
        self.audio.truncate(1);
        self.mixes.truncate(1);
        Ok(StreamPlan {
            spec: Spec {
                url: target.url.clone(),
                format: Some(target.format.to_owned()),
                muxer: String::new(),
                video: Some(self.video),
                audio: self.audio,
            },
            target,
            size: self.size,
            scale_type: self.scale_type,
            mixes: self.mixes,
            canvas: self.canvas,
            delay: Duration::ZERO,
            preserve: false,
            reconnect: Some((2, 25)),
            service: name.to_owned(),
            encoder_priority: crate::streaming::sets_priority(&self.encoder),
            extras: Vec::new(),
            vertical: Vec::new(),
            multitrack: None,
            own_video: None,
        })
    }
}

/// Sortie d'un filtre.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Out {
    File,
    Replay,
    Stream,
}

/// `struct source_record_filter_context`
struct Inst {
    parent: String,
    uuid: String,
    name: String,
    enabled: bool,
    /// Réglages tels qu'écrits, puis complétés des valeurs par défaut.
    raw: Data,
    s: Data,
    rec: Option<Recording>,
    replay: Option<ReplayBuffer>,
    stream: Option<Streaming>,
    /// Taille de la source et transparence au départ des sorties.
    size: (u32, u32),
    alpha: bool,
    /// Piste du mixeur.
    lane: Option<usize>,
    failures: u32,
    /// Prochain essai d'une sortie qui n'a pas pu partir.
    retry: Option<Instant>,
    restart: bool,
    replay_duration: i64,
}

impl Inst {
    fn active(&self) -> bool {
        self.rec.is_some() || self.replay.is_some() || self.stream.is_some()
    }

    /// Cible GPU d'une sortie.
    fn key(&self, o: Out) -> String {
        format!("{}:{o:?}", self.uuid)
    }
}

/// Encodeurs d'une liste : nom, identifiant.
type Encoders = Vec<(String, String)>;

/// Les filtres « Source Record » de la collection.
#[derive(Default)]
pub(crate) struct Records {
    list: Vec<Inst>,
    /// Streams arrêtés dont l'envoi se termine.
    ending: Vec<Streaming>,
    /// Raccourcis pressés, boutons cliqués.
    pub(crate) pending: Vec<(String, RecordOp)>,
    main_paused: bool,
    /// Scènes et sources à entendre alors qu'elles ne sont pas montrées.
    heard: Vec<String>,
    defaults_at: Option<Instant>,
    encoders: Option<(Encoders, Encoders)>,
}

impl Records {
    /// (enregistre, en pause) d'un filtre, pour ses raccourcis.
    pub(crate) fn state(&self, uuid: &str) -> (bool, bool) {
        self.list
            .iter()
            .find(|i| i.uuid == uuid)
            .and_then(|i| i.rec.as_ref())
            .map_or((false, false), |r| (true, r.is_paused()))
    }
}

impl App {
    /// Un filtre « Source Record » enregistre, diffuse ou garde une
    /// relecture.
    pub(crate) fn source_record_active(&self) -> bool {
        self.records.list.iter().any(Inst::active)
    }

    /// Sources (uuid) dont le son doit être capté pour un « Source
    /// Record », même hors du programme (`obs_source_inc_showing`).
    pub(crate) fn source_record_heard(&self) -> &[String] {
        &self.records.heard
    }

    /// Filtres de la collection : (source, filtre).
    fn record_list(&self) -> Vec<(String, Source)> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        l.sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .flat_map(|s| s.filters.iter().filter(|f| f.id == ID).map(|f| (s.uuid.clone(), f.clone())))
            .collect()
    }

    /// Valeurs par défaut du profil, relues de temps en temps.
    fn record_defaults(&mut self) {
        if self.records.defaults_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.records.defaults_at = Some(Instant::now());
        if let Some(c) =
            self.profile_ini().and_then(|p| obs_config::Config::open(p, obs_config::OpenType::Existing).ok())
        {
            *DEFAULTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(ProfileDefaults::load(&c));
        }
    }

    /// Ce que les propriétés du filtre `uuid` affichent.
    pub(crate) fn source_record_props(&mut self, uuid: &str) -> PropsCtx {
        self.record_defaults();
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        if self.records.encoders.is_none() {
            let e = crate::encoders::Encoders::load(self.dir.as_deref());
            let works = |id: &str| {
                let mut d = Data::new();
                crate::encoder_props::defaults(id, &Default::default(), &mut d);
                outputs::video_encoder(id, &d, (30, 1)).is_ok()
            };
            let mut video: Vec<(String, String)> = vec![("Logiciel (x264)".into(), "x264".into())];
            for (n, v) in [
                ("Matériel (NVENC, H.264)", "nvenc"),
                ("Matériel (NVENC, AV1)", "nvenc_av1"),
                ("Matériel (NVENC, HEVC)", "nvenc_hevc"),
                ("Matériel (AMD, H.264)", "amd"),
                ("Matériel (AMD, HEVC)", "amd_hevc"),
                ("Matériel (AMD, AV1)", "amd_av1"),
                ("Matériel (QSV, H.264)", "qsv"),
                ("Matériel (QSV, AV1)", "qsv_av1"),
            ] {
                if e.available(encoder_id(v)) && works(encoder_id(v)) {
                    video.push((n.into(), v.into()));
                }
            }
            video.extend(e.video().filter(|x| works(&x.id)).map(|x| (x.name.clone(), x.id.clone())));
            let mut audio: Vec<(String, String)> = e
                .audio()
                .filter(|x| outputs::audio_encoder(&x.id).is_ok())
                .map(|x| (x.name.clone(), x.id.clone()))
                .collect();
            if !audio.iter().any(|(_, v)| v == "ffmpeg_aac") {
                audio.insert(0, ("FFmpeg AAC".into(), "ffmpeg_aac".into()));
            }
            self.records.encoders = Some((video, audio));
        }
        let (video, audio) = self.records.encoders.clone().unwrap_or_default();
        let ini = self.profile_ini().and_then(|p| obs_config::Config::open(p, obs_config::OpenType::Existing).ok());
        let tracks = (1..=6)
            .map(|i| {
                ini.as_ref()
                    .and_then(|c| c.get_string("AdvOut", &format!("Track{i}Name")).filter(|n| !n.is_empty()))
                    .map_or_else(|| format!("Piste {i}"), str::to_owned)
            })
            .collect();
        let mut sources = Vec::new();
        let mut others = Vec::new();
        if let Ok(l) = &self.loaded {
            sources = l
                .globals
                .iter()
                .map(|(_, s)| s)
                .chain(l.sources.iter().filter(|s| s.is_scene() || s.is_group() || crate::model::has_audio(s)))
                .map(|s| s.name.clone())
                .collect();
            for (p, f) in self.record_list() {
                if f.uuid != uuid {
                    let parent = l.source(&p).map(|s| s.name.clone()).unwrap_or_default();
                    others.push(format!("{parent} - {}", f.name));
                }
            }
        }
        PropsCtx {
            video,
            audio,
            tracks,
            sources,
            fps: f64::from(fps.0) / f64::from(fps.1.max(1)),
            others,
            state: self.source_record_state(uuid),
        }
    }

    /// Ce que fait un filtre en ce moment, en clair.
    pub(crate) fn source_record_state(&self, uuid: &str) -> String {
        let Some(i) = self.records.list.iter().find(|i| i.uuid == uuid) else { return String::new() };
        let mut out = Vec::new();
        if let Some(r) = &i.rec {
            let files = r.stats.files.lock().unwrap_or_else(|e| e.into_inner());
            let file = files.last().map_or("", String::as_str);
            out.push(if r.is_paused() {
                format!("Enregistrement en pause : {file}")
            } else {
                format!("Enregistre dans {file}")
            });
        }
        if i.replay.is_some() {
            out.push("Tampon de relecture en marche".into());
        }
        if let Some(st) = &i.stream {
            out.push(match st.stats.state() {
                Some(crate::streaming::State::Live) => "Diffuse".into(),
                Some(crate::streaming::State::Reconnecting { attempt, .. }) => format!("Reconnexion ({attempt})"),
                _ => "Connexion au serveur…".into(),
            });
        }
        out.join("\n")
    }

    /// Bouton des propriétés.
    pub(crate) fn source_record_click(&mut self, filter: &str, key: &str) {
        let op = match key {
            "split_file_now" => RecordOp::Split,
            "save_replay_now" => RecordOp::SaveReplay,
            _ => return,
        };
        self.records.pending.push((filter.to_owned(), op));
    }

    /// `obs_source_update` du filtre, sans étape d'annulation.
    fn record_edit(&mut self, parent: &str, filter: &str, f: impl FnOnce(&mut Source)) {
        let changed = self.doc.as_mut().is_some_and(|d| {
            d.edit_source_quiet(parent, |s| {
                if let Some(x) = s.filters.iter_mut().find(|x| x.uuid == filter) {
                    f(x);
                }
            })
        });
        if changed {
            self.refresh();
        }
    }

    fn record_parent_name(&self, i: usize) -> String {
        let p = &self.records.list[i].parent;
        self.loaded.as_ref().ok().and_then(|l| l.source(p)).map(|s| s.name.clone()).unwrap_or_default()
    }

    /// Chaque image : filtres suivis, sorties ouvertes et fermées selon
    /// leur mode, images rendues.
    pub(crate) fn source_record_tick(&mut self, ctx: &egui::Context) {
        let found = self.record_list();
        self.records.ending.retain(|s| !s.finished());
        if found.is_empty() && self.records.list.is_empty() {
            self.records.pending.clear();
            self.records.heard.clear();
            return;
        }
        self.record_defaults();
        let mut hotkeys = false;
        // Filtres retirés : leurs sorties s'arrêtent (`..._filter_remove`).
        for k in (0..self.records.list.len()).rev() {
            let (p, u) = (&self.records.list[k].parent, &self.records.list[k].uuid);
            if !found.iter().any(|(fp, f)| fp == p && f.uuid == *u) {
                self.record_stop_all(k);
                self.record_free(k);
                self.records.list.remove(k);
                hotkeys = true;
            }
        }
        for (parent, f) in &found {
            let merged = || {
                let mut d = f.settings.clone();
                defaults(&mut d);
                d
            };
            match self.records.list.iter_mut().find(|i| i.uuid == f.uuid) {
                Some(i) => {
                    i.name.clone_from(&f.name);
                    hotkeys |= i.enabled != f.enabled;
                    i.enabled = f.enabled;
                    if i.raw != f.settings {
                        i.s = merged();
                        i.raw = f.settings.clone();
                        i.failures = 0;
                        i.retry = None;
                        if let Some(r) = i.replay.as_mut()
                            && r.plan.format != i.s.get_string("replay_filename_formatting")
                        {
                            r.set_format(i.s.get_string("replay_filename_formatting"));
                        }
                    }
                }
                None => {
                    hotkeys = true;
                    let s = merged();
                    self.records.list.push(Inst {
                        parent: parent.clone(),
                        uuid: f.uuid.clone(),
                        name: f.name.clone(),
                        enabled: f.enabled,
                        raw: f.settings.clone(),
                        s,
                        rec: None,
                        replay: None,
                        stream: None,
                        size: (0, 0),
                        alpha: false,
                        lane: None,
                        failures: 0,
                        retry: None,
                        restart: false,
                        replay_duration: 0,
                    });
                }
            }
        }
        for (filter, op) in std::mem::take(&mut self.records.pending) {
            hotkeys |= self.record_op(&filter, op);
        }
        // `OBS_FRONTEND_EVENT_RECORDING_PAUSED`, `_UNPAUSED`.
        let paused = self.rec_ui.rec.as_ref().is_some_and(Recording::is_paused);
        if paused != self.records.main_paused {
            self.records.main_paused = paused;
            for r in self.records.list.iter_mut().filter_map(|i| i.rec.as_mut()) {
                r.set_paused(paused);
            }
            hotkeys = true;
        }
        let streaming = self.stream_ui.stream.as_ref().is_some_and(|s| !s.stopping);
        let (recording, vcam) = (self.recording_active(), self.vcam_active());
        for k in 0..self.records.list.len() {
            hotkeys |= self.record_step(k, streaming, recording, vcam);
        }
        // `remove_after_record`
        for k in (0..self.records.list.len()).rev() {
            let i = &self.records.list[k];
            if i.s.get_bool("remove_after_record")
                && !i.active()
                && i.s.get_int("record_mode") == MODE_NONE
                && !i.s.get_bool("replay_buffer")
                && i.size != (0, 0)
            {
                let (p, u) = (i.parent.clone(), i.uuid.clone());
                if let Some(d) = self.doc.as_mut()
                    && d.edit_source_quiet(&p, |s| s.filters.retain(|f| f.uuid != u))
                {
                    self.refresh();
                }
            }
        }
        self.record_lanes();
        if hotkeys {
            self.freeze_hotkeys();
        }
        if self.source_record_active() {
            ctx.request_repaint_after(Duration::from_millis(4));
        }
    }

    /// Raccourci ou bouton ; vrai si l'état vu par les raccourcis change.
    fn record_op(&mut self, filter: &str, op: RecordOp) -> bool {
        let Some(k) = self.records.list.iter().position(|i| i.uuid == filter) else { return false };
        let i = &mut self.records.list[k];
        match op {
            RecordOp::Enable | RecordOp::Disable => {
                let on = op == RecordOp::Enable;
                let (p, u) = (i.parent.clone(), i.uuid.clone());
                self.record_edit(&p, &u, |f| f.enabled = on);
            }
            RecordOp::Pause | RecordOp::Unpause => match i.rec.as_mut() {
                Some(r) => r.set_paused(op == RecordOp::Pause),
                None => return false,
            },
            RecordOp::Split => {
                if let Some(r) = &i.rec {
                    r.split();
                }
            }
            RecordOp::SaveReplay => match &i.replay {
                Some(r) => r.save(),
                None => {
                    let name = i.name.clone();
                    self.notify(format!("« {name} » : le tampon de relecture n'est pas en marche"));
                }
            },
        }
        true
    }

    /// `source_record_filter_tick` d'un filtre.
    fn record_step(&mut self, k: usize, streaming: bool, recording: bool, vcam: bool) -> bool {
        let mut changed = false;
        let i = &mut self.records.list[k];
        if i.restart || (i.active() && i.alpha != alpha(&i.s)) {
            i.restart = false;
            self.record_stop_all(k);
            changed = true;
        }
        let i = &self.records.list[k];
        let on = |mode: &str| i.enabled && wanted(i.s.get_int(mode), streaming, recording, vcam);
        let want = [
            (Out::File, on("record_mode"), i.rec.is_some()),
            (Out::Replay, i.enabled && i.s.get_bool("replay_buffer"), i.replay.is_some()),
            (Out::Stream, on("stream_mode"), i.stream.is_some()),
        ];
        for (o, yes, is) in want {
            if is && !yes {
                self.record_stop(k, o);
                changed = true;
            } else if yes && !is {
                let i = &self.records.list[k];
                if i.failures < MAX_FAILURES && i.retry.is_none_or(|t| Instant::now() >= t) {
                    changed |= self.record_start(k, o);
                }
            }
        }
        // Durée du tampon changée : il repart.
        let i = &self.records.list[k];
        if i.replay.is_some() && i.replay_duration != i.s.get_int("replay_duration") {
            self.record_stop(k, Out::Replay);
        }
        self.record_frames(k);
        // Écriture en erreur, stream tombé.
        if self.records.list[k].rec.as_ref().is_some_and(Recording::failed) {
            self.record_stop(k, Out::File);
            self.record_failed(k);
            changed = true;
        }
        if self.records.list[k].replay.as_ref().is_some_and(ReplayBuffer::finished) {
            self.record_stop(k, Out::Replay);
            self.record_failed(k);
        }
        if self.records.list[k].stream.as_ref().is_some_and(Streaming::finished)
            && let Some(s) = self.records.list[k].stream.take()
        {
            let name = self.records.list[k].name.clone();
            if let Some((_, e)) = s.join() {
                self.notify(format!("« {name} » : la diffusion s'est arrêtée ({e})"));
            }
            self.record_failed(k);
        }
        // Relectures sauvegardées (`source_record_replay_saved`).
        let saved = self.records.list[k]
            .replay
            .as_ref()
            .map(|r| std::mem::take(&mut *r.stats.saved.lock().unwrap_or_else(|e| e.into_inner())))
            .unwrap_or_default();
        for path in saved {
            let source = self.record_parent_name(k);
            let filter = self.records.list[k].name.clone();
            let v = serde_json::json!({"vendorName": VENDOR, "eventType": "replay_buffer_saved",
                "eventData": {"path": path, "filter": filter, "source": source}});
            if let Some(s) = &self.ws {
                s.broadcast(crate::ws_server::sub::VENDORS, "VendorEvent", Some(v));
            }
            self.notify(format!("Relecture de « {source} » sauvegardée dans '{path}'"));
        }
        // `record_max_seconds`
        let i = &self.records.list[k];
        let max = i.s.get_int("record_max_seconds");
        if max > 0
            && let Some(r) = &i.rec
        {
            let (n, d) = r.plan.canvas.fps;
            let frames = r.stats.frames.load(std::sync::atomic::Ordering::Relaxed);
            if frames * u64::from(d) >= max as u64 * u64::from(n) {
                let (p, u) = (i.parent.clone(), i.uuid.clone());
                self.record_edit(&p, &u, |f| f.settings.set_int("record_mode", MODE_NONE));
            }
        }
        changed
    }

    /// Une sortie est tombée : nouvel essai deux secondes plus tard.
    fn record_failed(&mut self, k: usize) {
        let i = &mut self.records.list[k];
        i.failures += 1;
        i.retry = Some(Instant::now() + Duration::from_secs(2));
        if i.failures == MAX_FAILURES {
            log::error!("Source Record: could not start the output of '{}'. Check its settings.", i.name);
        }
    }

    /// Images dues des sorties d'un filtre, relectures, taille de la source
    /// suivie.
    fn record_frames(&mut self, k: usize) {
        let (Ok(l), Some(v)) = (&self.loaded, self.video.as_mut()) else { return };
        let i = &mut self.records.list[k];
        if !i.active() {
            return;
        }
        let (parent, base) = (i.parent.clone(), i.size);
        let back = (!i.alpha).then(|| i.s.get_int("backgroundColor") as u32);
        let keys = [i.key(Out::File), i.key(Out::Replay), i.key(Out::Stream)];
        let mut now = None;
        let mut draw = |v: &mut crate::video::Video, key: &str, out: (u32, u32), scale: i64| {
            let (rb, size) = v.source_frame(l, key, &parent, back, base, out, scale);
            now = size.or(now);
            rb
        };
        if let Some(r) = i.rec.as_mut() {
            if let Some(pts) = r.frame_due() {
                let rb = draw(v, &keys[0], r.plan.size, r.plan.scale_type);
                r.push_frame(rb, pts);
            }
            r.flush(|rb, w| v.output_read(rb, w), false);
        }
        if let Some(r) = i.replay.as_mut() {
            if let Some(pts) = r.frame_due() {
                let rb = draw(v, &keys[1], r.plan.rec.size, r.plan.rec.scale_type);
                r.push_frame(rb, pts);
            }
            r.flush(|rb, w| v.output_read(rb, w), false);
        }
        if let Some(s) = i.stream.as_mut() {
            if let Some(pts) = s.frame_due() {
                let rb = draw(v, &keys[2], s.plan.size, s.plan.scale_type);
                s.push_frame(rb, pts);
            }
            if !s.stopping {
                s.flush(|rb, w| v.output_read(rb, w), false);
            }
        }
        // Source à une autre taille : les sorties repartent à la sienne.
        if let Some((w, h)) = now
            && w > 0
            && h > 0
            && even((w, h)) != i.size
        {
            i.restart = true;
        }
    }

    /// Piste du mixeur du filtre, prise à sa première sortie.
    fn record_lane(&mut self, k: usize) -> usize {
        if let Some(n) = self.records.list[k].lane {
            return n;
        }
        let n = crate::mixbus::global().take_lane();
        self.records.list[k].lane = Some(n);
        n
    }

    /// Ce que chaque piste de « Source Record » fait entendre : la source
    /// du filtre, ou celle choisie par « Autre son ».
    fn record_lanes(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let mut heard = Vec::new();
        for i in self.records.list.iter().filter(|i| i.active()) {
            let Some(lane) = i.lane else { continue };
            let chosen = if i.s.get_bool("different_audio") {
                let name = i.s.get_string("audio_source");
                (!name.is_empty())
                    .then(|| l.sources.iter().chain(l.globals.iter().map(|(_, g)| g)).find(|s| s.name == name))
                    .flatten()
                    .map(|s| s.uuid.clone())
            } else {
                None
            };
            let root = chosen.unwrap_or_else(|| i.parent.clone());
            let tree = audio_tree(l, &root);
            for u in &tree {
                if !heard.contains(u) {
                    heard.push(u.clone());
                }
            }
            crate::mixbus::global().set_lane(lane, tree);
        }
        heard.sort();
        if heard != self.records.heard {
            self.records.heard = heard;
            self.rebuild_strips();
        }
    }

    /// Ouvre une sortie d'un filtre ; vrai si elle est partie.
    fn record_start(&mut self, k: usize, o: Out) -> bool {
        let size = {
            let (Ok(l), Some(v)) = (&self.loaded, self.video.as_mut()) else { return false };
            let i = &self.records.list[k];
            if i.active() {
                i.size
            } else {
                match v.record_size(l, &i.parent) {
                    Some((w, h)) if w > 0 && h > 0 => even((w, h)),
                    // Source sans image : plus tard.
                    _ => {
                        self.records.list[k].retry = Some(Instant::now() + Duration::from_millis(250));
                        return false;
                    }
                }
            }
        };
        let lane = self.record_lane(k);
        self.records.list[k].size = size;
        let a = alpha(&self.records.list[k].s);
        self.records.list[k].alpha = a;
        match self.record_open(k, o, size, lane) {
            Ok(()) => {
                self.records.list[k].retry = None;
                // Le son est capté dès la première image.
                self.record_lanes();
                true
            }
            Err(e) => {
                let first = self.records.list[k].failures == 0;
                let source = self.record_parent_name(k);
                self.record_failed(k);
                log::warn!("Source Record: output of '{source}' failed to start: {e}");
                if first {
                    let what = match o {
                        Out::File => "l'enregistrement",
                        Out::Replay => "le tampon de relecture",
                        Out::Stream => "la diffusion",
                    };
                    self.notify(format!("Source Record : {what} de « {source} » n'a pas pu démarrer : {e}"));
                }
                false
            }
        }
    }

    fn record_open(&mut self, k: usize, o: Out, size: (u32, u32), lane: usize) -> Result<(), String> {
        let ini = self.profile_ini().ok_or("aucun profil chargé")?;
        let c = obs_config::Config::open(&ini, obs_config::OpenType::Existing)
            .map_err(|e| format!("profil illisible : {e}"))?;
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        let bin = outputs::bin_dir().ok_or("OBS Studio introuvable : ses DLL FFmpeg servent à encoder")?;
        let main_paused = self.records.main_paused;
        let source = self.record_parent_name(k);
        let i = &mut self.records.list[k];
        let base = Base::new(&i.s, &c, fps, size, lane)?;
        crate::mixbus::global().set_lane(lane, HashSet::new());
        match o {
            Out::File => {
                let mut r = Recording::start(base.file(&i.s)?, &bin)?;
                log::info!("[Source Record] '{source}' recording to '{}'", r.plan.spec.url);
                r.set_paused(main_paused && i.s.get_int("record_mode") != MODE_ALWAYS);
                i.rec = Some(r);
            }
            Out::Replay => {
                i.replay_duration = i.s.get_int("replay_duration");
                i.replay = Some(ReplayBuffer::start(base.replay(&i.s)?, &bin)?);
                log::info!("[Source Record] '{source}' replay buffer started");
            }
            Out::Stream => {
                let s = Streaming::start(base.stream(&i.s, &i.name)?, &bin)?;
                log::info!("[Source Record] '{source}' streaming ({})", s.plan.target.protocol);
                i.stream = Some(s);
            }
        }
        Ok(())
    }

    /// Ferme une sortie d'un filtre.
    fn record_stop(&mut self, k: usize, o: Out) {
        let source = self.record_parent_name(k);
        let i = &mut self.records.list[k];
        let key = i.key(o);
        match o {
            Out::File => {
                let Some(rec) = i.rec.take() else { return };
                let first = rec.plan.spec.url.clone();
                let res = match self.video.as_ref() {
                    Some(v) => rec.stop(|r, w| v.output_read(r, w)),
                    None => rec.stop(|_, _| None),
                };
                match res.error {
                    Some(e) => self.notify(format!("Source Record : erreur de l'enregistrement de « {source} » : {e}")),
                    None => {
                        let last = res.files.last().cloned().unwrap_or(first);
                        log::info!("[Source Record] '{source}' recording stopped");
                        self.notify(format!("Enregistrement de « {source} » sauvegardé dans '{last}'"));
                    }
                }
            }
            Out::Replay => {
                let Some(r) = i.replay.take() else { return };
                if let Some(e) = r.stop() {
                    self.notify(format!("Source Record : erreur du tampon de relecture de « {source} » : {e}"));
                }
            }
            Out::Stream => {
                let Some(mut s) = i.stream.take() else { return };
                match self.video.as_ref() {
                    Some(v) => s.request_stop(|r, w| v.output_read(r, w), true),
                    None => s.request_stop(|_, _| None, true),
                }
                self.records.ending.push(s);
            }
        }
        if let Some(v) = self.video.as_mut() {
            v.drop_record(&key);
        }
    }

    fn record_stop_all(&mut self, k: usize) {
        for o in [Out::File, Out::Replay, Out::Stream] {
            self.record_stop(k, o);
        }
    }

    fn record_free(&mut self, k: usize) {
        if let Some(n) = self.records.list[k].lane.take() {
            crate::mixbus::global().free_lane(n);
        }
    }

    /// Fermeture ou changement de collection : toutes les sorties
    /// s'arrêtent, les fichiers sont terminés.
    pub(crate) fn source_record_stop(&mut self) {
        for k in 0..self.records.list.len() {
            self.record_stop_all(k);
            self.record_free(k);
        }
        self.records = Records::default();
    }

    /// Requêtes d'obs-websocket du module (« source-record »).
    pub(crate) fn source_record_vendor(&mut self, kind: &str, data: &Data) -> Option<Data> {
        const KINDS: [&str; 11] = [
            "record_start",
            "record_pause",
            "record_unpause",
            "record_split",
            "record_add_chapter",
            "record_stop",
            "replay_buffer_start",
            "replay_buffer_stop",
            "replay_buffer_save",
            "stream_start",
            "stream_stop",
        ];
        if !KINDS.contains(&kind) {
            return None;
        }
        let mut resp = Data::new();
        let name = data.get_string("source");
        let targets: Vec<String> = match &self.loaded {
            Ok(l) if !name.is_empty() => {
                l.sources
                    .iter()
                    .chain(l.globals.iter().map(|(_, g)| g))
                    .find(|s| s.name == name)
                    .map(|s| s.uuid.clone())
            }
            .into_iter()
            .collect(),
            _ => {
                let mut v: Vec<String> = Vec::new();
                for (p, _) in self.record_list() {
                    if !v.contains(&p) {
                        v.push(p);
                    }
                }
                v
            }
        };
        if targets.is_empty() {
            resp.set_string("error", if name.is_empty() { "no source found" } else { "source not found" });
            resp.set_bool("success", false);
            return Some(resp);
        }
        let mut success = true;
        for t in targets {
            if let Err(e) = self.source_record_request(kind, &t, data) {
                success = false;
                resp.set_string("error", &e);
            }
        }
        resp.set_bool("success", success);
        Some(resp)
    }

    /// `get_source_record_filter` puis la demande.
    fn source_record_request(&mut self, kind: &str, parent: &str, data: &Data) -> Result<(), String> {
        let start = kind.ends_with("_start");
        let wanted = data.get_string("filter").to_owned();
        let src = self.doc.as_ref().and_then(|d| d.source_by_uuid(parent)).ok_or("source not found")?;
        let filter = if wanted.is_empty() {
            match src.filters.iter().find(|f| f.id == ID) {
                Some(f) => f.uuid.clone(),
                None if !start => return Err("failed to find filter".into()),
                None => {
                    // `remove_after_record` : le filtre créé par la demande
                    // part avec son enregistrement.
                    let fmt = match data.get_string("filename") {
                        "" => profile_defaults().filename,
                        f => f.to_owned(),
                    };
                    let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
                    let base = self.loaded.as_ref().map_or((1920, 1080), |l| (l.base.width, l.base.height));
                    let name = crate::rec_names::generate(
                        "",
                        true,
                        &fmt,
                        &chrono::Local::now(),
                        &obs_platform::system::time_zone_name(),
                        &crate::rec_names::NameInfo { fps, base, output: base, format: "NV12".into() },
                    );
                    let name = name.trim_end_matches('.').to_owned();
                    let d = self.doc.as_mut().ok_or("failed to create filter")?;
                    let uuid = d.add_filter(parent, ID, ID, &name).ok_or("failed to create filter")?;
                    self.record_edit(parent, &uuid, |f| f.settings.set_bool("remove_after_record", true));
                    uuid
                }
            }
        } else {
            match src.filters.iter().find(|f| f.name == wanted) {
                None => return Err("filter not found".into()),
                Some(f) if f.id != ID => return Err("filter is not source record filter".into()),
                Some(f) => f.uuid.clone(),
            }
        };
        let k = self.records.list.iter().position(|i| i.uuid == filter);
        let filename = data.get_string("filename").to_owned();
        // Une demande de départ sur un filtre déjà en marche le relance.
        if start
            && let Some(k) = k
            && self.records.list[k].active()
        {
            let i = &self.records.list[k];
            let key = if kind == "record_start" { "filename_formatting" } else { "replay_filename_formatting" };
            let now = i.s.get_string(key);
            let other = !filename.is_empty() && (filename.contains('%') || filename != now);
            if !wanted.is_empty() || other || (filename.is_empty() && kind != "stream_start" && now.contains('%')) {
                self.records.list[k].restart = true;
            }
        }
        match kind {
            "record_start" => {
                let max = data.has_user_value("max_seconds").then(|| data.get_int("max_seconds"));
                self.record_edit(parent, &filter, |f| {
                    f.enabled = true;
                    if !filename.is_empty() {
                        f.settings.set_string("filename_formatting", &filename);
                    }
                    if let Some(m) = max {
                        f.settings.set_int("record_max_seconds", m);
                    }
                    f.settings.set_int("record_mode", MODE_ALWAYS);
                });
            }
            "replay_buffer_start" => self.record_edit(parent, &filter, |f| {
                f.enabled = true;
                if !filename.is_empty() {
                    f.settings.set_string("replay_filename_formatting", &filename);
                }
                f.settings.set_bool("replay_buffer", true);
            }),
            "stream_start" => {
                let (server, key) = (data.get_string("server").to_owned(), data.get_string("key").to_owned());
                self.record_edit(parent, &filter, |f| {
                    f.enabled = true;
                    if !server.is_empty() {
                        f.settings.set_string("server", &server);
                    }
                    if !key.is_empty() {
                        f.settings.set_string("key", &key);
                    }
                    f.settings.set_int("stream_mode", MODE_ALWAYS);
                });
            }
            "record_stop" => {
                self.record_edit(parent, &filter, |f| f.settings.set_int("record_mode", MODE_NONE));
            }
            "replay_buffer_stop" => {
                self.record_edit(parent, &filter, |f| f.settings.set_bool("replay_buffer", false));
            }
            "stream_stop" => {
                self.record_edit(parent, &filter, |f| f.settings.set_int("stream_mode", MODE_NONE));
            }
            _ => {
                let i = k.map(|k| &self.records.list[k]);
                let (op, ok) = match kind {
                    "record_pause" => (RecordOp::Pause, i.is_some_and(|i| i.rec.is_some())),
                    "record_unpause" => (RecordOp::Unpause, i.is_some_and(|i| i.rec.is_some())),
                    "record_split" => (RecordOp::Split, i.is_some_and(|i| i.rec.is_some())),
                    "replay_buffer_save" => (RecordOp::SaveReplay, i.is_some_and(|i| i.replay.is_some())),
                    // Le multiplexeur n'écrit pas de chapitres.
                    _ => return Err("chapter markers are not supported".into()),
                };
                if !ok {
                    return Err("output is not active".into());
                }
                self.records.pending.push((filter, op));
            }
        }
        Ok(())
    }

    /// Fichiers de l'enregistrement en cours (essais).
    #[cfg(test)]
    pub(crate) fn source_record_files(&self, uuid: &str) -> Vec<String> {
        self.records
            .list
            .iter()
            .find(|i| i.uuid == uuid)
            .and_then(|i| i.rec.as_ref())
            .map(|r| r.stats.files.lock().unwrap_or_else(|e| e.into_inner()).clone())
            .unwrap_or_default()
    }
}

/// Taille paire, demandée par les encodeurs.
fn even((w, h): (u32, u32)) -> (u32, u32) {
    (w + w % 2, h + h % 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(path: &std::path::Path) -> Data {
        let mut d = Data::new();
        d.set_string("path", &path.to_string_lossy());
        d.set_string("filename_formatting", "essai");
        d
    }

    fn config() -> (std::path::PathBuf, obs_config::Config) {
        let dir = std::env::temp_dir().join(format!("obs-rs-source-record-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("basic.ini");
        std::fs::write(&ini, "[Output]\nMode=Simple\n[Video]\nBaseCX=1280\nBaseCY=720\n").unwrap();
        let c = obs_config::Config::open(&ini, obs_config::OpenType::Existing).unwrap();
        (dir, c)
    }

    #[test]
    fn modes_de_sortie() {
        assert!(wanted(MODE_ALWAYS, false, false, false));
        assert!(!wanted(MODE_NONE, true, true, true));
        assert!(wanted(MODE_STREAMING, true, false, false) && !wanted(MODE_STREAMING, false, true, true));
        assert!(wanted(MODE_RECORDING, false, true, false) && !wanted(MODE_RECORDING, true, false, true));
        assert!(wanted(MODE_STREAMING_OR_RECORDING, false, true, false));
        assert!(wanted(MODE_VIRTUAL_CAMERA, false, false, true));
    }

    #[test]
    fn plans_de_sortie() {
        let (dir, c) = config();
        let mut s = settings(&dir);
        defaults(&mut s);
        s.set_string("encoder", "x264");
        s.set_string("rec_format", "mkv");
        // Le son de la source : sa piste à elle ; une image sur deux.
        s.set_int("frame_rate_divisor", 2);
        s.set_int("bitrate", 3000);
        s.set_string("rate_control", "CBR");
        let p = Base::new(&s, &c, (60, 1), (640, 360), 7).unwrap().file(&s).unwrap();
        assert_eq!((p.size, p.canvas.fps, p.mixes.as_slice()), ((640, 360), (60, 2), &[7usize][..]));
        let v = p.spec.video.as_ref().unwrap();
        assert_eq!(v.codec, "libx264");
        assert!(v.options.iter().any(|(k, x)| k == "b" && x == "3000000"), "{:?}", v.options);
        assert!(p.spec.url.ends_with("essai.mkv") && p.split.is_none());
        // Pistes du programme, mise à l'échelle, fractionnement.
        s.set_bool("different_audio", true);
        s.set_int("audio_track", TRACK_CUSTOM);
        s.set_bool("audio_track_2", true);
        s.set_bool("audio_track_5", true);
        s.set_bool("scale", true);
        s.set_string("resolution", "321x180");
        s.set_bool("split_file", true);
        s.set_int("max_time_sec", 30);
        s.set_int("max_size_mb", 0);
        let p = Base::new(&s, &c, (60, 1), (640, 360), 7).unwrap().file(&s).unwrap();
        assert_eq!((p.size, p.mixes.as_slice(), p.spec.audio.len()), ((322, 180), &[1usize, 4][..], 2));
        assert_eq!(p.split, Some(Split::Auto { time: Some(Duration::from_secs(30)), size: None }));
        // Sortie FFmpeg : ProRes 4444 avec transparence, une seule piste.
        s.set_bool("custom_ffmpeg_output", true);
        s.set_string("ff_video_settings", "pix_fmt=yuv420p qscale=5");
        s.set_string("rec_format", "mov");
        let p = Base::new(&s, &c, (60, 1), (640, 360), 7).unwrap().file(&s).unwrap();
        let v = p.spec.video.as_ref().unwrap();
        assert_eq!((v.codec.as_str(), v.pix_fmt.as_str()), ("prores", "yuva444p10le"));
        assert!(v.options.iter().any(|(k, x)| k == "profile" && x == "4"));
        assert!(!v.options.iter().any(|(k, _)| k == "pix_fmt"));
        assert_eq!((p.mixes.as_slice(), p.spec.format.as_deref()), (&[0usize][..], Some("mov")));
        assert!(alpha(&s));
        // Relecture : fichier ordinaire, sa durée.
        s.set_string("rec_format", "hybrid_mp4");
        s.set_int("replay_duration", 12);
        let r = Base::new(&s, &c, (60, 1), (640, 360), 7).unwrap().replay(&s).unwrap();
        assert_eq!((r.ext.as_str(), r.max_time), ("mp4", 12_000_000));
        // Diffusion : une piste, adresse et clé.
        s.set_string("server", "rtmp://localhost/live");
        s.set_string("key", "essai");
        let r = Base::new(&s, &c, (60, 1), (640, 360), 7).unwrap().stream(&s, "Source Record").unwrap();
        assert_eq!((r.target.protocol.as_str(), r.mixes.len(), r.spec.audio.len()), ("RTMP", 1, 1));
        s.set_string("server", "");
        assert!(Base::new(&s, &c, (60, 1), (640, 360), 7).unwrap().stream(&s, "x").is_err());
    }

    #[test]
    fn proprietes() {
        let mut s = Data::new();
        defaults(&mut s);
        s.set_string("encoder", "x264");
        let ctx = PropsCtx {
            video: vec![("Logiciel (x264)".into(), "x264".into())],
            fps: 60.0,
            others: vec!["Jeu - Source Record".into()],
            ..Default::default()
        };
        let p = properties(&s, &ctx);
        for k in [
            "record_mode",
            "rec_format",
            "split_file_now",
            "ff_alpha",
            "replay_duration",
            "stream_mode",
            "key",
            "backgroundColor",
            "audio_track_3",
            "resolution",
            "frame_rate_divisor",
            "bitrate",
            "rate_control",
            "audio_bitrate",
            "others",
        ] {
            assert!(p.get(k).is_some(), "{k}");
        }
        let n = p.get("record_mode").and_then(|x| x.list()).map(|l| l.items.len());
        assert_eq!(n, Some(6));
    }
}
