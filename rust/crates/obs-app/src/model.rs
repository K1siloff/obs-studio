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
    pub collection_file: Option<String>,
    pub profile_dir: Option<String>,
}

pub fn current(dir: &Path) -> Current {
    for name in ["user.ini", "global.ini"] {
        if let Ok(c) = Config::open(dir.join(name), OpenType::Existing) {
            let file = c.get_string("Basic", "SceneCollectionFile").map(str::to_owned);
            let profile = c.get_string("Basic", "ProfileDir").map(str::to_owned);
            if file.is_some() || profile.is_some() {
                return Current { collection_file: file, profile_dir: profile };
            }
        }
    }
    Current { collection_file: None, profile_dir: None }
}

/// Les collections de `basic/scenes` (nom de fichier sans extension).
pub fn collections(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(dir.join("basic/scenes"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p)))
        .collect();
    out.sort_by_key(|a| a.0.to_lowercase());
    out
}

/// Réglages utiles du profil.
#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub base: (u32, u32),
    pub output: (u32, u32),
    pub fps: String,
    pub sample_rate: u32,
    pub channels: String,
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
    Some(Profile {
        name: c.get_string("General", "Name").unwrap_or(profile_dir).to_owned(),
        base: (int("Video", "BaseCX", 1920) as u32, int("Video", "BaseCY", 1080) as u32),
        output: (int("Video", "OutputCX", 1920) as u32, int("Video", "OutputCY", 1080) as u32),
        fps,
        sample_rate: int("Audio", "SampleRate", 48000) as u32,
        channels: c.get_string("Audio", "ChannelSetup").unwrap_or("Stereo").to_owned(),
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
}

impl Loaded {
    pub fn load(path: &Path) -> Result<Self, String> {
        let c = SceneCollection::load(path).map_err(|e| e.to_string())?;
        let globals = GLOBAL_AUDIO
            .iter()
            .filter_map(|k| c.data.get_obj(k).map(|d: &Data| (k.to_string(), Source::from_data(d))))
            .collect();
        let mut order = c.scene_order();
        let scenes = c.scenes();
        // Une scène absente de l'ordre enregistré reste affichée, à la fin.
        for (s, _) in &scenes {
            if s.is_scene() && !order.contains(&s.name) {
                order.push(s.name.clone());
            }
        }
        Ok(Self {
            name: c.name().to_owned(),
            base: c.base_canvas(),
            sources: c.sources(),
            current_scene: c.current_program_scene().to_owned(),
            scenes,
            order,
            globals,
        })
    }

    pub fn scene(&self, name: &str) -> Option<&(Source, Scene)> {
        self.scenes.iter().find(|(s, _)| s.name == name && s.is_scene())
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
        "game_capture" | "window_capture" => s.settings.get_bool("capture_audio"),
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
