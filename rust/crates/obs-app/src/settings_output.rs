//! Page « Sortie » des paramètres (`LoadOutputSettings`,
//! `SaveOutputSettings`) : mode simple (diffusion, enregistrement, tampon de
//! relecture) et mode avancé (onglets Streaming, Enregistrement, Audio,
//! Tampon de relecture). Les valeurs vont dans `[Output]`, `[SimpleOutput]`
//! et `[AdvOut]` de `basic.ini`.
//!
//! Les encodeurs proposés sont ceux qu'OBS a chargés (voir `encoders`).

use crate::encoder_props::{self, NvCaps};
use crate::encoders::{Encoders, codec_of};
use crate::props::ViewState;
use crate::settings::group;
use crate::settings_general::check;
use crate::settings_stream::StreamForm;
use crate::theme::*;
use eframe::egui::{self, RichText};
use obs_config::Config;
use obs_data::Data;
use obs_platform::ffmpeg::{FfCodec, FfFormat, FfInfo};

/// Formats d'enregistrement (`LoadFormats`) ; HLS n'existe qu'en avancé.
const FORMATS: [(&str, &str); 10] = [
    ("flv", "Flash Video (.flv)"),
    ("mkv", "Vidéo Matroska (.mkv)"),
    ("mp4", "MPEG-4 (.mp4)"),
    ("mov", "QuickTime (.mov)"),
    ("hybrid_mp4", "MP4 hybride (.mp4)"),
    ("hybrid_mov", "MOV hybride (.mov)"),
    ("fragmented_mp4", "MP4 fragmenté (.mp4)"),
    ("fragmented_mov", "MOV fragmenté (.mov)"),
    ("mpegts", "MPEG-TS (.ts)"),
    ("hls", "HLS (.m3u8 + .ts)"),
];

const TT_FRAGMENTED: &str = "enregistre l'enregistrement par morceaux et ne nécessite pas la même finalisation que \
                             les fichiers {} traditionnels.\nCela garantit que le fichier reste lisible même si \
                             l'écriture sur le disque est interrompue, par exemple, suite à un BSOD ou d'une \
                             coupure de courant.\n\nCe format peut ne pas être compatible avec tous les lecteurs et \
                             éditeurs. Utilisez Fichier → Convertir des enregistrements pour convertir le fichier \
                             dans un format plus compatible si nécessaire.";

/// Filtres de mise à l'échelle (`addScaleFilter`, valeurs `OBS_SCALE_*`).
const SCALE_FILTERS: [(i64, &str); 5] = [
    (0, "Désactivé"),
    (3, "Bilinéaire (le plus rapide, mais flou en cas de mise à l'échelle)"),
    (5, "Zone (somme pondérée, 4/6/9 échantillons)"),
    (2, "Bicubique (mise à l'échelle avec netteté accentuée, 16 échantillons)"),
    (4, "Lanczos (mise à l'échelle avec netteté accentuée, 36 échantillons)"),
];

const QUALITIES: [(&str, &str); 4] = [
    ("Stream", "Identique au stream"),
    ("Small", "Haute qualité, taille de fichier moyenne"),
    ("HQ", "Qualité indistinguable, grande taille de fichier"),
    ("Lossless", "Qualité sans perte, énorme taille de fichier"),
];

const SPLIT_TYPES: [&str; 3] = ["Time", "Size", "Manual"];
const SPLIT_LABELS: [&str; 3] =
    ["Fractionner selon la durée", "Fractionner selon la taille", "Ne fractionner que manuellement"];

const USE_STREAM_ENC: &str = "(Utiliser le même encodeur que pour le stream)";

const W_VIDEO_BITRATE: &str = "Attention : le débit vidéo de la diffusion sera réglé à %1, ce qui est la valeur \
                               maximale pour le service de diffusion sélectionné.";
const W_AUDIO_BITRATE: &str = "Attention : le débit audio de la diffusion sera réglé à %1, ce qui est la valeur \
                               maximale pour le service de diffusion sélectionné.";
const W_CANNOT_PAUSE_SIMPLE: &str = "Attention : l'enregistrement ne peut pas être mis en pause si la qualité \
                                     d'enregistrement est configurée sur \"Identique au stream\".";
const W_CANNOT_PAUSE: &str = "Attention : l'enregistrement ne peut pas être mis en pause si l'encodeur \
                              d'enregistrement est configuré sur \"(Utiliser le même encodeur que pour le stream)\"";
const W_INCOMPATIBLE_CONTAINER: &str = "Attention : le format d'enregistrement actuellement sélectionné est \
                                        incompatible avec le(s) encodeur(s) de diffusion actuellement \
                                        sélectionné(s).";
const W_ENCODER: &str = "Attention : enregistrer via un encodeur logiciel avec une qualité autre que celle du \
                         stream sollicitera encore plus le CPU si vous streamez et enregistrez simultanément.";
const W_LOSSLESS: &str = "Avertissement : la qualité sans perte génère des fichiers extrêmement volumineux ! Ce \
                          paramètre peut générer des fichiers de plus de 7 Go d'espace disque par minute à des \
                          résolutions et des fréquences d'images élevées. Il est déconseillé de l'utiliser pour \
                          des enregistrements prolongés, à moins que vous ne disposiez d'un espace disque très \
                          important. Le tampon de relecture n'est pas disponible avec ce paramètre.";
const W_MP4: &str = "Avertissement : les enregistrements sauvegardés en MP4/MOV seront irrécupérables si le fichier \
                     ne peut pas être finalisé (par ex. : en cas de BSOD, pannes de courant, etc.). Si vous voulez \
                     enregistrer plusieurs pistes audio, envisagez d'utiliser le format MKV et à convertir \
                     l'enregistrement en MP4/MOV une fois celui-ci terminé (Fichier → Convertir des \
                     enregistrements)";
const W_CODEC_INCOMPATIBLE: &str = "La sélection de l'encodeur audio ou vidéo a été réinitialisée pour cause \
                                    d'incompatibilité. Veuillez sélectionner un encodeur compatible depuis la liste.";
const W_NO_TRACKS: &str = "Vous devez sélectionner au moins une piste";

/// `ContainerSupportsCodec` (`codec_compat`).
pub(crate) fn container_supports(format: &str, codec: &str) -> bool {
    const MP4: &[&str] = &["h264", "hevc", "av1", "aac", "opus", "alac", "flac", "pcm_s16le", "pcm_s24le", "pcm_f32le"];
    const MOV: &[&str] = &["h264", "hevc", "prores", "aac", "alac", "pcm_s16le", "pcm_s24le", "pcm_f32le"];
    let list: &[&str] = match format {
        "flv" => &["h264", "aac"],
        "mpegts" => &["h264", "hevc", "aac", "opus"],
        "hls" => &["h264", "hevc", "aac"],
        "mp4" | "fragmented_mp4" | "hybrid_mp4" => MP4,
        "mov" | "fragmented_mov" | "hybrid_mov" => MOV,
        "mkv" => return true,
        _ => return false,
    };
    list.contains(&codec)
}

/// `get_simple_output_encoder`.
pub(crate) fn simple_encoder_id(enc: &str, e: &Encoders) -> &'static str {
    match enc {
        "qsv" => "obs_qsv11_v2",
        "qsv_av1" => "obs_qsv11_av1",
        "amd" => "h264_texture_amf",
        "amd_hevc" => "h265_texture_amf",
        "amd_av1" => "av1_texture_amf",
        "nvenc" => {
            if e.available("obs_nvenc_h264_tex") {
                "obs_nvenc_h264_tex"
            } else {
                "ffmpeg_nvenc"
            }
        }
        "nvenc_hevc" => {
            if e.available("obs_nvenc_hevc_tex") {
                "obs_nvenc_hevc_tex"
            } else {
                "ffmpeg_hevc_nvenc"
            }
        }
        "nvenc_av1" => "obs_nvenc_av1_tex",
        _ => "obs_x264",
    }
}

/// Encodeurs du mode simple : identifiant, encodeur dont il dépend
/// (`EncoderAvailable`), libellé ; dans l'ordre d'OBS.
const SIMPLE_HW: [(&str, &str, &str); 8] = [
    ("qsv", "obs_qsv11", "Matériel (QSV, H.264)"),
    ("qsv_av1", "obs_qsv11_av1", "Matériel (QSV, AV1)"),
    ("nvenc", "ffmpeg_nvenc", "Matériel (NVENC, H.264)"),
    ("nvenc_av1", "obs_nvenc_av1_tex", "Matériel (NVENC, AV1)"),
    ("amd_hevc", "h265_texture_amf", "Matériel (AMD, HEVC)"),
    ("nvenc_hevc", "ffmpeg_hevc_nvenc", "Matériel (NVENC, HEVC)"),
    ("amd", "h264_texture_amf", "Matériel (AMD, H.264)"),
    ("amd_av1", "av1_texture_amf", "Matériel (AMD, AV1)"),
];

/// `get_simple_fallback`.
fn simple_fallback(enc: &str) -> &'static str {
    match enc {
        "nvenc_hevc" | "nvenc_av1" => "nvenc",
        "amd_hevc" | "amd_av1" => "amd",
        "qsv_av1" => "qsv",
        _ => "x264",
    }
}

/// `get_adv_fallback`.
fn adv_fallback(enc: &str) -> &'static str {
    match enc {
        "obs_nvenc_hevc_tex" | "obs_nvenc_av1_tex" | "jim_hevc_nvenc" | "jim_av1_nvenc" => "obs_nvenc_h264_tex",
        "h265_texture_amf" | "av1_texture_amf" => "h264_texture_amf",
        "obs_qsv11_av1" => "obs_qsv11",
        _ => "obs_x264",
    }
}

fn simple_label(id: &str) -> &'static str {
    match id {
        "x264" => "Logiciel (x264)",
        "x264_lowcpu" => "Logiciel (pré-réglage x264 \"faible utilisation du CPU\", augmente la taille du fichier)",
        "aac" => "AAC (par défaut)",
        "opus" => "Opus",
        _ => SIMPLE_HW.iter().find(|(i, _, _)| *i == id).map_or("", |(_, _, l)| l),
    }
}

/// Débits des encodeurs audio d'OBS (`bitrate` de 64 à 1024 par pas de 32),
/// limités à 320 hors son surround (`RestrictResetBitrates`).
fn audio_bitrates(surround: bool) -> Vec<i64> {
    (64..=1024).step_by(32).filter(|b| surround || *b <= 320).collect()
}

/// `FindClosestAvailableAudioBitrate`.
fn closest(list: &[i64], bitrate: i64) -> i64 {
    let (mut prev, mut next) = (0, 10000);
    for &v in list {
        if next > v {
            if v == bitrate {
                return bitrate;
            }
            if v < next && v > bitrate {
                next = v;
            }
            if v > prev && v < bitrate {
                prev = v;
            }
        }
    }
    if next != 10000 {
        next
    } else if prev != 0 {
        prev
    } else {
        192
    }
}

/// Valeur chargée puis limitée comme OBS (`FindClosest…` puis
/// `RestrictResetBitrates`).
pub(crate) fn fit_bitrate(raw: i64, surround: bool) -> i64 {
    let b = closest(&audio_bitrates(true), raw);
    let list = audio_bitrates(surround);
    if list.contains(&b) { b } else { closest(&list, 160) }
}

fn res_string(cx: u32, cy: u32) -> String {
    format!("{cx}x{cy}")
}

/// `GetDefaultVideoSavePath` : dossier « Vidéos » de l'utilisateur.
pub(crate) fn default_video_path() -> String {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let hk = RegKey::predef(HKEY_CURRENT_USER);
        let read = |k: &str| hk.open_subkey(k).ok()?.get_value::<String, _>("My Video").ok();
        if let Some(p) = read(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders") {
            let expanded = expand_env(&p);
            if !expanded.contains('%') {
                return expanded;
            }
        }
        if let Some(p) = read(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders") {
            return p;
        }
    }
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).map(|h| format!("{h}\\Videos")).unwrap_or_default()
}

/// `%VARIABLE%` remplacées par leur valeur.
#[cfg(windows)]
fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let name = &after[..j];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Simple {
    pub vbitrate: i64,
    pub stream_enc: String,
    pub stream_aenc: String,
    pub abitrate: i64,
    pub path: String,
    pub no_space: bool,
    pub format: String,
    pub use_advanced: bool,
    pub preset: String,
    pub qsv_preset: String,
    pub nvenc_preset: String,
    pub amd_preset: String,
    pub amd_av1_preset: String,
    pub custom: String,
    pub quality: String,
    pub rec_enc: String,
    pub rec_aenc: String,
    pub mux: String,
    pub rb: bool,
    pub rb_time: i64,
    pub rb_size: i64,
    pub tracks: i64,
    pub vod: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct AdvStream {
    pub encoder: String,
    pub aencoder: String,
    pub rescale_filter: i64,
    pub rescale_res: String,
    pub track: i64,
    pub mixes: i64,
    pub vod: bool,
    pub vod_track: i64,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct AdvRec {
    pub ffmpeg: bool,
    pub path: String,
    pub no_space: bool,
    pub format: String,
    pub encoder: String,
    pub aencoder: String,
    pub rescale_filter: i64,
    pub rescale_res: String,
    pub mux: String,
    pub split: bool,
    pub split_type: usize,
    pub split_time: i64,
    pub split_size: i64,
    pub tracks: i64,
    pub flv_track: i64,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct FFmpeg {
    pub to_file: bool,
    pub path: String,
    pub no_space: bool,
    pub url: String,
    pub mux: String,
    pub vbitrate: i64,
    pub gop: i64,
    pub rescale: bool,
    pub ignore_compat: bool,
    pub rescale_res: String,
    pub vcustom: String,
    pub abitrate: i64,
    pub acustom: String,
    pub mixes: i64,
    /// Format (`FFFormat`, `FFFormatMimeType`) ; vide : format par défaut.
    pub format: String,
    pub mime: String,
    /// Encodeurs (`FFVEncoder` / `FFVEncoderId`…) ; vide et 0 : désactivé.
    pub vencoder: String,
    pub vencoder_id: i64,
    pub aencoder: String,
    pub aencoder_id: i64,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct OutputValues {
    pub advanced: bool,
    pub simple: Simple,
    pub stream: AdvStream,
    pub rec: AdvRec,
    pub ff: FFmpeg,
    pub track_bitrate: [i64; 6],
    pub track_name: [String; 6],
    pub rb: bool,
    pub rb_time: i64,
    pub rb_size: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AdvTab {
    Streaming,
    Recording,
    Audio,
    Replay,
}

pub(crate) struct OutputForm {
    /// Valeurs lues (avec les défauts d'OBS) : ce qui diffère est écrit.
    raw: OutputValues,
    /// Valeurs affichées au chargement (débits ramenés à la liste…).
    pub original: OutputValues,
    pub now: OutputValues,
    pub encoders: Encoders,
    surround: bool,
    /// Résolutions de mise à l'échelle proposées (`ResetDownscales`).
    rescales: Vec<String>,
    /// Mémoire installée, en octets (`os_get_sys_total_size`).
    mem_total: u64,
    pub tab: AdvTab,
    /// Confirmation de la qualité sans perte (`SimpleRecordingQualityLosslessWarning`).
    ask_lossless: bool,
    /// Réglages des encodeurs vidéo (`streamEncoder.json`, `recordEncoder.json`).
    pub stream_props: EncEdit,
    pub rec_props: EncEdit,
    /// Piste de VOD proposée (service Twitch, ou serveur personnalisé
    /// quand `EnableCustomServerVodTrack` est coché) : `UpdateVodTrackSetting`.
    pub vod_offered: bool,
    custom_vod: bool,
    profile_dir: std::path::PathBuf,
    /// Qualité choisie avant « Sans perte », rétablie si on refuse.
    last_quality: String,
    /// Formats et encodeurs du FFmpeg d'OBS (`None` : OBS introuvable).
    pub ff_info: Option<&'static FfInfo>,
    /// Vidéo multipiste activée sur la page Stream (`UpdateMultitrackVideo`).
    pub mtv: bool,
}

/// Réglages d'un encodeur vidéo du mode avancé
/// (`CreateEncoderPropertyView`) : ceux du fichier du profil pour
/// l'encodeur enregistré, vides dès qu'on en choisit un autre.
pub(crate) struct EncEdit {
    /// Encodeur enregistré et réglages lus dans son fichier.
    saved_id: String,
    file: Data,
    /// Encodeur affiché et ses valeurs (celles de l'utilisateur seules).
    id: String,
    pub data: Data,
    /// L'encodeur a changé depuis le chargement : ses réglages sont réécrits.
    reset: bool,
    /// Une propriété a été modifiée.
    pub edited: bool,
    /// Vue pas encore dessinée : ses premières écritures (valeur absente
    /// d'une liste remplacée par le premier élément) viennent de la
    /// construction de la vue d'OBS, pas de l'utilisateur.
    fresh: bool,
    view: ViewState,
}

impl EncEdit {
    fn load(path: &std::path::Path, id: &str) -> Self {
        let file = Data::from_json_file_safe(path, Some("bak")).unwrap_or_default();
        Self {
            data: file.clone(),
            file,
            saved_id: id.to_owned(),
            id: id.to_owned(),
            reset: false,
            edited: false,
            fresh: true,
            view: ViewState::default(),
        }
    }

    /// Suit l'encodeur choisi (`on_advOutEncoder_currentIndexChanged`) :
    /// l'encodeur enregistré reprend son fichier, un autre repart de zéro.
    fn sync(&mut self, id: &str) {
        if self.id != id {
            self.id = id.to_owned();
            self.data = if id == self.saved_id { self.file.clone() } else { Data::new() };
            self.reset = true;
            self.edited = false;
            self.fresh = true;
            self.view = ViewState::default();
        }
    }

    fn changed(&self) -> bool {
        self.reset || self.edited
    }

    /// Réglages effectifs : valeurs de l'utilisateur sur les défauts.
    pub(crate) fn effective(&self, caps: &NvCaps) -> Data {
        let mut s = self.data.clone();
        encoder_props::defaults(&self.id, caps, &mut s);
        s
    }

    /// `bitrate` et `rate_control` effectifs.
    fn rate(&self, caps: &NvCaps) -> (i64, String) {
        if encoder_props::ported(&self.id) {
            let e = self.effective(caps);
            return (e.get_int("bitrate"), e.get_string("rate_control").to_owned());
        }
        let (mut b, rc) = crate::encoders::default_rate(&self.id);
        let mut rc = rc.to_owned();
        if self.data.has_user_value("bitrate") {
            b = self.data.get_int("bitrate");
        }
        if self.data.has_user_value("rate_control") {
            self.data.get_string("rate_control").clone_into(&mut rc);
        }
        (b, rc)
    }

    /// `WriteJsonData` : réglages enregistrés quand ils ont changé.
    fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if self.reset || (self.edited && self.data != self.file) {
            self.data.save_json_safe(path, "tmp", Some("bak"))?;
        }
        Ok(())
    }
}

impl OutputForm {
    pub fn load(
        c: &Config,
        profile_dir: &std::path::Path,
        encoders: Encoders,
        base: (u32, u32),
        output: (u32, u32),
        custom_vod: bool,
    ) -> Self {
        let get = |s: &str, k: &str| c.get_string(s, k).map(str::to_owned);
        let st = |s: &str, k: &str, d: &str| get(s, k).unwrap_or_else(|| d.to_owned());
        let int = |s: &str, k: &str, d: i64| if c.get_string(s, k).is_some() { c.get_int(s, k) } else { d };
        let b = |s: &str, k: &str, d: bool| if c.get_string(s, k).is_some() { c.get_bool(s, k) } else { d };
        let video_path = default_video_path();
        // `InitBasicConfigDefaults2`.
        let nv = encoders.available("ffmpeg_nvenc");
        let simple_default = if nv { "nvenc" } else { "x264" };
        let aac_default = if encoders.available("CoreAudio_AAC") {
            "CoreAudio_AAC"
        } else if encoders.available("libfdk_aac") {
            "libfdk_aac"
        } else {
            "ffmpeg_aac"
        };
        let surround = matches!(c.get_string("Audio", "ChannelSetup"), Some("2.1" | "4.0" | "4.1" | "5.1" | "7.1"));
        let raw = OutputValues {
            advanced: c.get_string("Output", "Mode").is_some_and(|m| m.eq_ignore_ascii_case("Advanced")),
            simple: Simple {
                vbitrate: int("SimpleOutput", "VBitrate", 6000),
                stream_enc: st("SimpleOutput", "StreamEncoder", simple_default),
                stream_aenc: st("SimpleOutput", "StreamAudioEncoder", "aac"),
                abitrate: int("SimpleOutput", "ABitrate", 160),
                path: st("SimpleOutput", "FilePath", &video_path),
                no_space: b("SimpleOutput", "FileNameWithoutSpace", false),
                format: st("SimpleOutput", "RecFormat2", "hybrid_mp4"),
                use_advanced: b("SimpleOutput", "UseAdvanced", false),
                preset: st("SimpleOutput", "Preset", "veryfast"),
                qsv_preset: st("SimpleOutput", "QSVPreset", ""),
                nvenc_preset: st("SimpleOutput", "NVENCPreset2", "p5"),
                amd_preset: st("SimpleOutput", "AMDPreset", ""),
                amd_av1_preset: st("SimpleOutput", "AMDAV1Preset", ""),
                custom: st("SimpleOutput", "x264Settings", ""),
                quality: st("SimpleOutput", "RecQuality", "Stream"),
                rec_enc: st("SimpleOutput", "RecEncoder", simple_default),
                rec_aenc: st("SimpleOutput", "RecAudioEncoder", "aac"),
                mux: st("SimpleOutput", "MuxerCustom", ""),
                rb: b("SimpleOutput", "RecRB", false),
                rb_time: int("SimpleOutput", "RecRBTime", 20),
                rb_size: int("SimpleOutput", "RecRBSize", 512),
                tracks: int("SimpleOutput", "RecTracks", 1),
                vod: b("SimpleOutput", "VodTrackEnabled", false),
            },
            stream: AdvStream {
                encoder: st("AdvOut", "Encoder", "obs_x264"),
                aencoder: st("AdvOut", "AudioEncoder", aac_default),
                rescale_filter: int("AdvOut", "RescaleFilter", 0),
                rescale_res: st("AdvOut", "RescaleRes", ""),
                track: int("AdvOut", "TrackIndex", 1),
                mixes: int("AdvOut", "StreamMultiTrackAudioMixes", 1),
                vod: b("AdvOut", "VodTrackEnabled", false),
                vod_track: int("AdvOut", "VodTrackIndex", 2),
            },
            rec: AdvRec {
                ffmpeg: c.get_string("AdvOut", "RecType").is_some_and(|t| t.eq_ignore_ascii_case("FFmpeg")),
                path: st("AdvOut", "RecFilePath", &video_path),
                no_space: b("AdvOut", "RecFileNameWithoutSpace", false),
                format: st("AdvOut", "RecFormat2", "hybrid_mp4"),
                encoder: st("AdvOut", "RecEncoder", "none"),
                aencoder: st("AdvOut", "RecAudioEncoder", aac_default),
                rescale_filter: int("AdvOut", "RecRescaleFilter", 0),
                rescale_res: st("AdvOut", "RecRescaleRes", ""),
                mux: st("AdvOut", "RecMuxerCustom", ""),
                split: b("AdvOut", "RecSplitFile", false),
                split_type: match get("AdvOut", "RecSplitFileType").map(|t| t.to_ascii_lowercase()).as_deref() {
                    Some("size") => 1,
                    Some("manual") => 2,
                    _ => 0,
                },
                split_time: int("AdvOut", "RecSplitFileTime", 15),
                split_size: int("AdvOut", "RecSplitFileSize", 2048),
                tracks: int("AdvOut", "RecTracks", 1),
                flv_track: int("AdvOut", "FLVTrack", 1),
            },
            ff: FFmpeg {
                to_file: b("AdvOut", "FFOutputToFile", true),
                path: st("AdvOut", "FFFilePath", &video_path),
                no_space: b("AdvOut", "FFFileNameWithoutSpace", false),
                url: st("AdvOut", "FFURL", ""),
                mux: st("AdvOut", "FFMCustom", ""),
                vbitrate: int("AdvOut", "FFVBitrate", 6000),
                gop: int("AdvOut", "FFVGOPSize", 250),
                rescale: b("AdvOut", "FFRescale", false),
                ignore_compat: b("AdvOut", "FFIgnoreCompat", false),
                rescale_res: st("AdvOut", "FFRescaleRes", ""),
                vcustom: st("AdvOut", "FFVCustom", ""),
                abitrate: int("AdvOut", "FFABitrate", 160),
                acustom: st("AdvOut", "FFACustom", ""),
                mixes: int("AdvOut", "FFAudioMixes", 1),
                format: st("AdvOut", "FFFormat", ""),
                mime: st("AdvOut", "FFFormatMimeType", ""),
                vencoder: st("AdvOut", "FFVEncoder", ""),
                vencoder_id: int("AdvOut", "FFVEncoderId", 0),
                aencoder: st("AdvOut", "FFAEncoder", ""),
                aencoder_id: int("AdvOut", "FFAEncoderId", 0),
            },
            track_bitrate: std::array::from_fn(|i| int("AdvOut", &format!("Track{}Bitrate", i + 1), 160)),
            track_name: std::array::from_fn(|i| st("AdvOut", &format!("Track{}Name", i + 1), "")),
            rb: b("AdvOut", "RecRB", false),
            rb_time: int("AdvOut", "RecRBTime", 20),
            rb_size: int("AdvOut", "RecRBSize", 512),
        };

        // Ajustements du chargement d'OBS.
        let mut shown = raw.clone();
        shown.simple.abitrate = fit_bitrate(raw.simple.abitrate, surround);
        for b in &mut shown.track_bitrate {
            *b = fit_bitrate(*b, surround);
        }
        if !QUALITIES.iter().any(|(q, _)| *q == shown.simple.quality) {
            shown.simple.quality = "Stream".into();
        }
        // `ResetDownscales` : résolutions de sortie réduites ; la résolution
        // de base quand rien n'est enregistré.
        let (mut ocx, mut ocy) = output;
        if ocx == 0 || ocy == 0 {
            (ocx, ocy) = base;
        }
        let rescales: Vec<String> = [1.0, 1.25, 1.0 / 0.75, 1.5, 1.0 / 0.6, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0]
            .iter()
            .map(|v| res_string(((ocx as f64 / v) as u32) & !1, ((ocy as f64 / v) as u32) & !1))
            .collect();
        let base_res = res_string(base.0, base.1);
        for r in [&mut shown.stream.rescale_res, &mut shown.rec.rescale_res, &mut shown.ff.rescale_res] {
            if r.is_empty() {
                *r = base_res.clone();
            }
        }
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        let stream_props = EncEdit::load(&profile_dir.join("streamEncoder.json"), &shown.stream.encoder);
        let rec_props = EncEdit::load(&profile_dir.join("recordEncoder.json"), &shown.rec.encoder);
        let mut raw = raw;
        // Les champs de mise à l'échelle préremplis ne comptent pas comme
        // modifiés (OBS ne les enregistre que s'ils sont touchés).
        raw.stream.rescale_res.clone_from(&shown.stream.rescale_res);
        raw.rec.rescale_res.clone_from(&shown.rec.rescale_res);
        raw.ff.rescale_res.clone_from(&shown.ff.rescale_res);
        let mut me = Self {
            raw,
            now: shown.clone(),
            original: shown,
            encoders,
            surround,
            rescales,
            mem_total: sys.total_memory(),
            tab: AdvTab::Streaming,
            ask_lossless: false,
            stream_props,
            rec_props,
            vod_offered: false,
            custom_vod,
            profile_dir: profile_dir.to_owned(),
            last_quality: String::new(),
            ff_info: ff_probe(),
            mtv: false,
        };
        me.adopt_ff();
        me
    }

    /// `WriteJsonData` des deux encodeurs vidéo.
    pub fn save_encoder_files(&mut self) -> std::io::Result<()> {
        self.sync_encoders();
        self.stream_props.save(&self.profile_dir.join("streamEncoder.json"))?;
        if self.now.rec.encoder != "none" {
            self.rec_props.save(&self.profile_dir.join("recordEncoder.json"))?;
        }
        Ok(())
    }

    /// Aligne les réglages d'encodeur sur les encodeurs choisis.
    pub fn sync_encoders(&mut self) {
        self.stream_props.sync(&self.now.stream.encoder);
        self.rec_props.sync(&self.now.rec.encoder);
    }

    /// Débit et contrôle du débit de l'encodeur d'enregistrement
    /// (`AdvReplayBufferChanged`).
    fn rec_rate(&self) -> (i64, String) {
        let caps = encoder_props::nvenc_caps().unwrap_or_default();
        if self.now.rec.encoder == "none" { self.stream_props.rate(&caps) } else { self.rec_props.rate(&caps) }
    }

    /// Choix FFmpeg relus comme OBS au chargement (`SelectFormat`,
    /// `SelectEncoder`) : format inconnu ⇒ format par défaut, encodeur
    /// absent de la liste ⇒ celui par défaut du format.
    pub fn adopt_ff(&mut self) {
        let Some(info) = self.ff_info else { return };
        for v in [&mut self.original, &mut self.now] {
            normalize_ff(info, &mut v.ff);
        }
    }

    /// Débit du stream pour l'estimation du retard (`UpdateStreamDelayEstimate`) :
    /// vidéo + audio en mode simple ; en mode avancé, débit de l'encodeur
    /// et piste audio enregistrée (`TrackIndex` lu dans le profil).
    pub fn delay_kbps(&self) -> i64 {
        if !self.now.advanced {
            return self.now.simple.vbitrate + self.now.simple.abitrate;
        }
        let caps = encoder_props::nvenc_caps().unwrap_or_default();
        let audio = match self.raw.stream.track {
            t @ 1..=6 => self.now.track_bitrate[t as usize - 1],
            _ => 0,
        };
        self.stream_props.rate(&caps).0 + audio
    }

    /// Libellé du remux automatique : « (enregistrer en MKV) » quand
    /// l'enregistrement est en MP4 ou MOV.
    pub fn remux_mkv(&self) -> bool {
        let mp4 = |f: &str| f == "mp4" || f == "mov";
        if self.now.advanced {
            mp4(&self.now.rec.format)
        } else {
            self.now.simple.quality != "Lossless" && mp4(&self.now.simple.format)
        }
    }

    /// Tampon de relecture coché (`UpdateAutomaticReplayBufferCheckboxes`).
    pub fn replay_buffer_on(&self) -> bool {
        if self.now.advanced { self.now.rb } else { self.now.simple.rb }
    }

    /// Plafond de mémoire (75 % de la mémoire installée).
    fn mem_max_mb(&self) -> i64 {
        if self.mem_total > 0 { (self.mem_total * 3 / 4 / 1024 / 1024) as i64 } else { 8192 }
    }

    pub fn any(&self) -> bool {
        self.now != self.original || self.stream_props.changed() || self.rec_props.changed()
    }

    /// Encodeurs vidéo du mode simple pour la diffusion (`ResetEncoders`).
    fn simple_stream_encoders(&self, vcodecs: &[&str]) -> Vec<&'static str> {
        let mut out = vec!["x264"];
        for (id, dep, _) in SIMPLE_HW {
            if self.encoders.available(dep) && codec_of(dep).is_some_and(|c| vcodecs.contains(&c)) {
                out.push(id);
            }
        }
        out
    }

    /// `FillSimpleRecordingValues`.
    fn simple_rec_encoders(&self) -> Vec<&'static str> {
        let mut out = vec!["x264", "x264_lowcpu"];
        for (id, dep, _) in SIMPLE_HW {
            if self.encoders.available(dep) {
                out.push(id);
            }
        }
        out
    }

    fn simple_audio(&self, acodecs: Option<&[&str]>) -> Vec<&'static str> {
        let ok = |id: &str| acodecs.is_none_or(|a| codec_of(id).is_some_and(|c| a.contains(&c)));
        let mut out = Vec::new();
        if ["CoreAudio_AAC", "libfdk_aac", "ffmpeg_aac"].iter().any(|i| self.encoders.available(i) && ok(i)) {
            out.push("aac");
        }
        if self.encoders.available("ffmpeg_opus") && ok("ffmpeg_opus") {
            out.push("opus");
        }
        out
    }

    /// Codec de l'encodeur simple (`aac`/`opus` tels quels).
    fn simple_codec(&self, id: &str) -> Option<&'static str> {
        match id {
            "aac" => Some("aac"),
            "opus" => Some("opus"),
            _ => codec_of(simple_encoder_id(id, &self.encoders)),
        }
    }

    /// Clé et liste du pré-réglage de l'encodeur simple
    /// (`SimpleStreamingEncoderChanged`) : (clé, défaut, [(valeur, libellé)]).
    fn presets(&self) -> (&'static str, &'static str, Vec<(String, String)>) {
        let pairs = |l: &[(&str, &str)]| l.iter().map(|(v, n)| ((*v).to_owned(), (*n).to_owned())).collect();
        match self.now.simple.stream_enc.as_str() {
            "qsv" | "qsv_av1" => (
                "QSVPreset",
                "balanced",
                pairs(&[("speed", "speed"), ("balanced", "balanced"), ("quality", "quality")]),
            ),
            "nvenc" | "nvenc_hevc" | "nvenc_av1" => (
                "NVENCPreset2",
                "default",
                pairs(&[
                    ("p1", "P1 : Le plus rapide (Qualité : Très Mauvaise)"),
                    ("p2", "P2 : Très rapide (Qualité : Mauvaise)"),
                    ("p3", "P3 : Rapide (Qualité : Basse)"),
                    ("p4", "P4 : Moyen (Qualité : Moyenne)"),
                    ("p5", "P5 : Lent (Qualité : Bonne)"),
                    ("p6", "P6 : Très lent (Qualité : Meilleure)"),
                    ("p7", "P7 : Le plus lent (Qualité : Excellente)"),
                ]),
            ),
            "amd" | "amd_hevc" => (
                "AMDPreset",
                "balanced",
                pairs(&[("speed", "Speed"), ("balanced", "Balanced"), ("quality", "Quality")]),
            ),
            "amd_av1" => (
                "AMDAV1Preset",
                "balanced",
                pairs(&[
                    ("speed", "Speed"),
                    ("balanced", "Balanced"),
                    ("quality", "Quality"),
                    ("highQuality", "High Quality"),
                ]),
            ),
            _ => (
                "Preset",
                "veryfast",
                pairs(&[
                    ("ultrafast", "ultrafast (faible utilisation du processeur, qualité la plus basse)"),
                    ("superfast", "superfast"),
                    ("veryfast", "veryfast (par défaut) (utilisation moyenne du processeur, qualité standard)"),
                    ("faster", "faster"),
                    ("fast", "fast (utilisation élevée du processeur, haute qualité)"),
                ]),
            ),
        }
    }

    /// Encodeurs vidéo ou audio du mode avancé, triés par nom (`ResetEncoders`).
    fn adv_encoders(&self, video: bool, codecs: Option<&[&str]>) -> Vec<(String, String)> {
        let list = if video { self.encoders.video().collect::<Vec<_>>() } else { self.encoders.audio().collect() };
        let mut out: Vec<(String, String)> = list
            .into_iter()
            .filter(|e| codecs.is_none_or(|cs| codec_of(&e.id).is_none_or(|c| cs.contains(&c))))
            .map(|e| (e.id.clone(), e.name.clone()))
            .collect();
        out.sort_by(|a, b| a.1.cmp(&b.1));
        out
    }

    /// `get_adv_audio_fallback`.
    fn adv_audio_fallback(&self, enc: &str) -> &'static str {
        if codec_of(enc) == Some("aac") {
            "ffmpeg_opus"
        } else if self.encoders.available("CoreAudio_AAC") {
            "CoreAudio_AAC"
        } else if self.encoders.available("libfdk_aac") {
            "libfdk_aac"
        } else {
            "ffmpeg_aac"
        }
    }

    /// `ServiceAndVCodecCompatible` et `ServiceAndACodecCompatible` : les
    /// encodeurs de diffusion du mode affiché conviennent-ils au service ?
    /// Un encodeur au codec inconnu passe, comme dans les listes.
    pub(crate) fn codecs_ok(&self, vcodecs: &[&str], acodecs: &[&str]) -> (bool, bool) {
        let has = |list: &[&str], c: Option<&str>| c.is_none_or(|c| list.contains(&c));
        if self.now.advanced {
            let s = &self.now.stream;
            (has(vcodecs, codec_of(&s.encoder)), has(acodecs, codec_of(&s.aencoder)))
        } else {
            let s = &self.now.simple;
            (
                has(vcodecs, codec_of(simple_encoder_id(&s.stream_enc, &self.encoders))),
                acodecs.contains(&s.stream_aenc.as_str()),
            )
        }
    }

    /// Noms de `ServiceSupportsCodecCheck` : encodeur vidéo actuel et son
    /// repli, encodeur audio actuel et son repli. En mode simple, le nom
    /// vient des listes affichées (`listed` : codecs du dernier
    /// `ResetEncoders`), vide s'il n'y figure pas.
    pub(crate) fn codec_names(&self, listed: (&[&str], &[&str])) -> [String; 4] {
        if self.now.advanced {
            let name =
                |id: &str| self.encoders.list.iter().find(|e| e.id == id).map_or(String::new(), |e| e.name.clone());
            let s = &self.now.stream;
            [
                name(&s.encoder),
                name(adv_fallback(&s.encoder)),
                name(&s.aencoder),
                name(self.adv_audio_fallback(&s.aencoder)),
            ]
        } else {
            let s = &self.now.simple;
            let video = self.simple_stream_encoders(listed.0);
            let audio = self.simple_audio(Some(listed.1));
            let v = |id: &str| if video.contains(&id) { simple_label(id) } else { "" }.to_owned();
            let a = |id: &str| if audio.contains(&id) { simple_label(id) } else { "" }.to_owned();
            let fb_audio = if s.stream_aenc == "opus" { "AAC" } else { "Opus" };
            [v(&s.stream_enc), v(simple_fallback(&s.stream_enc)), a(&s.stream_aenc), fb_audio.to_owned()]
        }
    }

    /// `ResetEncoders(true)` : listes de diffusion refaites pour les codecs
    /// du service ; un encodeur qui n'y figure plus passe à son repli.
    pub(crate) fn reset_encoders(&mut self, vcodecs: &[&str], acodecs: &[&str]) {
        let video = self.adv_encoders(true, Some(vcodecs));
        let enc = self.now.stream.encoder.clone();
        if !enc.is_empty() && !video.iter().any(|(id, _)| *id == enc) {
            self.now.stream.encoder = adv_fallback(&enc).to_owned();
        }
        let audio = self.adv_encoders(false, Some(acodecs));
        let aenc = self.now.stream.aencoder.clone();
        if !aenc.is_empty() && !audio.iter().any(|(id, _)| *id == aenc) {
            self.now.stream.aencoder = self.adv_audio_fallback(&aenc).to_owned();
        }
        let simple = self.simple_stream_encoders(vcodecs);
        let s = &mut self.now.simple;
        if !s.stream_enc.is_empty() && !simple.contains(&s.stream_enc.as_str()) {
            s.stream_enc = simple_fallback(&s.stream_enc).to_owned();
        }
        let simple_audio = self.simple_audio(Some(acodecs));
        let s = &mut self.now.simple;
        if !s.stream_aenc.is_empty() && !simple_audio.contains(&s.stream_aenc.as_str()) {
            s.stream_aenc = if s.stream_aenc == "opus" { "aac" } else { "opus" }.to_owned();
        }
        self.sync_encoders();
    }

    /// `QueryAllowedToClose` : ce qui empêche d'appliquer.
    pub fn blocker(&self, stream: &StreamForm) -> Option<&'static str> {
        let n = &self.now;
        let (vcodecs, acodecs) = stream.codecs();
        if !n.advanced {
            let s = &n.simple;
            let bad_enc = !self.simple_stream_encoders(&vcodecs).contains(&s.stream_enc.as_str())
                || !self.simple_audio(Some(&acodecs)).contains(&s.stream_aenc.as_str())
                || (s.quality != "Stream"
                    && s.quality != "Lossless"
                    && (!self.simple_rec_ok(&s.rec_enc) || !self.simple_rec_ok(&s.rec_aenc)));
            if bad_enc {
                return Some(
                    "Au moins un encodeur vidéo ou audio n'est pas défini. Veillez à sélectionner les encodeurs \
                     pour l'enregistrement et le streaming.",
                );
            }
            if s.quality == "Stream" && !self.simple_format_ok(&s.format) {
                return Some(
                    "Aucun format d'enregistrement n'a été sélectionné. Veuillez choisir un format \
                     d'enregistrement compatible avec l'encodeur de streaming sélectionné.",
                );
            }
            if s.tracks & 0x3f == 0 && s.quality != "Stream" && s.format != "flv" {
                return Some("Toutes les sorties doivent avoir au moins une piste audio sélectionnée.");
            }
        } else {
            let r = &n.rec;
            let video = self.adv_encoders(true, Some(&vcodecs));
            let audio = self.adv_encoders(false, Some(&acodecs));
            let bad = !video.iter().any(|(id, _)| *id == n.stream.encoder)
                || !audio.iter().any(|(id, _)| *id == n.stream.aencoder)
                || !self.adv_rec_ok(&r.encoder, true)
                || !self.adv_rec_ok(&r.aencoder, false);
            if bad {
                return Some(
                    "Au moins un encodeur vidéo ou audio n'est pas défini. Veillez à sélectionner les encodeurs \
                     pour l'enregistrement et le streaming.",
                );
            }
            if (r.tracks & 0x3f == 0 && r.format != "flv") || n.stream.mixes & 0x3f == 0 {
                return Some("Toutes les sorties doivent avoir au moins une piste audio sélectionnée.");
            }
        }
        None
    }

    /// Encodeur d'enregistrement simple valable pour le format.
    fn simple_rec_ok(&self, id: &str) -> bool {
        let listed = self.simple_rec_encoders().contains(&id) || self.simple_audio(None).contains(&id);
        listed && self.simple_codec(id).is_some_and(|c| container_supports(&self.now.simple.format, c))
    }

    /// Format valable pour les encodeurs de diffusion (`DisableIncompatibleSimpleContainer`).
    fn simple_format_ok(&self, format: &str) -> bool {
        let s = &self.now.simple;
        let v = self.simple_codec(&s.stream_enc);
        let a = self.simple_codec(&s.stream_aenc);
        v.is_some_and(|v| container_supports(format, v)) && a.is_some_and(|a| container_supports(format, a))
    }

    /// Encodeur d'enregistrement avancé valable (`DisableIncompatibleCodecs`).
    fn adv_rec_ok(&self, id: &str, video: bool) -> bool {
        let real = if id == "none" {
            if video { &self.now.stream.encoder } else { &self.now.stream.aencoder }
        } else {
            let listed = if video {
                self.encoders.video().any(|e| e.id == id)
            } else {
                self.encoders.audio().any(|e| e.id == id)
            };
            if !listed {
                return false;
            }
            id
        };
        codec_of(real).is_none_or(|c| container_supports(&self.now.rec.format, c))
    }

    /// `SaveOutputSettings` : les valeurs touchées, et celles qu'OBS
    /// réécrit toujours.
    pub fn save(&self, c: &mut Config) {
        let (n, r) = (&self.now, &self.raw);
        c.set_string("Output", "Mode", if n.advanced { "Advanced" } else { "Simple" });
        let s_str = |c: &mut Config, sec: &str, key: &str, now: &str, raw: &str| {
            if now != raw {
                c.set_string(sec, key, now);
            }
        };
        let s_int = |c: &mut Config, sec: &str, key: &str, now: i64, raw: i64| {
            if now != raw {
                c.set_int(sec, key, now);
            }
        };
        let s_bool = |c: &mut Config, sec: &str, key: &str, now: bool, raw: bool| {
            if now != raw {
                c.set_bool(sec, key, now);
            }
        };
        let (ns, rs) = (&n.simple, &r.simple);
        const S: &str = "SimpleOutput";
        s_int(c, S, "VBitrate", ns.vbitrate, rs.vbitrate);
        s_str(c, S, "StreamEncoder", &ns.stream_enc, &rs.stream_enc);
        s_str(c, S, "StreamAudioEncoder", &ns.stream_aenc, &rs.stream_aenc);
        s_str(c, S, "ABitrate", &ns.abitrate.to_string(), &rs.abitrate.to_string());
        s_str(c, S, "FilePath", &ns.path, &rs.path);
        s_bool(c, S, "FileNameWithoutSpace", ns.no_space, rs.no_space);
        s_str(c, S, "RecFormat2", &ns.format, &rs.format);
        s_bool(c, S, "UseAdvanced", ns.use_advanced, rs.use_advanced);
        s_str(c, S, "Preset", &ns.preset, &rs.preset);
        s_str(c, S, "QSVPreset", &ns.qsv_preset, &rs.qsv_preset);
        s_str(c, S, "NVENCPreset2", &ns.nvenc_preset, &rs.nvenc_preset);
        s_str(c, S, "AMDPreset", &ns.amd_preset, &rs.amd_preset);
        s_str(c, S, "AMDAV1Preset", &ns.amd_av1_preset, &rs.amd_av1_preset);
        s_str(c, S, "x264Settings", &ns.custom, &rs.custom);
        s_str(c, S, "RecQuality", &ns.quality, &rs.quality);
        s_str(c, S, "RecEncoder", &ns.rec_enc, &rs.rec_enc);
        s_str(c, S, "RecAudioEncoder", &ns.rec_aenc, &rs.rec_aenc);
        s_str(c, S, "MuxerCustom", &ns.mux, &rs.mux);
        s_bool(c, S, "RecRB", ns.rb, rs.rb);
        s_int(c, S, "RecRBTime", ns.rb_time, rs.rb_time);
        s_int(c, S, "RecRBSize", ns.rb_size, rs.rb_size);
        c.set_int(S, "RecTracks", ns.tracks);

        const A: &str = "AdvOut";
        let (na, ra) = (&n.stream, &r.stream);
        s_str(c, A, "Encoder", &na.encoder, &ra.encoder);
        s_str(c, A, "AudioEncoder", &na.aencoder, &ra.aencoder);
        s_str(c, A, "RescaleRes", &na.rescale_res, &ra.rescale_res);
        s_int(c, A, "RescaleFilter", na.rescale_filter, ra.rescale_filter);
        s_int(c, A, "TrackIndex", na.track, ra.track);
        c.set_int(A, "StreamMultiTrackAudioMixes", na.mixes);
        c.set_string(A, "RecType", if n.rec.ffmpeg { "FFmpeg" } else { "Standard" });
        let (nr, rr) = (&n.rec, &r.rec);
        s_str(c, A, "RecFilePath", &nr.path, &rr.path);
        s_bool(c, A, "RecFileNameWithoutSpace", nr.no_space, rr.no_space);
        s_str(c, A, "RecFormat2", &nr.format, &rr.format);
        s_str(c, A, "RecEncoder", &nr.encoder, &rr.encoder);
        s_str(c, A, "RecAudioEncoder", &nr.aencoder, &rr.aencoder);
        s_str(c, A, "RecRescaleRes", &nr.rescale_res, &rr.rescale_res);
        s_int(c, A, "RecRescaleFilter", nr.rescale_filter, rr.rescale_filter);
        s_str(c, A, "RecMuxerCustom", &nr.mux, &rr.mux);
        s_bool(c, A, "RecSplitFile", nr.split, rr.split);
        c.set_string(A, "RecSplitFileType", SPLIT_TYPES[nr.split_type.min(2)]);
        s_int(c, A, "RecSplitFileTime", nr.split_time, rr.split_time);
        s_int(c, A, "RecSplitFileSize", nr.split_size, rr.split_size);
        c.set_int(A, "RecTracks", nr.tracks);
        c.set_int(A, "FLVTrack", nr.flv_track);
        let (nf, rf) = (&n.ff, &r.ff);
        c.set_bool(A, "FFOutputToFile", nf.to_file);
        s_str(c, A, "FFFilePath", &nf.path, &rf.path);
        s_bool(c, A, "FFFileNameWithoutSpace", nf.no_space, rf.no_space);
        s_str(c, A, "FFURL", &nf.url, &rf.url);
        s_str(c, A, "FFMCustom", &nf.mux, &rf.mux);
        s_int(c, A, "FFVBitrate", nf.vbitrate, rf.vbitrate);
        s_int(c, A, "FFVGOPSize", nf.gop, rf.gop);
        s_bool(c, A, "FFRescale", nf.rescale, rf.rescale);
        s_bool(c, A, "FFIgnoreCompat", nf.ignore_compat, rf.ignore_compat);
        s_str(c, A, "FFRescaleRes", &nf.rescale_res, &rf.rescale_res);
        s_str(c, A, "FFVCustom", &nf.vcustom, &rf.vcustom);
        s_int(c, A, "FFABitrate", nf.abitrate, rf.abitrate);
        s_str(c, A, "FFACustom", &nf.acustom, &rf.acustom);
        c.set_int(A, "FFAudioMixes", nf.mixes);
        // `SaveFormat` / `SaveEncoder` : toujours réécrits.
        if let Some(info) = self.ff_info {
            c.set_string(A, "FFFormat", &nf.format);
            c.set_string(A, "FFFormatMimeType", &nf.mime);
            match ff_format(info, &nf.format, &nf.mime) {
                Some(f) => {
                    let ext = f.extensions.as_deref().unwrap_or("");
                    c.set_string(A, "FFExtension", ext.split(',').next().unwrap_or(""));
                }
                None => {
                    c.remove_value(A, "FFExtension");
                }
            }
            c.set_int(A, "FFVEncoderId", nf.vencoder_id);
            c.set_string(A, "FFVEncoder", if nf.vencoder_id != 0 { &nf.vencoder } else { "" });
            c.set_int(A, "FFAEncoderId", nf.aencoder_id);
            c.set_string(A, "FFAEncoder", if nf.aencoder_id != 0 { &nf.aencoder } else { "" });
        }
        for i in 0..6 {
            s_str(
                c,
                A,
                &format!("Track{}Bitrate", i + 1),
                &n.track_bitrate[i].to_string(),
                &r.track_bitrate[i].to_string(),
            );
        }
        for i in 0..6 {
            s_str(c, A, &format!("Track{}Name", i + 1), &n.track_name[i], &r.track_name[i]);
        }
        // Piste de VOD : seulement quand Twitch la propose (`vodTrackCheckbox`).
        if self.vod_offered {
            s_bool(c, S, "VodTrackEnabled", ns.vod, rs.vod);
            s_bool(c, A, "VodTrackEnabled", na.vod, ra.vod);
            s_int(c, A, "VodTrackIndex", na.vod_track, ra.vod_track);
        }
        s_bool(c, A, "RecRB", n.rb, r.rb);
        s_int(c, A, "RecRBTime", n.rb_time, r.rb_time);
        s_int(c, A, "RecRBSize", n.rb_size, r.rb_size);
    }
}

// ---------------------------------------------------------------------------
// Interface

pub(crate) fn label(ui: &mut egui::Ui, text: &str, changed: bool) {
    ui.label(RichText::new(text).color(if changed { WARNING() } else { PARAGRAPH() }));
}

/// Avertissement (`text-warning`) ou erreur (`text-danger`) sous un groupe.
pub(crate) fn note(ui: &mut egui::Ui, text: &str, danger: bool) {
    ui.add(egui::Label::new(RichText::new(text).color(if danger { WARNING() } else { INFO() })).wrap());
}

/// FFmpeg d'OBS, lu une fois par session.
fn ff_probe() -> Option<&'static FfInfo> {
    static INFO: std::sync::OnceLock<Option<FfInfo>> = std::sync::OnceLock::new();
    INFO.get_or_init(|| {
        if cfg!(test) {
            return None;
        }
        obs_platform::ffmpeg::probe(&encoder_props::obs_bin_dir()?)
    })
    .as_ref()
}

/// `strequal` d'OBS : une chaîne vide vaut un pointeur nul.
fn ff_eq(a: &str, b: Option<&str>) -> bool {
    a == b.unwrap_or("")
}

/// Libellé d'un format (`LoadFormats`) ; `None` sans piste audio ni vidéo.
fn ff_format_label(f: &FfFormat) -> Option<String> {
    match (f.has_audio(), f.has_video()) {
        (false, false) => None,
        (true, false) => Some(format!("{} (Audio)", f.name)),
        (false, true) => Some(format!("{} (Vidéo)", f.name)),
        (true, true) => Some(f.name.clone()),
    }
}

/// Formats proposés, triés comme la liste d'OBS.
fn ff_formats(info: &FfInfo) -> Vec<(&FfFormat, String)> {
    let mut v: Vec<(&FfFormat, String)> = info.formats.iter().filter_map(|f| Some((f, ff_format_label(f)?))).collect();
    v.sort_by(|a, b| a.1.cmp(&b.1));
    v
}

/// Format enregistré (nom et type MIME), s'il est proposé.
fn ff_format<'a>(info: &'a FfInfo, name: &str, mime: &str) -> Option<&'a FfFormat> {
    ff_formats(info).into_iter().map(|(f, _)| f).find(|f| f.name == name && ff_eq(mime, f.mime_type.as_deref()))
}

fn ff_codec_label(c: &FfCodec, default: bool) -> String {
    let mut t = match &c.long_name {
        Some(l) => format!("{} - {l}", c.name),
        None => c.name.clone(),
    };
    if default {
        t.push_str(" (Encodeur par défaut)");
    }
    t
}

/// `GetDefaultEncoder` : nom et identifiant, vides si le format n'a pas
/// cette piste.
fn ff_default(f: &FfFormat, video: bool) -> (String, i64) {
    let d = if video { f.default_video.as_ref() } else { f.default_audio.as_ref() };
    d.map_or((String::new(), 0), |c| (c.name.clone(), i64::from(c.id)))
}

/// `ReloadCodecs` : encodeurs du format (tous si la compatibilité est
/// ignorée), celui par défaut marqué, triés, « Désactiver » en tête.
fn ff_codecs(info: &FfInfo, f: &FfFormat, ignore_compat: bool, video: bool) -> Vec<(Option<FfCodec>, String)> {
    let all: Vec<&FfCodec> = if ignore_compat {
        info.encoders.iter().collect()
    } else {
        f.compatible.iter().filter_map(|&i| info.encoders.get(i)).collect()
    };
    let mut list: Vec<(Option<FfCodec>, String)> =
        all.into_iter().filter(|c| c.video == video).map(|c| (Some(c.clone()), ff_codec_label(c, false))).collect();
    let has = if video { f.has_video() } else { f.has_audio() };
    let d = if video { f.default_video.as_ref() } else { f.default_audio.as_ref() };
    if has && let Some(d) = d {
        if let Some(i) = list.iter().position(|(c, _)| c.as_ref().is_some_and(|c| c.id == d.id && c.name == d.name)) {
            list.remove(i);
        }
        list.push((Some(d.clone()), ff_codec_label(d, true)));
    }
    list.sort_by(|a, b| a.1.cmp(&b.1));
    list.insert(0, (None, "Désactiver l'encodeur".to_owned()));
    list
}

/// Valeur d'un encodeur dans la liste (`FFmpegCodec::operator==`).
fn ff_key(name: &str, id: i64) -> String {
    format!("{id}:{name}")
}

fn normalize_ff(info: &FfInfo, x: &mut FFmpeg) {
    let Some(f) = ff_format(info, &x.format, &x.mime) else {
        x.format.clear();
        x.mime.clear();
        (x.vencoder, x.vencoder_id, x.aencoder, x.aencoder_id) = (String::new(), 0, String::new(), 0);
        return;
    };
    x.mime = f.mime_type.clone().unwrap_or_default();
    for video in [true, false] {
        let list = ff_codecs(info, f, x.ignore_compat, video);
        let (name, id) =
            if video { (&mut x.vencoder, &mut x.vencoder_id) } else { (&mut x.aencoder, &mut x.aencoder_id) };
        let key = ff_key(name, *id);
        let found = list.iter().any(|(c, _)| match c {
            Some(c) => ff_key(&c.name, i64::from(c.id)) == key,
            None => name.is_empty() && *id == 0,
        });
        if !found {
            (*name, *id) = ff_default(f, video);
        }
    }
}

/// Encodeurs remis à ceux par défaut du format (`on_advOutFFFormat_currentIndexChanged`).
fn reset_ff_encoders(info: &FfInfo, x: &mut FFmpeg) {
    match ff_format(info, &x.format, &x.mime) {
        Some(f) => {
            (x.vencoder, x.vencoder_id) = ff_default(f, true);
            (x.aencoder, x.aencoder_id) = ff_default(f, false);
        }
        None => (x.vencoder, x.vencoder_id, x.aencoder, x.aencoder_id) = (String::new(), 0, String::new(), 0),
    }
}

type Items = Vec<(String, String, bool)>;

/// Liste déroulante : (valeur, libellé, active). Une valeur hors liste
/// s'affiche comme le texte d'attente d'OBS (`currentIndex` à -1).
pub(crate) fn combo(
    ui: &mut egui::Ui,
    salt: &str,
    name: &str,
    current: &str,
    items: &[(String, String, bool)],
    placeholder: &str,
    width: f32,
) -> Option<String> {
    let shown = items
        .iter()
        .find(|(v, _, on)| v == current && *on)
        .map_or_else(|| RichText::new(placeholder).color(ICON()), |(_, l, _)| RichText::new(l.clone()));
    let mut out = None;
    let r = egui::ComboBox::from_id_salt(salt).selected_text(shown).width(width).height(360.0).show_ui(ui, |ui| {
        for (v, l, on) in items {
            let r = ui.add_enabled(*on, egui::Button::selectable(v == current, l.as_str()));
            if r.clicked() && v != current {
                out = Some(v.clone());
            }
        }
    });
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
    out
}

pub(crate) fn spin(
    ui: &mut egui::Ui,
    name: &str,
    v: &mut i64,
    range: std::ops::RangeInclusive<i64>,
    suffix: &str,
    step: f64,
) {
    let r = ui.add(egui::DragValue::new(v).range(range).suffix(suffix).speed(step.max(1.0)));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name));
}

pub(crate) fn text(ui: &mut egui::Ui, name: &str, v: &mut String, width: f32) {
    let r = ui.add(egui::TextEdit::singleline(v).desired_width(width));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
}

/// Chemin et « Parcourir » (`SelectDirectory`).
fn path_row(ui: &mut egui::Ui, name: &str, v: &mut String) {
    ui.horizontal(|ui| {
        text(ui, name, v, 320.0);
        let b = ui.button(format!("{}  Parcourir", egui_phosphor::regular::FOLDER_OPEN));
        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Parcourir : {name}")));
        if b.clicked() {
            let mut d =
                rfd::FileDialog::new().set_title(crate::langue::tr("Sélectionnez le répertoire d'enregistrement"));
            if std::path::Path::new(v.as_str()).is_dir() {
                d = d.set_directory(v.as_str());
            }
            if let Some(p) = d.pick_folder() {
                *v = p.to_string_lossy().into_owned();
            }
        }
    });
}

/// Six cases de pistes (masque de bits).
fn tracks(ui: &mut egui::Ui, salt: &str, mask: &mut i64) {
    ui.horizontal(|ui| {
        for i in 0..6 {
            let mut on = *mask & (1 << i) != 0;
            let r = ui.checkbox(&mut on, (i + 1).to_string());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, format!("{salt} {}", i + 1)));
            if r.changed() {
                *mask = if on { *mask | (1 << i) } else { *mask & !(1 << i) };
            }
        }
    });
}

/// Six boutons radio (piste unique).
fn radios(ui: &mut egui::Ui, salt: &str, v: &mut i64, enabled: bool) {
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            for i in 1..=6 {
                let on = *v == i;
                let r = ui.radio(on, i.to_string());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("{salt} {i}")));
                if r.clicked() {
                    *v = i;
                }
            }
        });
    });
}

pub(crate) fn grid(ui: &mut egui::Ui, salt: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(salt).num_columns(2).spacing([16.0, 10.0]).min_col_width(210.0).show(ui, add);
}

fn format_items(advanced: bool, ok: impl Fn(&str) -> bool) -> Items {
    FORMATS
        .iter()
        .filter(|(f, _)| advanced || *f != "hls")
        .map(|(f, l)| ((*f).to_owned(), (*l).to_owned(), ok(f)))
        .collect()
}

fn format_tooltip(format: &str) -> Option<String> {
    match format {
        "fragmented_mp4" => Some(format!("Le MP4 fragmenté {}", TT_FRAGMENTED.replace("{}", "MP4"))),
        "fragmented_mov" => Some(format!("Le MOV fragmenté {}", TT_FRAGMENTED.replace("{}", "MOV"))),
        _ => None,
    }
}

fn format_label(format: &str) -> &'static str {
    FORMATS.iter().find(|(f, _)| *f == format).map_or("", |(_, l)| l)
}

/// Estimation du tampon de relecture (`SimpleReplayBufferChanged`,
/// `AdvReplayBufferChanged`) : texte, et vrai s'il dépasse le plafond.
fn estimate(seconds: i64, kbps: i64, max_mb: i64) -> (String, bool) {
    let mb = (seconds * kbps * 1000 / 8 / 1024 / 1024).max(1);
    if mb <= max_mb {
        (format!("Estimation de la mémoire utilisée : {mb} Mo"), false)
    } else {
        (
            format!(
                "Attention : l'utilisation estimée de la mémoire de {mb} MiB est supérieure au maximum recommandé de \
                 {max_mb} MiB"
            ),
            true,
        )
    }
}

const ESTIMATE_UNKNOWN: &str =
    "Impossible d'estimer l'utilisation de la mémoire. Veuillez définir une limite de mémoire maximale.";

/// Estimation : texte normal, ou en avertissement s'il dépasse le plafond.
fn estimate_note(ui: &mut egui::Ui, seconds: i64, kbps: i64, max_mb: i64) {
    let (t, too_large) = estimate(seconds, kbps, max_mb);
    if too_large {
        note(ui, &t, false);
    } else {
        ui.label(RichText::new(t).color(PARAGRAPH()));
    }
}

pub(crate) fn output_page(ui: &mut egui::Ui, f: &mut OutputForm, stream: &StreamForm) {
    f.vod_offered = stream.service_name() == Some("Twitch") || (f.custom_vod && stream.is_custom());
    f.sync_encoders();
    let mtv_name = stream.multitrack_on();
    f.mtv = mtv_name.is_some();
    let o = f.original.clone();
    group(ui, "", |ui| {
        grid(ui, "sortie-mode", |ui| {
            label(ui, "Mode de Sortie", f.now.advanced != o.advanced);
            let items = vec![
                ("Simple".to_owned(), "Simple".to_owned(), true),
                ("Advanced".to_owned(), "Avancé".to_owned(), true),
            ];
            let cur = if f.now.advanced { "Advanced" } else { "Simple" };
            if let Some(v) = combo(ui, "sortie-mode", "Mode de Sortie", cur, &items, "", 200.0) {
                f.now.advanced = v == "Advanced";
            }
            ui.end_row();
        });
    });
    if !f.encoders.from_log {
        note(
            ui,
            "Aucun journal d'OBS ne donne la liste des encodeurs chargés : seuls les encodeurs logiciels sont \
             proposés. Lancez OBS une fois pour la compléter.",
            false,
        );
        ui.add_space(8.0);
    }
    // `multitrackVideoNoticeBox`.
    if let Some(name) = &mtv_name {
        note(ui, &format!("{} {name} contrôle certains de vos paramètres de flux", stream.service_text()), false);
        ui.add_space(8.0);
    }
    if f.now.advanced {
        advanced_page(ui, f, stream, &o);
    } else {
        simple_page(ui, f, stream, &o);
    }
    lossless_modal(ui.ctx(), f);
}

fn lossless_modal(ctx: &egui::Context, f: &mut OutputForm) {
    if !f.ask_lossless {
        return;
    }
    let mut answer = None;
    crate::fenetre::Modal::new(egui::Id::unique("sortie-sans-perte")).show(ctx, |ui| {
        ui.set_max_width(520.0);
        crate::fenetre::heading(ui, "Avertissement de qualité sans perte", 15.0);
        ui.add_space(8.0);
        ui.add(egui::Label::new(RichText::new(W_LOSSLESS).color(PARAGRAPH())).wrap());
        ui.add_space(6.0);
        ui.label(RichText::new("Êtes-vous certain de vouloir utiliser la qualité sans perte ?").color(PARAGRAPH()));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(ACCENT())).clicked() {
                answer = Some(true);
            }
            if crate::fenetre::cancel(ui, "Non") {
                answer = Some(false);
            }
        });
    });
    if let Some(yes) = answer {
        f.ask_lossless = false;
        if !yes {
            f.now.simple.quality = std::mem::take(&mut f.last_quality);
        }
    }
}

fn simple_page(ui: &mut egui::Ui, f: &mut OutputForm, stream: &StreamForm, o: &OutputValues) {
    let (vcodecs, acodecs) = stream.codecs();
    let os = &o.simple;
    // --- Diffusion -------------------------------------------------------
    // `update_simple_output_settings` : la vidéo multipiste prend la main sur
    // la diffusion, sauf si l'enregistrement reprend l'encodeur du stream.
    let mtv_off = f.mtv && f.now.simple.quality != "Stream";
    group(ui, "Streaming", |ui| {
        let encs = f.simple_stream_encoders(&vcodecs);
        let audio_encs = f.simple_audio(Some(&acodecs));
        let (key, default, list) = f.presets();
        let surround = f.surround;
        let vod_offered = f.vod_offered;
        grid(ui, "sortie-simple-diffusion", |ui| {
            let s = &mut f.now.simple;
            ui.add_enabled_ui(!mtv_off, |ui| label(ui, "Débit vidéo", s.vbitrate != os.vbitrate));
            ui.add_enabled_ui(!mtv_off, |ui| spin(ui, "Débit vidéo", &mut s.vbitrate, 200..=1_000_000, " Kbps", 50.0));
            ui.end_row();

            ui.add_enabled_ui(!mtv_off, |ui| label(ui, "Débit audio", s.abitrate != os.abitrate));
            let items: Items = audio_bitrates(surround).iter().map(|b| (b.to_string(), b.to_string(), true)).collect();
            if let Some(v) = ui
                .add_enabled_ui(!mtv_off, |ui| {
                    combo(ui, "sortie-simple-abitrate", "Débit audio", &s.abitrate.to_string(), &items, "", 120.0)
                })
                .inner
            {
                s.abitrate = v.parse().unwrap_or(160);
            }
            ui.end_row();

            ui.add_enabled_ui(!mtv_off, |ui| label(ui, "Encodeur vidéo", s.stream_enc != os.stream_enc));
            let items: Items = encs.iter().map(|e| ((*e).to_owned(), simple_label(e).to_owned(), true)).collect();
            if let Some(v) = ui
                .add_enabled_ui(!mtv_off, |ui| {
                    combo(
                        ui,
                        "sortie-simple-encodeur",
                        "Encodeur vidéo",
                        &s.stream_enc,
                        &items,
                        "Sélectionner un encodeur...",
                        360.0,
                    )
                })
                .inner
            {
                s.stream_enc = v;
            }
            ui.end_row();

            // Pré-réglage de l'encodeur choisi (`SimpleStreamingEncoderChanged`).
            let (cur, original_preset) = match key {
                "QSVPreset" => (&mut s.qsv_preset, &os.qsv_preset),
                "NVENCPreset2" => (&mut s.nvenc_preset, &os.nvenc_preset),
                "AMDPreset" => (&mut s.amd_preset, &os.amd_preset),
                "AMDAV1Preset" => (&mut s.amd_av1_preset, &os.amd_av1_preset),
                _ => (&mut s.preset, &os.preset),
            };
            let mut items: Items = list.into_iter().map(|(v, l)| (v, l, true)).collect();
            if key == "Preset" && !cur.is_empty() && !items.iter().any(|(v, _, _)| v == cur) {
                // Pré-réglage choisi hors du mode simple : gardé, grisé.
                items.push((cur.clone(), cur.clone(), false));
            }
            let shown = if items.iter().any(|(v, _, _)| v == cur) { cur.clone() } else { default.to_owned() };
            ui.add_enabled_ui(!mtv_off, |ui| label(ui, "Pré-réglage d'encodeur", *cur != *original_preset));
            let shown_items: Items =
                items.iter().map(|(v, l, on)| (v.clone(), l.clone(), *on || *v == shown)).collect();
            if let Some(v) = ui
                .add_enabled_ui(!mtv_off, |ui| {
                    combo(ui, "sortie-simple-prereglage", "Pré-réglage d'encodeur", &shown, &shown_items, "", 360.0)
                })
                .inner
            {
                *cur = v;
            }
            ui.end_row();

            ui.label("");
            check(
                ui,
                &mut s.use_advanced,
                os.use_advanced,
                "Activer les paramètres personnalisés de l'encodeur (Avancé)",
            );
            ui.end_row();
            if s.use_advanced {
                ui.add_enabled_ui(!mtv_off, |ui| {
                    label(ui, "Paramètres personnalisés de l'encodeur", s.custom != os.custom)
                });
                ui.add_enabled_ui(!mtv_off, |ui| {
                    text(ui, "Paramètres personnalisés de l'encodeur", &mut s.custom, 360.0)
                });
                ui.end_row();
                if vod_offered {
                    ui.label("");
                    check(ui, &mut s.vod, os.vod, "Piste de VOD Twitch (utilise la piste 2)");
                    ui.end_row();
                }
            }

            ui.add_enabled_ui(!mtv_off, |ui| label(ui, "Encodeur audio", s.stream_aenc != os.stream_aenc));
            let items: Items = audio_encs.iter().map(|e| ((*e).to_owned(), simple_label(e).to_owned(), true)).collect();
            if let Some(v) = ui
                .add_enabled_ui(!mtv_off, |ui| {
                    combo(
                        ui,
                        "sortie-simple-aencodeur",
                        "Encodeur audio",
                        &s.stream_aenc,
                        &items,
                        "Sélectionner un encodeur...",
                        360.0,
                    )
                })
                .inner
            {
                s.stream_aenc = v;
            }
            ui.end_row();
        });
    });

    // --- Enregistrement --------------------------------------------------
    let stream_quality = f.now.simple.quality == "Stream";
    let lossless = f.now.simple.quality == "Lossless";
    let fmt_ok: Vec<bool> = FORMATS.iter().map(|(x, _)| !stream_quality || f.simple_format_ok(x)).collect();
    let format = f.now.simple.format.clone();
    let rec_items: Items = f
        .simple_rec_encoders()
        .iter()
        .map(|e| {
            let ok = f.simple_codec(e).is_some_and(|c| container_supports(&format, c));
            ((*e).to_owned(), simple_label(e).to_owned(), ok)
        })
        .collect();
    let rec_a_items: Items = f
        .simple_audio(None)
        .iter()
        .map(|e| ((*e).to_owned(), simple_label(e).to_owned(), container_supports(&format, e)))
        .collect();
    let warnings = simple_warnings(f, stream);
    group(ui, "Enregistrement", |ui| {
        let mut ask = false;
        grid(ui, "sortie-simple-enregistrement", |ui| {
            let s = &mut f.now.simple;
            label(ui, "Chemin d'accès de l'enregistrement", s.path != os.path);
            path_row(ui, "Chemin d'accès de l'enregistrement", &mut s.path);
            ui.end_row();
            ui.label("");
            check(ui, &mut s.no_space, os.no_space, "Générer le nom du fichier sans espace");
            ui.end_row();

            label(ui, "Qualité d'enregistrement", s.quality != os.quality);
            let items: Items = QUALITIES.iter().map(|(v, l)| ((*v).to_owned(), (*l).to_owned(), true)).collect();
            if let Some(v) =
                combo(ui, "sortie-simple-qualite", "Qualité d'enregistrement", &s.quality, &items, "", 360.0)
            {
                if v == "Lossless" {
                    ask = true;
                }
                s.quality = v;
            }
            ui.end_row();

            if !lossless {
                label(ui, "Format d'enregistrement", s.format != os.format);
                let items =
                    format_items(false, |x| FORMATS.iter().position(|(y, _)| *y == x).is_some_and(|i| fmt_ok[i]));
                let r = ui.scope(|ui| {
                    combo(
                        ui,
                        "sortie-simple-format",
                        "Format d'enregistrement",
                        &format,
                        &items,
                        "Sélectionner un format...",
                        360.0,
                    )
                });
                if let Some(tt) = format_tooltip(&format) {
                    r.response.on_hover_text(tt);
                }
                if let Some(v) = r.inner {
                    s.format = v;
                }
                ui.end_row();
            }
            if !stream_quality && !lossless {
                label(ui, "Encodeur vidéo", s.rec_enc != os.rec_enc);
                if let Some(v) = combo(
                    ui,
                    "sortie-simple-rec-encodeur",
                    "Encodeur vidéo de l'enregistrement",
                    &s.rec_enc,
                    &rec_items,
                    "Sélectionner un encodeur...",
                    360.0,
                ) {
                    s.rec_enc = v;
                }
                ui.end_row();
                label(ui, "Encodeur audio", s.rec_aenc != os.rec_aenc);
                if let Some(v) = combo(
                    ui,
                    "sortie-simple-rec-aencodeur",
                    "Encodeur audio de l'enregistrement",
                    &s.rec_aenc,
                    &rec_a_items,
                    "Sélectionner un encodeur...",
                    360.0,
                ) {
                    s.rec_aenc = v;
                }
                ui.end_row();
            }

            // Pistes : une seule (celle du stream) quand l'enregistrement
            // reprend le stream ou en FLV (`simpleFlvTracks`).
            label(ui, "Piste audio", s.tracks != os.tracks);
            if stream_quality || (!lossless && s.format == "flv") {
                let mut one = 1;
                radios(ui, "Piste audio de l'enregistrement", &mut one, false);
            } else {
                tracks(ui, "Piste audio de l'enregistrement", &mut s.tracks);
            }
            ui.end_row();

            label(ui, "Paramètres personnalisés du muxer", s.mux != os.mux);
            text(ui, "Paramètres personnalisés du muxer", &mut s.mux, 360.0);
            ui.end_row();
        });
        if ask {
            f.last_quality = o.simple.quality.clone();
            if f.last_quality == "Lossless" {
                f.last_quality = "Stream".into();
            }
            f.ask_lossless = true;
        }
        for (w, danger) in warnings {
            note(ui, &w, danger);
        }
    });

    // --- Tampon de relecture --------------------------------------------
    let lossless = f.now.simple.quality == "Lossless";
    let stream_quality = f.now.simple.quality == "Stream";
    let max_mb = f.mem_max_mb();
    group(ui, "", |ui| {
        ui.add_enabled_ui(!lossless, |ui| {
            check(ui, &mut f.now.simple.rb, os.rb, "Tampon de relecture (Replay Buffer)");
        });
        if f.now.simple.rb && !lossless {
            ui.add_space(6.0);
            grid(ui, "sortie-simple-relecture", |ui| {
                let s = &mut f.now.simple;
                label(ui, "Durée maximale d'un replay", s.rb_time != os.rb_time);
                spin(ui, "Durée maximale d'un replay", &mut s.rb_time, 5..=21600, " s", 1.0);
                ui.end_row();
                if !stream_quality {
                    label(ui, "Mémoire maximale", s.rb_size != os.rb_size);
                    spin(ui, "Mémoire maximale", &mut s.rb_size, 20..=max_mb.max(20), " MB", 1.0);
                    ui.end_row();
                }
            });
            let s = &f.now.simple;
            if stream_quality {
                estimate_note(ui, s.rb_time, s.vbitrate + s.abitrate, max_mb);
            } else {
                note(ui, ESTIMATE_UNKNOWN, false);
            }
        }
    });
}

/// `SimpleRecordingEncoderChanged` : avertissements sous l'enregistrement.
fn simple_warnings(f: &OutputForm, stream: &StreamForm) -> Vec<(String, bool)> {
    let s = &f.now.simple;
    let mut out = Vec::new();
    if !stream.ignore_recommended() {
        let rec = stream.recommended();
        if rec.video_bitrate > 0 && s.vbitrate > rec.video_bitrate {
            out.push((W_VIDEO_BITRATE.replace("%1", &rec.video_bitrate.to_string()), false));
        }
        if rec.audio_bitrate > 0 && s.abitrate > rec.audio_bitrate {
            out.push((W_AUDIO_BITRATE.replace("%1", &rec.audio_bitrate.to_string()), false));
        }
    }
    match s.quality.as_str() {
        "Lossless" => {
            out.push((W_LOSSLESS.to_owned(), false));
            out.push((W_ENCODER.to_owned(), false));
        }
        "Stream" => {
            if !f.simple_format_ok(&s.format) {
                out.push((W_INCOMPATIBLE_CONTAINER.to_owned(), false));
            }
            out.push((W_CANNOT_PAUSE_SIMPLE.to_owned(), false));
        }
        _ => {
            let x264 = s.rec_enc == "x264" || s.rec_enc == "x264_lowcpu";
            if s.stream_enc == "x264" && x264 {
                out.push((W_ENCODER.to_owned(), false));
            }
            if !f.simple_rec_ok(&s.rec_enc) || !f.simple_rec_ok(&s.rec_aenc) {
                out.push((W_CODEC_INCOMPATIBLE.to_owned(), false));
            }
        }
    }
    if s.quality != "Lossless" && (s.format == "mp4" || s.format == "mov") {
        out.push((W_MP4.to_owned(), false));
    }
    if s.quality != "Stream" && s.format != "flv" && s.tracks & 0x3f == 0 {
        out.push((W_NO_TRACKS.to_owned(), true));
    }
    out
}

fn advanced_page(ui: &mut egui::Ui, f: &mut OutputForm, stream: &StreamForm, o: &OutputValues) {
    ui.horizontal(|ui| {
        for (t, name) in [
            (AdvTab::Streaming, "Streaming"),
            (AdvTab::Recording, "Enregistrement"),
            (AdvTab::Audio, "Audio"),
            (AdvTab::Replay, "Tampon de relecture (Replay Buffer)"),
        ] {
            let on = f.tab == t;
            let b = egui::Button::new(RichText::new(name).color(if on { TITLE() } else { ICON() }))
                .fill(if on { BORDER() } else { SECTION() })
                .selected(on);
            let r = ui.add(b);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
            if r.clicked() {
                f.tab = t;
            }
        }
    });
    ui.add_space(8.0);
    match f.tab {
        AdvTab::Streaming => adv_streaming(ui, f, stream, o),
        AdvTab::Recording => adv_recording(ui, f, o),
        AdvTab::Audio => adv_audio(ui, f, o),
        AdvTab::Replay => adv_replay(ui, f, o),
    }
}

/// Champ modifiable avec sa liste (`QComboBox` éditable).
fn edit_combo(ui: &mut egui::Ui, salt: &str, name: &str, text: &mut String, items: &[String]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let r = ui.add(egui::TextEdit::singleline(text).desired_width(140.0));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
        egui::ComboBox::from_id_salt(salt).selected_text("").width(28.0).show_ui(ui, |ui| {
            for it in items {
                if ui.selectable_label(it == text, it).clicked() && it != text {
                    text.clone_from(it);
                }
            }
        });
    });
}

fn rescale_row(ui: &mut egui::Ui, salt: &str, filter: &mut i64, res: &mut String, list: &[String]) {
    ui.horizontal(|ui| {
        let items: Items = SCALE_FILTERS.iter().map(|(v, l)| (v.to_string(), (*l).to_owned(), true)).collect();
        if let Some(v) =
            combo(ui, &format!("{salt}-filtre"), "Filtre de mise à l'échelle", &filter.to_string(), &items, "", 300.0)
        {
            *filter = v.parse().unwrap_or(0);
        }
        let on = *filter != 0;
        ui.add_enabled_ui(on, |ui| edit_combo(ui, &format!("{salt}-res"), "Résolution de mise à l'échelle", res, list));
    });
}

/// Propriétés de l'encodeur (`CreateEncoderPropertyView`) ; pour un
/// encodeur non porté, son débit et son contrôle du débit.
fn encoder_view(ui: &mut egui::Ui, e: &mut EncEdit, file: &str) {
    let caps = encoder_props::nvenc_caps().unwrap_or_default();
    if let Some(mut props) = encoder_props::properties(&e.id, &caps) {
        let mut eff = e.effective(&caps);
        props.apply_settings(&mut eff);
        // Valeurs réécrites par les rappels (anciens réglages convertis,
        // comme `update_latency` de QSV) : gardées sans compter comme une
        // modification, comme dans la vue d'OBS.
        for (k, v) in crate::props::callback_writes(&e.data, &eff) {
            e.data.set_value(obs_data::Slot::User, &k, v);
        }
        let erased: Vec<String> =
            e.data.iter().filter(|(k, _)| eff.item(k).is_none()).map(|(k, _)| k.to_owned()).collect();
        for k in erased {
            e.data.erase(&k);
        }
        let mut edits = Vec::new();
        ui.push_id(file, |ui| crate::props::view(ui, &props, &eff, &mut e.view, &mut edits));
        if !edits.is_empty() {
            for (k, v) in edits {
                crate::props::apply(&mut e.data, &k, v);
            }
            e.edited |= !e.fresh;
        }
        e.fresh = false;
        return;
    }
    let rate = e.rate(&caps);
    let t = if e.reset && e.id != e.saved_id {
        "Nouvel encodeur : il repartira de ses réglages par défaut.".to_owned()
    } else if rate.0 > 0 || !rate.1.is_empty() {
        format!("Débit : {} Kbps · Contrôle du débit : {} ({file})", rate.0, rate.1.to_uppercase())
    } else {
        format!("Réglages lus dans {file}.")
    };
    ui.label(RichText::new(t).color(ICON()));
}

fn adv_streaming(ui: &mut egui::Ui, f: &mut OutputForm, stream: &StreamForm, o: &OutputValues) {
    let (vcodecs, acodecs) = stream.codecs();
    let protocol = stream.protocol();
    let multi = protocol.starts_with("SRT") || protocol.starts_with("RIST");
    let os = &o.stream;
    let a_items: Items = f.adv_encoders(false, Some(&acodecs)).into_iter().map(|(v, l)| (v, l, true)).collect();
    let v_items: Items = f.adv_encoders(true, Some(&vcodecs)).into_iter().map(|(v, l)| (v, l, true)).collect();
    let vod_offered = f.vod_offered;
    let rescales = f.rescales.clone();
    // `update_advanced_output_settings`.
    let vid_off = f.mtv && f.now.rec.encoder != "none";
    let aud_off = f.mtv && f.now.rec.aencoder != "none";
    group(ui, "Paramètres de streaming", |ui| {
        grid(ui, "sortie-avancee-diffusion", |ui| {
            let s = &mut f.now.stream;
            if multi {
                label(ui, "Piste audio", s.mixes != os.mixes);
                tracks(ui, "Piste audio du stream", &mut s.mixes);
            } else {
                label(ui, "Piste audio", s.track != os.track);
                radios(ui, "Piste audio du stream", &mut s.track, true);
            }
            ui.end_row();
            if vod_offered {
                check(ui, &mut s.vod, os.vod, "Piste de VOD Twitch");
                let on = s.vod;
                radios(ui, "Piste de VOD Twitch", &mut s.vod_track, on);
                ui.end_row();
            }
            ui.add_enabled_ui(!aud_off, |ui| label(ui, "Encodeur audio", s.aencoder != os.aencoder));
            if let Some(v) = ui
                .add_enabled_ui(!aud_off, |ui| {
                    combo(
                        ui,
                        "sortie-avancee-aencodeur",
                        "Encodeur audio",
                        &s.aencoder,
                        &a_items,
                        "Sélectionner un encodeur...",
                        360.0,
                    )
                })
                .inner
            {
                s.aencoder = v;
            }
            ui.end_row();
            ui.add_enabled_ui(!vid_off, |ui| label(ui, "Encodeur vidéo", s.encoder != os.encoder));
            if let Some(v) = ui
                .add_enabled_ui(!vid_off, |ui| {
                    combo(
                        ui,
                        "sortie-avancee-encodeur",
                        "Encodeur vidéo",
                        &s.encoder,
                        &v_items,
                        "Sélectionner un encodeur...",
                        360.0,
                    )
                })
                .inner
            {
                s.encoder = v;
            }
            ui.end_row();
            ui.add_enabled_ui(!vid_off, |ui| {
                label(
                    ui,
                    "Mise à l'échelle pour la Sortie",
                    s.rescale_filter != os.rescale_filter || s.rescale_res != os.rescale_res,
                )
            });
            ui.add_enabled_ui(!vid_off, |ui| {
                rescale_row(ui, "sortie-avancee-echelle", &mut s.rescale_filter, &mut s.rescale_res, &rescales)
            });
            ui.end_row();
        });
    });
    group(ui, "Paramètres de l'encodeur", |ui| {
        ui.add_enabled_ui(!vid_off, |ui| encoder_view(ui, &mut f.stream_props, "streamEncoder.json"));
    });
}

fn adv_recording(ui: &mut egui::Ui, f: &mut OutputForm, o: &OutputValues) {
    let or = &o.rec;
    group(ui, "", |ui| {
        grid(ui, "sortie-avancee-type", |ui| {
            label(ui, "Type ", f.now.rec.ffmpeg != or.ffmpeg);
            let items = vec![
                ("Standard".to_owned(), "Standard".to_owned(), true),
                ("FFmpeg".to_owned(), "Sortie Personnalisée (FFmpeg)".to_owned(), true),
            ];
            let cur = if f.now.rec.ffmpeg { "FFmpeg" } else { "Standard" };
            if let Some(v) = combo(ui, "sortie-avancee-type", "Type d'enregistrement", cur, &items, "", 300.0) {
                f.now.rec.ffmpeg = v == "FFmpeg";
            }
            ui.end_row();
        });
    });
    if f.now.rec.ffmpeg {
        adv_ffmpeg(ui, f, o);
        return;
    }
    let format = f.now.rec.format.clone();
    let format_name = format_label(&format);
    // Encodeurs : « (Utiliser le même encodeur que pour le stream) » puis
    // tous, les incompatibles grisés (`DisableIncompatibleCodecs`).
    let suffix = format!(" (incompatible avec {format_name})");
    let build = |video: bool, stream_id: &str| -> Items {
        let mut v = Vec::new();
        let s_ok = codec_of(stream_id).is_none_or(|c| container_supports(&format, c));
        let l = if s_ok { USE_STREAM_ENC.to_owned() } else { format!("{USE_STREAM_ENC}{suffix}") };
        v.push(("none".to_owned(), l, s_ok));
        for (id, name) in f.adv_encoders(video, None) {
            let ok = codec_of(&id).is_none_or(|c| container_supports(&format, c));
            let l = if ok { name } else { format!("{name}{suffix}") };
            v.push((id, l, ok));
        }
        v
    };
    let a_items = build(false, &f.now.stream.aencoder);
    let v_items = build(true, &f.now.stream.encoder);
    let rescales = f.rescales.clone();
    // `AdvOutRecCheckWarnings`.
    let mut warn = Vec::new();
    {
        let r = &f.now.rec;
        if r.encoder == "none" {
            warn.push(W_CANNOT_PAUSE);
        }
        if r.format == "mp4" || r.format == "mov" {
            warn.push(W_MP4);
        }
        if !f.adv_rec_ok(&r.encoder, true) || !f.adv_rec_ok(&r.aencoder, false) {
            warn.push(W_CODEC_INCOMPATIBLE);
        }
    }
    group(ui, "Paramètres d'enregistrement", |ui| {
        grid(ui, "sortie-avancee-enregistrement", |ui| {
            let r = &mut f.now.rec;
            label(ui, "Chemin d'accès de l'enregistrement", r.path != or.path);
            path_row(ui, "Chemin d'accès de l'enregistrement", &mut r.path);
            ui.end_row();
            ui.label("");
            check(ui, &mut r.no_space, or.no_space, "Générer le nom du fichier sans espace");
            ui.end_row();
            label(ui, "Format d'enregistrement", r.format != or.format);
            let items = format_items(true, |_| true);
            let resp = ui.scope(|ui| {
                combo(
                    ui,
                    "sortie-avancee-format",
                    "Format d'enregistrement",
                    &format,
                    &items,
                    "Sélectionner un format...",
                    360.0,
                )
            });
            if let Some(tt) = format_tooltip(&format) {
                resp.response.on_hover_text(tt);
            }
            if let Some(v) = resp.inner {
                r.format = v;
            }
            ui.end_row();
            label(ui, "Piste audio", r.tracks != or.tracks || r.flv_track != or.flv_track);
            if format == "flv" {
                radios(ui, "Piste audio de l'enregistrement", &mut r.flv_track, true);
            } else {
                tracks(ui, "Piste audio de l'enregistrement", &mut r.tracks);
            }
            ui.end_row();
            label(ui, "Encodeur audio", r.aencoder != or.aencoder);
            if let Some(v) = combo(
                ui,
                "sortie-avancee-rec-aencodeur",
                "Encodeur audio de l'enregistrement",
                &r.aencoder,
                &a_items,
                "Sélectionner un encodeur...",
                360.0,
            ) {
                r.aencoder = v;
            }
            ui.end_row();
            label(ui, "Encodeur vidéo", r.encoder != or.encoder);
            if let Some(v) = combo(
                ui,
                "sortie-avancee-rec-encodeur",
                "Encodeur vidéo de l'enregistrement",
                &r.encoder,
                &v_items,
                "Sélectionner un encodeur...",
                360.0,
            ) {
                r.encoder = v;
            }
            ui.end_row();
            if r.encoder != "none" {
                label(
                    ui,
                    "Mise à l'échelle pour la Sortie",
                    r.rescale_filter != or.rescale_filter || r.rescale_res != or.rescale_res,
                );
                rescale_row(ui, "sortie-avancee-rec-echelle", &mut r.rescale_filter, &mut r.rescale_res, &rescales);
                ui.end_row();
            }
            label(ui, "Paramètres personnalisés du muxer", r.mux != or.mux);
            text(ui, "Paramètres personnalisés du muxer", &mut r.mux, 360.0);
            ui.end_row();
            check(ui, &mut r.split, or.split, "Fractionnement automatique des fichiers");
            let on = r.split;
            ui.add_enabled_ui(on, |ui| {
                let items: Items = (0..3).map(|i| (i.to_string(), SPLIT_LABELS[i].to_owned(), true)).collect();
                if let Some(v) = combo(
                    ui,
                    "sortie-avancee-fraction",
                    "Type de fractionnement",
                    &r.split_type.to_string(),
                    &items,
                    "",
                    300.0,
                ) {
                    r.split_type = v.parse().unwrap_or(0);
                }
            });
            ui.end_row();
            if r.split && r.split_type == 0 {
                label(ui, "Durée de la fraction", r.split_time != or.split_time);
                spin(ui, "Durée de la fraction", &mut r.split_time, 1..=525_600, " min", 1.0);
                ui.end_row();
            }
            if r.split && r.split_type == 1 {
                label(ui, "Taille du fractionnement", r.split_size != or.split_size);
                spin(ui, "Taille du fractionnement", &mut r.split_size, 20..=1_073_741_824, " MB", 10.0);
                ui.end_row();
            }
        });
        let r = &f.now.rec;
        if r.format != "flv" && r.tracks & 0x3f == 0 {
            note(ui, W_NO_TRACKS, true);
        } else if !warn.is_empty() {
            note(ui, &warn.join("\n\n"), false);
        }
    });
    if f.now.rec.encoder != "none" {
        group(ui, "Paramètres de l'encodeur", |ui| {
            encoder_view(ui, &mut f.rec_props, "recordEncoder.json");
        });
    }
}

fn adv_ffmpeg(ui: &mut egui::Ui, f: &mut OutputForm, o: &OutputValues) {
    let of = &o.ff;
    let rescales = f.rescales.clone();
    let info = f.ff_info;
    group(ui, "Paramètres FFmpeg", |ui| {
        note(
            ui,
            "La sortie personnalisée (FFmpeg) est proposée sans aucune garantie. Envisagez d'utiliser le type \
             d'enregistrement « Standard ».",
            false,
        );
        if info.is_none() {
            note(
                ui,
                "Bibliothèque FFmpeg d'OBS introuvable : le format et les encodeurs enregistrés sont gardés tels \
                 quels.",
                false,
            );
        }
        ui.add_space(6.0);
        grid(ui, "sortie-ffmpeg", |ui| {
            let x = &mut f.now.ff;
            label(ui, "Type de Sortie FFmpeg", x.to_file != of.to_file);
            let items = vec![
                ("file".to_owned(), "Sortie vers un fichier".to_owned(), true),
                ("url".to_owned(), "Sortie vers une URL".to_owned(), true),
            ];
            let cur = if x.to_file { "file" } else { "url" };
            if let Some(v) = combo(ui, "sortie-ffmpeg-type", "Type de Sortie FFmpeg", cur, &items, "", 300.0) {
                x.to_file = v == "file";
            }
            ui.end_row();
            label(ui, "Chemin d'accès ou URL", x.path != of.path || x.url != of.url);
            if x.to_file {
                path_row(ui, "Chemin d'accès ou URL", &mut x.path);
            } else {
                text(ui, "Chemin d'accès ou URL", &mut x.url, 360.0);
            }
            ui.end_row();
            if x.to_file {
                ui.label("");
                check(ui, &mut x.no_space, of.no_space, "Générer le nom du fichier sans espace");
                ui.end_row();
            }
            let fmt = info.and_then(|i| ff_format(i, &x.format, &x.mime));
            label(ui, "Format de conteneur", x.format != of.format || x.mime != of.mime);
            match info {
                Some(i) => {
                    // `LoadFormats` : « Format par défaut » puis les formats triés.
                    let formats = ff_formats(i);
                    let mut items: Items = vec![(String::new(), "Format par défaut".to_owned(), true)];
                    items.extend(formats.iter().enumerate().map(|(n, (_, l))| (n.to_string(), l.clone(), true)));
                    let cur = fmt
                        .and_then(|f| formats.iter().position(|(g, _)| std::ptr::eq(*g, f)))
                        .map_or_else(String::new, |n| n.to_string());
                    if let Some(v) = combo(ui, "sortie-ffmpeg-format", "Format de conteneur", &cur, &items, "", 360.0) {
                        match v.parse::<usize>().ok().and_then(|n| formats.get(n)) {
                            Some((g, _)) => {
                                x.format.clone_from(&g.name);
                                x.mime = g.mime_type.clone().unwrap_or_default();
                            }
                            None => {
                                x.format.clear();
                                x.mime.clear();
                            }
                        }
                        reset_ff_encoders(i, x);
                    }
                }
                None => {
                    let t = if x.format.is_empty() { "Format par défaut".to_owned() } else { x.format.clone() };
                    ui.label(RichText::new(t).color(ICON()));
                }
            }
            ui.end_row();
            label(ui, "Description du format de conteneur", false);
            let desc = match fmt {
                Some(g) => g.long_name.clone().unwrap_or_default(),
                None if x.format.is_empty() => "Codec audio/vidéo deviné à partir du chemin d'accès ou de l'URL".into(),
                None => String::new(),
            };
            ui.label(RichText::new(desc).color(ICON()));
            ui.end_row();
            label(ui, "Paramètres du muxer (le cas échéant)", x.mux != of.mux);
            text(ui, "Paramètres du muxer (le cas échéant)", &mut x.mux, 360.0);
            ui.end_row();

            // `SetAdvOutputFFmpegEnablement` : réglages actifs tant que
            // l'encodeur n'est pas désactivé (format par défaut : tout actif).
            let on = |name: &str, id: i64| fmt.is_none() || id != 0 || !name.is_empty();
            let von = on(&x.vencoder, x.vencoder_id);
            let aon = on(&x.aencoder, x.aencoder_id);
            ui.add_enabled_ui(von, |ui| label(ui, "Débit vidéo", x.vbitrate != of.vbitrate));
            ui.add_enabled_ui(von, |ui| spin(ui, "Débit vidéo", &mut x.vbitrate, 0..=1_000_000_000, " Kbps", 50.0));
            ui.end_row();
            ui.add_enabled_ui(von, |ui| label(ui, "Intervalle d'images clés (en images)", x.gop != of.gop));
            ui.add_enabled_ui(von, |ui| {
                spin(ui, "Intervalle d'images clés (en images)", &mut x.gop, 0..=1_000_000_000, "", 1.0)
            });
            ui.end_row();
            ui.add_enabled_ui(von, |ui| check(ui, &mut x.rescale, of.rescale, "Mise à l'échelle pour la Sortie"));
            let res_on = von && x.rescale;
            ui.add_enabled_ui(res_on, |ui| {
                edit_combo(ui, "sortie-ffmpeg-res", "Résolution de mise à l'échelle", &mut x.rescale_res, &rescales)
            });
            ui.end_row();
            ui.label("");
            let before = x.ignore_compat;
            check(
                ui,
                &mut x.ignore_compat,
                of.ignore_compat,
                "Afficher tous les codecs (même si potentiellement incompatibles)",
            );
            // `on_advOutFFIgnoreCompat_stateChanged` : listes rechargées,
            // encodeurs par défaut du format.
            if x.ignore_compat != before
                && let Some(i) = info
            {
                reset_ff_encoders(i, x);
            }
            ui.end_row();
            label(ui, "Encodeur vidéo", x.vencoder != of.vencoder || x.vencoder_id != of.vencoder_id);
            ff_encoder_row(ui, info, fmt, x, true);
            ui.end_row();
            let von = on(&x.vencoder, x.vencoder_id);
            ui.add_enabled_ui(von, |ui| {
                label(ui, "Paramètres de l'encodeur vidéo (le cas échéant)", x.vcustom != of.vcustom)
            });
            ui.add_enabled_ui(von, |ui| {
                text(ui, "Paramètres de l'encodeur vidéo (le cas échéant)", &mut x.vcustom, 360.0)
            });
            ui.end_row();
            ui.add_enabled_ui(aon, |ui| label(ui, "Débit audio", x.abitrate != of.abitrate));
            ui.add_enabled_ui(aon, |ui| spin(ui, "Débit audio", &mut x.abitrate, 32..=4096, " Kbps", 16.0));
            ui.end_row();
            ui.add_enabled_ui(aon, |ui| label(ui, "Piste audio", x.mixes != of.mixes));
            ui.add_enabled_ui(aon, |ui| tracks(ui, "Piste audio FFmpeg", &mut x.mixes));
            ui.end_row();
            label(ui, "Encodeur audio", x.aencoder != of.aencoder || x.aencoder_id != of.aencoder_id);
            ff_encoder_row(ui, info, fmt, x, false);
            ui.end_row();
            let aon = on(&x.aencoder, x.aencoder_id);
            ui.add_enabled_ui(aon, |ui| {
                label(ui, "Paramètres de l'encodeur audio (le cas échéant)", x.acustom != of.acustom)
            });
            ui.add_enabled_ui(aon, |ui| {
                text(ui, "Paramètres de l'encodeur audio (le cas échéant)", &mut x.acustom, 360.0)
            });
            ui.end_row();
        });
    });
}

/// Liste des encodeurs FFmpeg (`ReloadCodecs`), vide pour le format par
/// défaut comme dans OBS ; sans FFmpeg, l'encodeur enregistré en texte.
fn ff_encoder_row(ui: &mut egui::Ui, info: Option<&FfInfo>, fmt: Option<&FfFormat>, x: &mut FFmpeg, video: bool) {
    let name = if video { "Encodeur vidéo FFmpeg" } else { "Encodeur audio FFmpeg" };
    let salt = if video { "sortie-ffmpeg-vencodeur" } else { "sortie-ffmpeg-aencodeur" };
    let (Some(i), Some(g)) = (info, fmt) else {
        if info.is_some() {
            combo(ui, salt, name, "", &[], "", 360.0);
        } else {
            let cur = if video { &x.vencoder } else { &x.aencoder };
            let t = if cur.is_empty() { "Encodeur par défaut".to_owned() } else { cur.clone() };
            ui.label(RichText::new(t).color(ICON()));
        }
        return;
    };
    let list = ff_codecs(i, g, x.ignore_compat, video);
    let items: Items = list
        .iter()
        .map(|(c, l)| (c.as_ref().map_or_else(|| ff_key("", 0), |c| ff_key(&c.name, i64::from(c.id))), l.clone(), true))
        .collect();
    let cur = if video { ff_key(&x.vencoder, x.vencoder_id) } else { ff_key(&x.aencoder, x.aencoder_id) };
    if let Some(v) = combo(ui, salt, name, &cur, &items, "", 360.0)
        && let Some((c, _)) = list.iter().zip(&items).find(|(_, it)| it.0 == v).map(|(l, _)| l)
    {
        let (n, id) = c.as_ref().map_or((String::new(), 0), |c| (c.name.clone(), i64::from(c.id)));
        if video {
            (x.vencoder, x.vencoder_id) = (n, id);
        } else {
            (x.aencoder, x.aencoder_id) = (n, id);
        }
    }
}

fn adv_audio(ui: &mut egui::Ui, f: &mut OutputForm, o: &OutputValues) {
    let items: Items = audio_bitrates(f.surround).iter().map(|b| (b.to_string(), b.to_string(), true)).collect();
    for i in 0..6 {
        // `update_advanced_output_audio_tracks` : piste du stream (ou de la
        // VOD) gérée par la vidéo multipiste, sauf si l'enregistrement s'en sert.
        let n = i as i64 + 1;
        let st = &f.now.stream;
        let used = st.track == n || (f.vod_offered && st.vod && st.vod_track == n);
        let off = f.mtv && used && f.now.rec.tracks & (1 << i) == 0;
        group(ui, &format!("Piste {}", i + 1), |ui| {
            grid(ui, &format!("sortie-piste-{i}"), |ui| {
                ui.add_enabled_ui(!off, |ui| label(ui, "Débit audio", f.now.track_bitrate[i] != o.track_bitrate[i]));
                let name = format!("Débit audio de la piste {}", i + 1);
                let cur = f.now.track_bitrate[i].to_string();
                if let Some(v) = ui
                    .add_enabled_ui(!off, |ui| {
                        combo(ui, &format!("sortie-piste-debit-{i}"), &name, &cur, &items, "", 120.0)
                    })
                    .inner
                {
                    f.now.track_bitrate[i] = v.parse().unwrap_or(160);
                }
                ui.end_row();
                label(ui, "Nom", f.now.track_name[i] != o.track_name[i]);
                text(ui, &format!("Nom de la piste {}", i + 1), &mut f.now.track_name[i], 300.0);
                ui.end_row();
            });
        });
    }
}

fn adv_replay(ui: &mut egui::Ui, f: &mut OutputForm, o: &OutputValues) {
    let custom_ffmpeg = f.now.rec.ffmpeg;
    let (vbitrate, rc) = f.rec_rate();
    let lossless = rc == "lossless" || custom_ffmpeg;
    let max_mb = f.mem_max_mb();
    let var_rate = vbitrate != 0 && ["cbr", "vbr", "abr"].contains(&rc.to_ascii_lowercase().as_str());
    group(ui, "", |ui| {
        if custom_ffmpeg {
            note(
                ui,
                "Le tampon de relecture ne peut pas être utilisé lorsque le type d'enregistrement est défini sur \
                 Sortie personnalisée (FFmpeg).",
                false,
            );
        }
        ui.add_enabled_ui(!lossless, |ui| {
            check(ui, &mut f.now.rb, o.rb, "Activer le tampon de relecture");
        });
        let on = !lossless && f.now.rb;
        ui.add_enabled_ui(on, |ui| {
            grid(ui, "sortie-avancee-relecture", |ui| {
                label(ui, "Durée maximale d'un replay", f.now.rb_time != o.rb_time);
                spin(ui, "Durée maximale d'un replay", &mut f.now.rb_time, 5..=21600, " s", 1.0);
                ui.end_row();
                if !var_rate {
                    label(ui, "Mémoire maximale", f.now.rb_size != o.rb_size);
                    spin(ui, "Mémoire maximale", &mut f.now.rb_size, 20..=max_mb.max(20), " MB", 1.0);
                    ui.end_row();
                }
            });
            if var_rate {
                let abitrate: i64 =
                    (0..6).filter(|i| f.now.rec.tracks & (1 << i) != 0).map(|i| f.now.track_bitrate[i]).sum();
                estimate_note(ui, f.now.rb_time, vbitrate + abitrate, max_mb);
            } else {
                note(ui, ESTIMATE_UNKNOWN, false);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Avec le FFmpeg installé par OBS : listes et normalisation réelles.
    #[test]
    fn ffmpeg_d_obs_dans_la_page() {
        let Some(dir) = encoder_props::obs_bin_dir() else { return };
        let Some(info) = obs_platform::ffmpeg::probe(&dir) else { return };
        let mp4 = ff_format(&info, "mp4", "video/mp4").expect("mp4 proposé");
        let video = ff_codecs(&info, mp4, false, true);
        assert_eq!(video[0].1, "Désactiver l'encodeur");
        assert!(video.iter().any(|(_, l)| l.ends_with("(Encodeur par défaut)")));
        assert!(video.windows(2).skip(1).all(|w| w[0].1 <= w[1].1), "liste triée");
        // Tout afficher : au moins autant d'encodeurs.
        assert!(ff_codecs(&info, mp4, true, true).len() >= video.len());
        // Encodeur enregistré absent : celui par défaut du format.
        let mut x = FFmpeg {
            format: "mp4".into(),
            mime: "video/mp4".into(),
            vencoder: "inexistant".into(),
            vencoder_id: 9999,
            ..Default::default()
        };
        normalize_ff(&info, &mut x);
        assert_eq!(x.format, "mp4");
        assert_eq!((x.vencoder.clone(), x.vencoder_id), ff_default(mp4, true));
        // Vide avec l'identifiant 0 : « Désactiver l'encodeur », gardé.
        assert!(x.aencoder.is_empty() && x.aencoder_id == 0);
        // Type MIME différent : format introuvable, comme `SelectFormat`.
        let mut y = FFmpeg { format: "mp4".into(), ..Default::default() };
        normalize_ff(&info, &mut y);
        assert!(y.format.is_empty() && y.vencoder_id == 0);
    }
}
