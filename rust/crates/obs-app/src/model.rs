//! Ce que la fenêtre lit dans le dossier de configuration d'OBS : la
//! collection et le profil en cours (`user.ini`), la liste des
//! collections, les réglages vidéo et audio du profil (`basic.ini`).
//!
//! Rien n'est réécrit, et aucune valeur de réglage d'une source n'est
//! affichée (une adresse de page web peut contenir un jeton).

use obs_config::{Config, OpenType};
use obs_data::Data;
use obs_scene::{Canvas, Scene, SceneCollection, Source};
use std::path::{Path, PathBuf};

/// Les périphériques audio globaux d'une collection, dans l'ordre d'OBS.
pub const GLOBAL_AUDIO: [&str; 6] = [
    "DesktopAudioDevice1",
    "DesktopAudioDevice2",
    "AuxAudioDevice1",
    "AuxAudioDevice2",
    "AuxAudioDevice3",
    "AuxAudioDevice4",
];

/// `%APPDATA%\obs-studio`, ou `OBS_RS_CONFIG` s'il est défini.
pub fn config_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OBS_RS_CONFIG") {
        return Some(PathBuf::from(p));
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from)?;
    let dir = base.join("obs-studio");
    dir.is_dir().then_some(dir)
}

/// Collection et profil choisis dans OBS (`user.ini`, sinon `global.ini`).
pub struct Current {
    /// `SceneCollection` (nom) et `SceneCollectionFile` (fichier).
    pub collection_name: Option<String>,
    pub collection_file: Option<String>,
    pub profile_dir: Option<String>,
}

pub fn current(dir: &Path) -> Current {
    for name in ["user.ini", "global.ini"] {
        if let Ok(c) = Config::open(dir.join(name), OpenType::Existing) {
            let file = c.get_string("Basic", "SceneCollectionFile").map(str::to_owned);
            let name = c.get_string("Basic", "SceneCollection").map(str::to_owned);
            let profile = c.get_string("Basic", "ProfileDir").map(str::to_owned);
            if file.is_some() || profile.is_some() {
                return Current { collection_name: name, collection_file: file, profile_dir: profile };
            }
        }
    }
    Current { collection_name: None, collection_file: None, profile_dir: None }
}

/// Réglages utiles du profil.
#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub base: (u32, u32),
    pub output: (u32, u32),
    pub fps: String,
    /// Fréquence d'images en fraction (`GetConfigFPS`).
    pub fps_frac: (u32, u32),
    /// Blanc SDR en nits (`SdrWhiteLevel`, 300 par défaut).
    pub sdr_white: f32,
    /// Crête HDR nominale en nits (`HdrNominalPeakLevel`, 1 000 par défaut).
    pub hdr_peak: f32,
    pub sample_rate: u32,
    pub channels: String,
    /// Décroissance des vumètres en dB/s (`MeterDecayRate`, rapide par défaut).
    pub meter_decay: f32,
    /// Vumètres en crête vraie (`PeakMeterType` = 1).
    pub true_peak: bool,
    /// Dossier d'enregistrement du mode de sortie choisi.
    pub rec_path: Option<PathBuf>,
    /// Périphérique d'écoute (`[Audio] MonitoringDeviceId`).
    pub monitor_id: String,
    /// Tampon de relecture créé par le gestionnaire de sorties (`RecRB`,
    /// sauf enregistrement sans perte ou sortie FFmpeg personnalisée).
    pub replay_buffer: bool,
    /// Réglages montrés en lecture seule, par groupe : une liste fermée de
    /// clés sans secret. Les jetons de compte que `basic.ini` contient
    /// aussi (`[Twitch]`, `[Auth]`…) ne sont jamais lus ici.
    pub rows: Vec<(&'static str, &'static str, String)>,
}

fn scale_label(v: &str) -> String {
    match v {
        "bilinear" => "Bilinéaire".into(),
        "bicubic" => "Bicubique".into(),
        "lanczos" => "Lanczos".into(),
        "area" => "Zone".into(),
        other => other.into(),
    }
}

/// Nom lisible d'un encodeur (identifiants d'OBS, modes simple et avancé).
fn encoder_label(id: &str) -> String {
    match id {
        "obs_x264" | "x264" => "x264 (logiciel)",
        "obs_nvenc_h264_tex" | "jim_nvenc" | "ffmpeg_nvenc" | "nvenc" => "NVIDIA NVENC H.264",
        "obs_nvenc_hevc_tex" | "jim_hevc_nvenc" | "ffmpeg_hevc_nvenc" | "nvenc_hevc" => "NVIDIA NVENC HEVC",
        "obs_nvenc_av1_tex" | "jim_av1_nvenc" | "nvenc_av1" => "NVIDIA NVENC AV1",
        "h264_texture_amf" | "amd" => "AMD HW H.264",
        "h265_texture_amf" | "amd_hevc" => "AMD HW HEVC",
        "av1_texture_amf" | "amd_av1" => "AMD HW AV1",
        "obs_qsv11" | "obs_qsv11_v2" | "qsv" => "Intel Quick Sync H.264",
        "obs_qsv11_hevc" | "qsv_hevc" => "Intel Quick Sync HEVC",
        "obs_qsv11_av1" | "qsv_av1" => "Intel Quick Sync AV1",
        "ffmpeg_aac" | "CoreAudio_AAC" => "AAC",
        "ffmpeg_opus" => "Opus",
        other => return other.to_owned(),
    }
    .to_owned()
}

/// Nom lisible d'un format d'enregistrement.
fn format_label(id: &str) -> String {
    match id {
        "hybrid_mp4" => "MP4 hybride",
        "hybrid_mov" => "MOV hybride",
        "fragmented_mp4" => "MP4 fragmenté",
        "fragmented_mov" => "MOV fragmenté",
        "mkv" => "Matroska (MKV)",
        "mp4" => "MP4",
        "mov" => "MOV",
        "flv" => "FLV",
        "ts" | "mpegts" => "MPEG-TS",
        "m3u8" => "HLS (m3u8)",
        other => return other.to_owned(),
    }
    .to_owned()
}

fn decay_label(v: f64) -> &'static str {
    if (v - 11.76).abs() < 1e-6 {
        "Moyenne (type I PPM)"
    } else if (v - 8.57).abs() < 1e-6 {
        "Lente (type II PPM)"
    } else {
        "Rapide"
    }
}

/// `GetFPSCommon`
pub(crate) fn fps_common(v: &str) -> (u32, u32) {
    match v {
        "10" => (10, 1),
        "20" => (20, 1),
        "24 NTSC" => (24000, 1001),
        "25 PAL" => (25, 1),
        "29.97" => (30000, 1001),
        "48" => (48, 1),
        "50 PAL" => (50, 1),
        "59.94" => (60000, 1001),
        "60" => (60, 1),
        _ => (30, 1),
    }
}

pub fn profile(dir: &Path, profile_dir: &str) -> Option<Profile> {
    let c = Config::open(dir.join("basic/profiles").join(profile_dir).join("basic.ini"), OpenType::Existing).ok()?;
    let int = |s: &str, k: &str, d: i64| if c.get_string(s, k).is_some() { c.get_int(s, k) } else { d };
    let fps = match int("Video", "FPSType", 0) {
        1 => format!("{} i/s", int("Video", "FPSInt", 30)),
        2 => {
            let (n, d) = (int("Video", "FPSNum", 30), int("Video", "FPSDen", 1).max(1));
            format!("{:.3} i/s", n as f64 / d as f64)
        }
        _ => format!("{} i/s", c.get_string("Video", "FPSCommon").unwrap_or("30")),
    };
    let fps_frac = match int("Video", "FPSType", 0) {
        1 => (int("Video", "FPSInt", 30) as u32, 1),
        2 => (int("Video", "FPSNum", 30) as u32, int("Video", "FPSDen", 1) as u32),
        _ => fps_common(c.get_string("Video", "FPSCommon").unwrap_or("30")),
    };
    let base = (int("Video", "BaseCX", 1920) as u32, int("Video", "BaseCY", 1080) as u32);
    let output = (int("Video", "OutputCX", 1920) as u32, int("Video", "OutputCY", 1080) as u32);
    let sample_rate = int("Audio", "SampleRate", 48000) as u32;
    let channels = c.get_string("Audio", "ChannelSetup").unwrap_or("Stereo").to_owned();
    let decay =
        if c.get_string("Audio", "MeterDecayRate").is_some() { c.get_double("Audio", "MeterDecayRate") } else { 23.53 };
    let true_peak = int("Audio", "PeakMeterType", 0) == 1;
    let text = |s: &str, k: &str, d: &str| c.get_string(s, k).filter(|v| !v.is_empty()).unwrap_or(d).to_owned();

    let advanced = c.get_string("Output", "Mode") == Some("Advanced");
    let rec_path = if advanced {
        if c.get_string("AdvOut", "RecType") == Some("FFmpeg") {
            c.get_string("AdvOut", "FFFilePath")
        } else {
            c.get_string("AdvOut", "RecFilePath")
        }
    } else {
        c.get_string("SimpleOutput", "FilePath")
    }
    .filter(|p| !p.is_empty())
    .map(str::to_owned)
    .or_else(|| Some(crate::settings_output::default_video_path()).filter(|p| !p.is_empty()))
    .map(PathBuf::from);

    let mut rows: Vec<(&'static str, &'static str, String)> = vec![
        ("Vidéo", "Résolution de base (canevas)", format!("{}×{}", base.0, base.1)),
        ("Vidéo", "Résolution de sortie", format!("{}×{}", output.0, output.1)),
        ("Vidéo", "Images par seconde", fps.clone()),
        ("Vidéo", "Filtre de mise à l'échelle", scale_label(&text("Video", "ScaleType", "bicubic"))),
        ("Vidéo", "Format des couleurs", text("Video", "ColorFormat", "NV12")),
        ("Vidéo", "Espace colorimétrique", text("Video", "ColorSpace", "709")),
        (
            "Vidéo",
            "Plage de couleurs",
            if text("Video", "ColorRange", "Partial") == "Full" { "Complète".into() } else { "Limitée".into() },
        ),
        ("Audio", "Fréquence d'échantillonnage", format!("{} kHz", sample_rate as f32 / 1000.0).replace('.', ",")),
        ("Audio", "Canaux", channels.clone()),
        ("Audio", "Décroissance des vumètres", decay_label(decay).into()),
        (
            "Audio",
            "Type de crête",
            if true_peak { "Crête vraie (suréchantillonnée)".into() } else { "Crête échantillon".into() },
        ),
        ("Sortie", "Mode", if advanced { "Avancé".into() } else { "Simple".into() }),
    ];
    if advanced {
        rows.push(("Sortie", "Encodeur de diffusion", encoder_label(&text("AdvOut", "Encoder", "obs_x264"))));
        rows.push(("Sortie", "Type d'enregistrement", text("AdvOut", "RecType", "Standard")));
        let rec = text("AdvOut", "RecEncoder", "none");
        let rec = if rec == "none" { "le même que la diffusion".into() } else { encoder_label(&rec) };
        rows.push(("Sortie", "Encodeur d'enregistrement", rec));
        rows.push(("Sortie", "Format d'enregistrement", format_label(&text("AdvOut", "RecFormat2", "hybrid_mp4"))));
    } else {
        rows.push(("Sortie", "Encodeur de diffusion", encoder_label(&text("SimpleOutput", "StreamEncoder", "x264"))));
        rows.push(("Sortie", "Débit vidéo", format!("{} kb/s", int("SimpleOutput", "VBitrate", 2500))));
        rows.push(("Sortie", "Débit audio", format!("{} kb/s", int("SimpleOutput", "ABitrate", 160))));
        rows.push(("Sortie", "Qualité d'enregistrement", text("SimpleOutput", "RecQuality", "Stream")));
        rows.push((
            "Sortie",
            "Format d'enregistrement",
            format_label(&text("SimpleOutput", "RecFormat2", "hybrid_mp4")),
        ));
    }
    rows.push((
        "Sortie",
        "Dossier d'enregistrement",
        rec_path.as_ref().map_or("non réglé".into(), |p| p.display().to_string()),
    ));

    Some(Profile {
        name: c.get_string("General", "Name").unwrap_or(profile_dir).to_owned(),
        base,
        output,
        fps,
        fps_frac,
        sdr_white: int("Video", "SdrWhiteLevel", 300) as u32 as f32,
        hdr_peak: int("Video", "HdrNominalPeakLevel", 1000) as u32 as f32,
        sample_rate,
        channels,
        meter_decay: decay as f32,
        true_peak,
        rec_path,
        monitor_id: text("Audio", "MonitoringDeviceId", "default"),
        replay_buffer: if advanced {
            c.get_bool("AdvOut", "RecRB") && c.get_string("AdvOut", "RecType") != Some("FFmpeg")
        } else {
            c.get_bool("SimpleOutput", "RecRB") && c.get_string("SimpleOutput", "RecQuality") != Some("Lossless")
        },
        rows,
    })
}

/// Une collection chargée par le moteur.
pub struct Loaded {
    pub name: String,
    pub base: Canvas,
    pub sources: Vec<Source>,
    pub scenes: Vec<(Source, Scene)>,
    pub order: Vec<String>,
    pub current_scene: String,
    pub globals: Vec<(String, Source)>,
    /// Transitions de la collection (en plus de Fondu et Coupure).
    pub transitions: Vec<String>,
    /// Transitions de la collection : nom, type, réglages.
    pub transition_defs: Vec<(String, String, Data)>,
    /// Transition enregistrée et sa durée (ms).
    pub transition: String,
    pub transition_ms: i64,
    /// Canevas de plus (vertical…), chacun avec ses scènes dans l'ordre
    /// du fichier ; leurs scènes ne sont pas dans `order`, comme dans la
    /// liste d'OBS (`obs_enum_scenes` ne voit que le principal).
    pub canvases: Vec<(obs_scene::CanvasInfo, Vec<String>)>,
}

impl Loaded {
    /// Vue de la collection pour l'interface.
    pub fn from_collection(c: &SceneCollection, base: Canvas) -> Self {
        let globals = GLOBAL_AUDIO
            .iter()
            .filter_map(|k| c.data.get_obj(k).map(|d: &Data| (k.to_string(), Source::from_data(d))))
            .collect();
        let scenes = c.scenes_at(base);
        let canvases: Vec<(obs_scene::CanvasInfo, Vec<String>)> = c
            .canvases()
            .into_iter()
            .map(|info| {
                let mine: Vec<String> = scenes
                    .iter()
                    .filter(|(s, _)| s.is_scene() && s.canvas_uuid.as_deref() == Some(info.uuid.as_str()))
                    .map(|(s, _)| s.name.clone())
                    .collect();
                // L'ordre enregistré, puis les scènes qui n'y sont pas.
                let mut names: Vec<String> = info.order.iter().filter(|n| mine.contains(n)).cloned().collect();
                names.extend(mine.into_iter().filter(|n| !info.order.contains(n)));
                (info, names)
            })
            .collect();
        let elsewhere = |name: &String| canvases.iter().any(|(_, names)| names.contains(name));
        let mut order: Vec<String> = c.scene_order().into_iter().filter(|n| !elsewhere(n)).collect();
        // Une scène absente de l'ordre enregistré reste affichée, à la fin.
        for (s, _) in &scenes {
            if s.is_scene() && !order.contains(&s.name) && !elsewhere(&s.name) {
                order.push(s.name.clone());
            }
        }
        // Les groupes sont rangés à part dans le fichier, mais leurs éléments
        // pointent vers eux comme vers une source.
        let mut sources = c.sources();
        sources.extend(c.groups());
        Self {
            name: c.name().to_owned(),
            base,
            sources,
            current_scene: c.current_program_scene().to_owned(),
            transition: c.current_transition().to_owned(),
            transitions: c
                .data
                .get_array("transitions")
                .into_iter()
                .flatten()
                .map(|d| d.get_string("name").to_owned())
                .filter(|n| !n.is_empty())
                .collect(),
            transition_defs: c
                .data
                .get_array("transitions")
                .into_iter()
                .flatten()
                .map(|d| {
                    let settings = d.get_obj("settings").cloned().unwrap_or_else(Data::new);
                    (d.get_string("name").to_owned(), d.get_string("id").to_owned(), settings)
                })
                .filter(|(n, _, _)| !n.is_empty())
                .collect(),
            transition_ms: c.transition_duration(),
            scenes,
            order,
            globals,
            canvases,
        }
    }

    /// Canevas de plus qui porte cette scène, et ses scènes.
    pub fn canvas_of(&self, scene: &str) -> Option<&(obs_scene::CanvasInfo, Vec<String>)> {
        self.canvases.iter().find(|(_, names)| names.iter().any(|n| n == scene))
    }

    /// Canevas de plus par son UUID.
    pub fn canvas(&self, uuid: &str) -> Option<&(obs_scene::CanvasInfo, Vec<String>)> {
        self.canvases.iter().find(|(c, _)| c.uuid == uuid)
    }

    /// Taille du canevas d'une scène (le principal hors canevas de plus).
    pub fn scene_canvas(&self, scene: &str) -> Canvas {
        self.canvas_of(scene).map_or(self.base, |(c, _)| c.size)
    }

    /// `LogScenes` : scènes, sources (masquées, écoute, filtres,
    /// transitions d'affichage) et groupes, pour le journal.
    pub fn log_scenes(&self) -> Vec<String> {
        fn filters(out: &mut Vec<String>, src: &Source, depth: usize) {
            let indent = "    ".repeat(depth);
            for f in &src.filters {
                out.push(format!(
                    "{indent}- filter: '{}' ({}){}",
                    f.name,
                    f.id,
                    if f.enabled { "" } else { " (disabled)" }
                ));
            }
        }
        fn items(l: &Loaded, out: &mut Vec<String>, scene: &Scene, depth: usize) {
            let indent = "    ".repeat(depth);
            for it in &scene.items {
                let src = l
                    .source(&it.source_uuid)
                    .or_else(|| l.scenes.iter().map(|(s, _)| s).find(|s| s.uuid == it.source_uuid));
                let (name, id) = src.map_or((it.name.as_str(), ""), |s| (s.name.as_str(), s.id.as_str()));
                out.push(format!("{indent}- source: '{name}' ({id}){}", if it.visible { "" } else { " (disabled)" }));
                if let Some(s) = src {
                    if s.monitoring_enabled {
                        out.push(format!("    {indent}- monitoring: enabled"));
                    }
                    filters(out, s, depth + 1);
                }
                for (word, t) in [("show", &it.show_transition), ("hide", &it.hide_transition)] {
                    if let Some(t) = &t.transition {
                        out.push(format!("    {indent}- {word}: '{}' ({})", t.name, t.id));
                    }
                }
                if it.is_group
                    && let Some((_, g)) = l.scene_or_group(name)
                {
                    items(l, out, g, depth + 1);
                }
            }
        }
        let dashes = "------------------------------------------------".to_owned();
        let mut out = vec![dashes.clone(), "Loaded scenes:".to_owned()];
        for name in &self.order {
            let Some((src, scene)) = self.scene(name) else { continue };
            out.push(format!("- scene '{}':", src.name));
            items(self, &mut out, scene, 1);
            filters(&mut out, src, 1);
        }
        out.push(dashes);
        out
    }

    pub fn scene(&self, name: &str) -> Option<&(Source, Scene)> {
        self.scenes.iter().find(|(s, _)| s.name == name && s.is_scene())
    }

    /// Scène ou groupe de ce nom.
    pub fn scene_or_group(&self, name: &str) -> Option<&(Source, Scene)> {
        self.scenes.iter().find(|(s, _)| s.name == name)
    }

    /// Nombre de filtres de toute la collection, périphériques audio
    /// globaux compris.
    pub fn filter_count(&self) -> usize {
        self.sources.iter().chain(self.globals.iter().map(|(_, s)| s)).map(|s| s.filters.len()).sum()
    }

    pub fn source(&self, uuid: &str) -> Option<&Source> {
        self.sources.iter().find(|s| s.uuid == uuid)
    }

    /// Sources utilisées par une scène, scènes imbriquées comprises
    /// (chacune une fois, dans l'ordre de la liste d'OBS : du haut vers le bas).
    pub fn sources_in_scene(&self, name: &str) -> Vec<&Source> {
        let mut out: Vec<&Source> = Vec::new();
        let mut stack = vec![name.to_owned()];
        let mut seen = Vec::new();
        while let Some(n) = stack.pop() {
            if seen.contains(&n) {
                continue;
            }
            seen.push(n.clone());
            let Some((_, scene)) = self.scenes.iter().find(|(s, _)| s.name == n) else { continue };
            for item in scene.items.iter().rev() {
                let Some(src) = self.source(&item.source_uuid) else { continue };
                if src.is_scene() || src.is_group() {
                    stack.push(src.name.clone());
                } else if !out.iter().any(|s| s.uuid == src.uuid) {
                    out.push(src);
                }
            }
        }
        out
    }
}

/// La source envoie-t-elle de l'audio ? (`OBS_SOURCE_AUDIO` et, pour les
/// captures et le navigateur, l'option qui l'active.)
pub fn has_audio(s: &Source) -> bool {
    match s.id.as_str() {
        "wasapi_input_capture"
        | "wasapi_output_capture"
        | "wasapi_process_output_capture"
        | "ffmpeg_source"
        | "vlc_source"
        | "coreaudio_input_capture"
        | "coreaudio_output_capture"
        | "pulse_input_capture"
        | "pulse_output_capture"
        | "alsa_input_capture" => true,
        "browser_source" => s.settings.get_bool("reroute_audio"),
        // `obs_source_audio_active` : faux quand l'activation n'a pas de son.
        "dshow_input" => crate::dshow_source::audio_active(&s.uuid),
        "game_capture" | "window_capture" => s.settings.get_bool("capture_audio"),
        // « Audio » de « Source Clone » ; la tranche n'apparaît que si la
        // cible a du son (`App::clone_audio_target`).
        crate::source_clone::ID => s.settings.get_bool("audio"),
        crate::replay_source::ID => true,
        _ => false,
    }
}

/// Nom lisible d'un type de source.
pub fn type_label(id: &str) -> &'static str {
    match id {
        "scene" => "Scène",
        "group" => "Groupe",
        "game_capture" => "Capture de jeu",
        "window_capture" => "Capture de fenêtre",
        "monitor_capture" => "Capture d'écran",
        "browser_source" => "Navigateur",
        "image_source" => "Image",
        "slideshow" | "slideshow_v2" => "Diaporama",
        crate::source_clone::ID => crate::source_clone::NAME,
        crate::gradient_source::ID => crate::gradient_source::NAME,
        crate::replay_source::ID => crate::replay_source::NAME,
        crate::downstream_keyer::OUTPUT_ID => crate::downstream_keyer::OUTPUT_NAME,
        crate::stroke_glow::STROKE_SOURCE => crate::stroke_glow::STROKE_NAME,
        crate::stroke_glow::GLOW_SOURCE => crate::stroke_glow::GLOW_NAME,
        crate::stroke_glow::SHADOW_SOURCE => crate::stroke_glow::SHADOW_NAME,
        "dshow_input" => "Périphérique vidéo",
        "wasapi_input_capture" => "Entrée audio",
        "wasapi_output_capture" => "Sortie audio (bureau)",
        "wasapi_process_output_capture" => "Audio d'une application",
        "ffmpeg_source" => "Média",
        "vlc_source" => "Liste de lecture VLC",
        "color_source" | "color_source_v2" | "color_source_v3" => "Couleur",
        "text_gdiplus" | "text_gdiplus_v2" | "text_gdiplus_v3" | "text_ft2_source" | "text_ft2_source_v2" => "Texte",
        _ => "Autre",
    }
}
