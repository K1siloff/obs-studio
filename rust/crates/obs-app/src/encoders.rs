//! Encodeurs disponibles : ceux qu'OBS a chargés, lus dans la section
//! « Available Encoders » de son dernier journal (`LogEncoders`, qui écarte
//! déjà les encodeurs obsolètes et internes). Sans journal, seuls les
//! encodeurs logiciels livrés avec OBS sont proposés.
//!
//! Seules ces lignes du journal sont lues ; rien n'en est affiché d'autre
//! que l'identifiant et le nom de l'encodeur.

use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Encoder {
    pub id: String,
    pub name: String,
    pub video: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Encoders {
    pub list: Vec<Encoder>,
    /// Liste lue dans un journal d'OBS (sinon : repli logiciel).
    pub from_log: bool,
}

/// Codecs connus d'OBS (`builtin_codecs`).
pub(crate) fn known_codec(c: &str) -> Option<&'static str> {
    const BUILTIN: [&str; 11] =
        ["h264", "hevc", "av1", "prores", "aac", "opus", "alac", "flac", "pcm_s16le", "pcm_s24le", "pcm_f32le"];
    BUILTIN.into_iter().find(|b| *b == c)
}

/// `obs_get_encoder_codec` des encodeurs livrés avec OBS sous Windows.
pub(crate) fn codec_of(id: &str) -> Option<&'static str> {
    Some(match id {
        "obs_x264"
        | "obs_nvenc_h264_tex"
        | "obs_nvenc_h264_soft"
        | "ffmpeg_nvenc"
        | "jim_nvenc"
        | "h264_texture_amf"
        | "h264_fallback_amf"
        | "obs_qsv11"
        | "obs_qsv11_v2"
        | "obs_qsv11_soft"
        | "obs_qsv11_soft_v2" => "h264",
        "obs_nvenc_hevc_tex"
        | "obs_nvenc_hevc_soft"
        | "ffmpeg_hevc_nvenc"
        | "jim_hevc_nvenc"
        | "h265_texture_amf"
        | "h265_fallback_amf"
        | "obs_qsv11_hevc"
        | "obs_qsv11_hevc_soft" => "hevc",
        "obs_nvenc_av1_tex" | "obs_nvenc_av1_soft" | "jim_av1_nvenc" | "av1_texture_amf" | "av1_fallback_amf"
        | "obs_qsv11_av1" | "obs_qsv11_av1_soft" | "ffmpeg_svt_av1" | "ffmpeg_aom_av1" => "av1",
        "ffmpeg_aac" | "CoreAudio_AAC" | "libfdk_aac" | "mf_aac" => "aac",
        "ffmpeg_opus" => "opus",
        "ffmpeg_pcm_s16le" => "pcm_s16le",
        "ffmpeg_pcm_s24le" => "pcm_s24le",
        "ffmpeg_pcm_f32le" => "pcm_f32le",
        "ffmpeg_alac" => "alac",
        "ffmpeg_flac" => "flac",
        _ => return None,
    })
}

/// Réglages par défaut d'un encodeur vidéo qui comptent pour l'estimation
/// du tampon de relecture : `bitrate` et `rate_control` (`get_defaults`).
pub(crate) fn default_rate(id: &str) -> (i64, &'static str) {
    match id {
        "obs_x264" => (6000, "CBR"),
        "ffmpeg_nvenc" | "ffmpeg_hevc_nvenc" | "jim_nvenc" | "jim_hevc_nvenc" | "jim_av1_nvenc" => (2500, "CBR"),
        i if i.starts_with("obs_nvenc_") => (10000, "cbr"),
        i if i.starts_with("obs_qsv11") => (5000, "CBR"),
        i if i.contains("_amf") => (6000, "CBR"),
        "ffmpeg_svt_av1" | "ffmpeg_aom_av1" => (6000, "CBR"),
        _ => (0, ""),
    }
}

/// Lignes `\t- id (nom)` de la section « Available Encoders ».
pub(crate) fn parse(text: &str) -> Option<Vec<Encoder>> {
    let mut out = Vec::new();
    let mut video = None;
    let mut found = false;
    for line in text.lines() {
        // Les lignes du journal commencent par l'heure (`hh:mm:ss.mmm: `).
        let body = line.split_once(": ").map_or(line, |(_, b)| b);
        if body.trim_end() == "Available Encoders:" {
            found = true;
            out.clear();
            video = None;
            continue;
        }
        if !found {
            continue;
        }
        match body.trim() {
            "Video Encoders:" => video = Some(true),
            "Audio Encoders:" => video = Some(false),
            t if t.starts_with("- ") => {
                let Some(v) = video else { continue };
                let t = &t[2..];
                let (id, name) = match t.split_once(" (") {
                    Some((id, rest)) => (id, rest.strip_suffix(')').unwrap_or(rest)),
                    None => (t, t),
                };
                out.push(Encoder { id: id.to_owned(), name: name.to_owned(), video: v });
            }
            _ => {
                if video == Some(false) {
                    break;
                }
            }
        }
    }
    found.then_some(out)
}

impl Encoders {
    /// Dernier journal d'OBS qui donne la liste (`<obs>/logs`).
    pub fn load(obs_dir: Option<&Path>) -> Self {
        if let Some(dir) = obs_dir.map(|d| d.join("logs"))
            && let Ok(rd) = std::fs::read_dir(&dir)
        {
            let mut logs: Vec<(std::time::SystemTime, std::path::PathBuf)> = rd
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "txt"))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect();
            logs.sort_by_key(|a| std::cmp::Reverse(a.0));
            for (_, p) in logs.iter().take(8) {
                let Ok(bytes) = std::fs::read(p) else { continue };
                if let Some(list) = parse(&String::from_utf8_lossy(&bytes))
                    && !list.is_empty()
                {
                    return Self { list, from_log: true };
                }
            }
        }
        Self::fallback()
    }

    /// Encodeurs logiciels d'OBS sous Windows.
    pub fn fallback() -> Self {
        let e = |id: &str, name: &str, video| Encoder { id: id.into(), name: name.into(), video };
        Self {
            list: vec![
                e("obs_x264", "x264", true),
                e("ffmpeg_aac", "FFmpeg AAC", false),
                e("ffmpeg_opus", "FFmpeg Opus", false),
            ],
            from_log: false,
        }
    }

    /// `EncoderAvailable` : la liste, plus les identifiants de
    /// compatibilité qu'OBS enregistre en masqué à côté des nouveaux.
    pub fn available(&self, id: &str) -> bool {
        let has = |x: &str| self.list.iter().any(|e| e.id == x);
        has(id)
            || match id {
                "ffmpeg_nvenc" => has("obs_nvenc_h264_tex"),
                "ffmpeg_hevc_nvenc" => has("obs_nvenc_hevc_tex"),
                "obs_qsv11" => has("obs_qsv11_v2"),
                _ => false,
            }
    }

    pub fn video(&self) -> impl Iterator<Item = &Encoder> {
        self.list.iter().filter(|e| e.video)
    }

    pub fn audio(&self) -> impl Iterator<Item = &Encoder> {
        self.list.iter().filter(|e| !e.video)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_du_journal() {
        let log = "15:13:01.368: ---------------------------------\n\
                   15:13:01.368: Available Encoders:\n\
                   15:13:01.368:   Video Encoders:\n\
                   15:13:01.368: \t- obs_nvenc_h264_tex (NVIDIA NVENC H.264)\n\
                   15:13:01.368: \t- obs_x264 (x264)\n\
                   15:13:01.368:   Audio Encoders:\n\
                   15:13:01.368: \t- ffmpeg_aac (FFmpeg AAC)\n\
                   15:13:01.368: \t- ffmpeg_alac (FFmpeg ALAC (24-bit))\n\
                   15:13:01.520: Device for 'Audio Output Capture' ...\n";
        let list = parse(log).unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(
            list[0],
            Encoder { id: "obs_nvenc_h264_tex".into(), name: "NVIDIA NVENC H.264".into(), video: true }
        );
        assert_eq!(list[3].name, "FFmpeg ALAC (24-bit)");
        let e = Encoders { list, from_log: true };
        assert!(e.available("ffmpeg_nvenc"));
        assert!(!e.available("ffmpeg_hevc_nvenc"));
        assert_eq!(codec_of("obs_nvenc_h264_tex"), Some("h264"));
        assert!(parse("rien").is_none());
    }
}
