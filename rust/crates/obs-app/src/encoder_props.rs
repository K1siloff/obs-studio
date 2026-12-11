//! Propriétés des encodeurs vidéo (`get_defaults`, `get_properties`) pour
//! la page Sortie en mode avancé : x264 (`obs-x264`), NVENC (`obs-nvenc`),
//! AMF (`texture-amf.cpp`), SVT-AV1 et AOM AV1 (`obs-ffmpeg-av1.c`), mêmes
//! clés, bornes, listes et libellés français.
//!
//! Les capacités NVENC du GPU viennent de la sonde d'OBS
//! (`obs-nvenc-test.exe`), lancée comme le fait `nvenc_check`.

use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, Properties, PropertyContainer, TextType};
use std::sync::OnceLock;

/// `struct encoder_caps` d'`obs-nvenc` pour un codec.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NvCodec {
    pub supported: bool,
    pub bframes: i64,
    pub bref: i64,
    pub engines: i64,
    pub lookahead: bool,
    pub lossless: bool,
    pub ten_bit: bool,
    pub uhq: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NvCaps {
    pub devices: i64,
    pub driver_major: i64,
    pub h264: NvCodec,
    pub hevc: NvCodec,
    pub av1: NvCodec,
}

/// Lit la sortie de `obs-nvenc-test` (`nvenc_check`, `read_codec_caps`).
pub(crate) fn parse_nvenc(text: &str) -> Option<NvCaps> {
    let c = obs_config::Config::parse(text);
    if !c.get_bool("general", "nvenc_supported") {
        return None;
    }
    let codec = |s: &str| {
        let supported = c.get_bool(s, "codec_supported");
        if !supported {
            return NvCodec::default();
        }
        NvCodec {
            supported,
            bframes: c.get_int(s, "bframes"),
            bref: c.get_int(s, "bref"),
            engines: c.get_int(s, "engines"),
            lookahead: c.get_bool(s, "lookahead"),
            lossless: c.get_bool(s, "lossless"),
            ten_bit: c.get_bool(s, "10bit"),
            uhq: c.get_bool(s, "uhq"),
        }
    };
    let driver = c.get_string("general", "driver_ver").unwrap_or("0");
    Some(NvCaps {
        devices: c.get_int("general", "nvenc_devices"),
        driver_major: driver.split('.').next().and_then(|v| v.trim().parse().ok()).unwrap_or(0),
        h264: codec("h264"),
        hevc: codec("hevc"),
        av1: codec("av1"),
    })
}

/// Composants livrés par l'installateur à côté du programme, rangés comme
/// dans OBS : `composants/bin/64bit`, `composants/data`,
/// `composants/obs-plugins/64bit`.
pub(crate) fn bundled_bin_dir(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let p = exe.parent()?.join("composants").join("bin").join("64bit");
    p.join("avcodec-62.dll").is_file().then_some(p)
}

/// Dossier des bibliothèques d'OBS (`bin/64bit`) : celles livrées avec le
/// programme, sinon celles de l'OBS installé.
pub(crate) fn obs_bin_dir() -> Option<std::path::PathBuf> {
    static BUNDLED: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    BUNDLED
        .get_or_init(|| std::env::current_exe().ok().and_then(|e| bundled_bin_dir(&e)))
        .clone()
        .or_else(installed_obs_bin_dir)
}

/// Racine de ces composants (`bin`, `data`, `obs-plugins`).
pub(crate) fn obs_root() -> Option<std::path::PathBuf> {
    Some(obs_bin_dir()?.parent()?.parent()?.to_path_buf())
}

/// `bin/64bit` de l'OBS installé sur l'ordinateur.
pub(crate) fn installed_obs_bin_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_LOCAL_MACHINE;
        if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\OBS Studio")
            && let Ok(dir) = k.get_value::<String, _>("")
        {
            let p = std::path::Path::new(&dir).join("bin").join("64bit");
            if p.is_dir() {
                return Some(p);
            }
        }
        let p = std::path::PathBuf::from(r"C:\Program Files\obs-studio\bin\64bit");
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

/// Capacités NVENC, sondées une fois par session.
pub(crate) fn nvenc_caps() -> Option<NvCaps> {
    static CAPS: OnceLock<Option<NvCaps>> = OnceLock::new();
    *CAPS.get_or_init(|| {
        if cfg!(test) {
            return None;
        }
        let exe = obs_bin_dir()?.join("obs-nvenc-test.exe");
        let mut cmd = std::process::Command::new(exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let out = cmd.output().ok()?;
        parse_nvenc(&String::from_utf8_lossy(&out.stdout))
    })
}

fn vis(p: &mut Properties, name: &str, on: bool) {
    if let Some(x) = p.get_mut(name) {
        x.set_visible(on);
    }
}

/// Encodeurs dont les propriétés sont portées.
pub(crate) fn ported(id: &str) -> bool {
    matches!(
        id,
        "obs_x264"
            | "obs_nvenc_h264_tex"
            | "obs_nvenc_hevc_tex"
            | "obs_nvenc_av1_tex"
            | "h264_texture_amf"
            | "h265_texture_amf"
            | "av1_texture_amf"
            | "ffmpeg_svt_av1"
            | "ffmpeg_aom_av1"
    ) || qsv(id).is_some()
}

/// Encodeurs QSV (`obs-qsv11`) : codec et version de leurs réglages.
fn qsv(id: &str) -> Option<(&'static str, i32)> {
    Some(match id {
        "obs_qsv11" | "obs_qsv11_soft" => ("avc", 1),
        "obs_qsv11_v2" | "obs_qsv11_soft_v2" => ("avc", 2),
        "obs_qsv11_av1" | "obs_qsv11_av1_soft" => ("av1", 2),
        "obs_qsv11_hevc" | "obs_qsv11_hevc_soft" => ("hevc", 2),
        _ => return None,
    })
}

fn nv_codec(id: &str, caps: &NvCaps) -> (NvCodec, &'static str) {
    match id {
        "obs_nvenc_hevc_tex" => (caps.hevc, "hevc"),
        "obs_nvenc_av1_tex" => (caps.av1, "av1"),
        _ => (caps.h264, "h264"),
    }
}

/// `get_defaults` de l'encodeur.
pub(crate) fn defaults(id: &str, caps: &NvCaps, s: &mut Data) {
    match id {
        "obs_x264" => {
            s.set_default_int("bitrate", 6000);
            s.set_default_bool("use_bufsize", false);
            s.set_default_int("buffer_size", 6000);
            s.set_default_int("keyint_sec", 0);
            s.set_default_int("crf", 23);
            s.set_default_bool("vfr", false);
            s.set_default_string("rate_control", "CBR");
            s.set_default_string("preset", "veryfast");
            s.set_default_string("profile", "");
            s.set_default_string("tune", "");
            s.set_default_string("x264opts", "");
            s.set_default_bool("repeat_headers", false);
        }
        "obs_nvenc_h264_tex" | "obs_nvenc_hevc_tex" | "obs_nvenc_av1_tex" => {
            let (c, codec) = nv_codec(id, caps);
            s.set_default_int("bitrate", 10000);
            s.set_default_int("max_bitrate", 10000);
            s.set_default_int("target_quality", 20);
            s.set_default_int("keyint_sec", 0);
            s.set_default_int("cqp", 20);
            s.set_default_int("device", -1);
            s.set_default_int("bf", if c.bframes > 0 { 2 } else { 0 });
            s.set_default_string("rate_control", "cbr");
            s.set_default_string("preset", "p5");
            s.set_default_string("multipass", "qres");
            s.set_default_string("tune", "hq");
            s.set_default_string("profile", if codec != "h264" { "main" } else { "high" });
            s.set_default_bool("adaptive_quantization", true);
            s.set_default_bool("lookahead", c.lookahead);
            s.set_default_bool("repeat_headers", false);
            s.set_default_bool("force_cuda_tex", false);
            s.set_default_bool("disable_scenecut", false);
        }
        "h264_texture_amf" => {
            s.set_default_string("rate_control", "CBR");
            s.set_default_int("bitrate", 6000);
            s.set_default_int("cqp", 20);
            s.set_default_string("preset", "quality");
            s.set_default_string("profile", "high");
            s.set_default_int("bf", 2);
        }
        "h265_texture_amf" => {
            s.set_default_string("rate_control", "CBR");
            s.set_default_int("bitrate", 6000);
            s.set_default_int("cqp", 20);
            s.set_default_string("preset", "quality");
        }
        "av1_texture_amf" => {
            s.set_default_int("bitrate", 6000);
            s.set_default_int("cqp", 20);
            s.set_default_string("rate_control", "CBR");
            s.set_default_string("preset", "highQuality");
            s.set_default_int("bf", 2);
        }
        "ffmpeg_svt_av1" | "ffmpeg_aom_av1" => {
            s.set_default_int("bitrate", 6000);
            s.set_default_int("keyint_sec", 0);
            s.set_default_int("cqp", 50);
            s.set_default_string("rate_control", "CBR");
            s.set_default_int("preset", 8);
        }
        _ => {
            if let Some((codec, ver)) = qsv(id) {
                s.set_default_string("target_usage", "TU4");
                s.set_default_int("bitrate", 5000);
                s.set_default_int("max_bitrate", 6000);
                s.set_default_string("profile", if codec == "avc" { "high" } else { "main" });
                s.set_default_string("rate_control", "CBR");
                s.set_default_int("__ver", i64::from(ver));
                for k in ["cqp", "qpi", "qpp", "qpb", "icq_quality"] {
                    s.set_default_int(k, 23);
                }
                s.set_default_int("keyint_sec", 0);
                s.set_default_string("latency", "normal");
                s.set_default_int("bframes", 3);
                s.set_default_bool("repeat_headers", false);
            }
        }
    }
}

/// `get_properties` de l'encodeur, `None` s'il n'est pas porté.
pub(crate) fn properties(id: &str, caps: &NvCaps) -> Option<Properties> {
    let mut p = Properties::new();
    match id {
        "obs_x264" => x264(&mut p),
        "obs_nvenc_h264_tex" | "obs_nvenc_hevc_tex" | "obs_nvenc_av1_tex" => nvenc(&mut p, id, caps),
        "h264_texture_amf" => amf(&mut p, "avc"),
        "h265_texture_amf" => amf(&mut p, "hevc"),
        "av1_texture_amf" => amf(&mut p, "av1"),
        "ffmpeg_svt_av1" => av1(&mut p, true),
        "ffmpeg_aom_av1" => av1(&mut p, false),
        _ => {
            let (codec, ver) = qsv(id)?;
            qsv_props(&mut p, codec, ver);
        }
    }
    Some(p)
}

fn x264(p: &mut Properties) {
    if let Some(l) = p.add_list("rate_control", "Contrôle du débit", ComboType::List, ComboFormat::String) {
        for v in ["CBR", "ABR", "VBR", "CRF"] {
            l.list_add_string(v, v);
        }
        // `rate_control_modified`.
        l.set_modified_callback(|props, _, s| {
            let rc = s.get_string("rate_control").to_ascii_uppercase();
            let use_buf = s.get_bool("use_bufsize");
            let abr = rc == "CBR" || rc == "ABR";
            let crf = rc == "CRF";
            vis(props, "crf", !abr);
            vis(props, "bitrate", !crf);
            vis(props, "use_bufsize", !crf);
            vis(props, "buffer_size", !crf && use_buf);
            true
        });
    }
    if let Some(n) = p.add_int("bitrate", "Débit", 50, 10_000_000, 50) {
        n.int_set_suffix(Some(" Kbps"));
    }
    if let Some(b) = p.add_bool("use_bufsize", "Utiliser une taille de tampon personnalisée") {
        // `use_bufsize_modified`.
        b.set_modified_callback(|props, _, s| {
            let crf = s.get_string("rate_control").eq_ignore_ascii_case("CRF");
            vis(props, "buffer_size", s.get_bool("use_bufsize") && !crf);
            true
        });
    }
    p.add_int("buffer_size", "Taille du tampon", 0, 10_000_000, 1);
    p.add_int("crf", "CRF", 0, 51, 1);
    if let Some(n) = p.add_int("keyint_sec", "Intervalle d'images clés (0 = auto)", 0, 20, 1) {
        n.int_set_suffix(Some(" s"));
    }
    if let Some(l) = p.add_list(
        "preset",
        "Pré-réglages (plus rapide = charge CPU plus faible)",
        ComboType::List,
        ComboFormat::String,
    ) {
        // `x264_preset_names`.
        for v in
            ["ultrafast", "superfast", "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow", "placebo"]
        {
            l.list_add_string(v, v);
        }
    }
    if let Some(l) = p.add_list("profile", "Profil", ComboType::List, ComboFormat::String) {
        l.list_add_string("(Aucun)", "");
        for v in ["baseline", "main", "high"] {
            l.list_add_string(v, v);
        }
    }
    if let Some(l) = p.add_list("tune", "Réglage fin", ComboType::List, ComboFormat::String) {
        l.list_add_string("(Aucun)", "");
        // `x264_tune_names`.
        for v in ["film", "animation", "grain", "stillimage", "psnr", "ssim", "fastdecode", "zerolatency"] {
            l.list_add_string(v, v);
        }
    }
    p.add_text("x264opts", "Options x264 (séparées par un espace)", TextType::Default);
    if let Some(b) = p.add_bool("repeat_headers", "repeat_headers") {
        b.set_visible(false);
    }
}

fn nvenc(p: &mut Properties, id: &str, caps: &NvCaps) {
    let (c, codec) = nv_codec(id, caps);
    if let Some(l) = p.add_list("rate_control", "Contrôle du débit", ComboType::List, ComboFormat::String) {
        l.list_add_string("Débit constant", "CBR");
        l.list_add_string("QP Constant", "CQP");
        l.list_add_string("Débit variable (VBR)", "VBR");
        l.list_add_string("Débit variable avec Qualité ciblée", "CQVBR");
        if c.lossless {
            l.list_add_string("Sans perte", "lossless");
        }
        l.set_modified_callback(|props, _, s| {
            let rc = s.get_string("rate_control");
            let cqp = rc == "CQP";
            let vbr = rc == "VBR";
            let cqvbr = rc == "CQVBR";
            let lossless = rc == "lossless";
            vis(props, "bitrate", !cqp && !lossless && !cqvbr);
            vis(props, "max_bitrate", vbr || cqvbr);
            vis(props, "target_quality", cqvbr);
            vis(props, "cqp", cqp);
            vis(props, "preset", !lossless);
            vis(props, "tune", !lossless);
            vis(props, "adaptive_quantization", !lossless);
            true
        });
    }
    let max = (u32::MAX / 1000) as i32;
    if let Some(n) = p.add_int("bitrate", "Débit", 50, max, 50) {
        n.int_set_suffix(Some(" Kbps"));
    }
    let q = if codec == "av1" { 63 } else { 51 };
    p.add_int("target_quality", "Qualité ciblée", 1, q, 1);
    if let Some(n) = p.add_int("max_bitrate", "Débit maximal (0 = Pas de limite)", 0, max, 50) {
        n.int_set_suffix(Some(" Kbps"));
    }
    p.add_int("cqp", "QP Constant", 1, q, 1);
    if let Some(n) = p.add_int("keyint_sec", "Intervalle d'images (en secondes, 0 = Auto)", 0, 10, 1) {
        n.int_set_suffix(Some(" s"));
    }
    if let Some(l) = p.add_list("preset", "Pré-réglage", ComboType::List, ComboFormat::String) {
        for (v, n) in [
            ("p1", "P1 : Le plus rapide (Qualité : Très Mauvaise)"),
            ("p2", "P2 : Très rapide (Qualité : Mauvaise)"),
            ("p3", "P3 : Rapide (Qualité : Basse)"),
            ("p4", "P4 : Moyen (Qualité : Moyenne)"),
            ("p5", "P5 : Lent (Qualité : Bonne)"),
            ("p6", "P6 : Très lent (Qualité : Meilleure)"),
            ("p7", "P7 : Le plus lent (Qualité : Excellente)"),
        ] {
            l.list_add_string(n, v);
        }
    }
    if let Some(l) = p.add_list("tune", "Réglage fin", ComboType::List, ComboFormat::String) {
        if c.uhq {
            l.list_add_string("Très Haute Qualité (lent, non recommandé)", "uhq");
        }
        l.list_add_string("Haute Qualité", "hq");
        l.list_add_string("Faible Latence", "ll");
        l.list_add_string("Très Faible Latence", "ull");
    }
    if let Some(l) = p.add_list("multipass", "Mode : Passes multiples", ComboType::List, ComboFormat::String) {
        l.list_add_string("Passe unique", "disabled");
        l.list_add_string("Double passe (Quart de résolution)", "qres");
        l.list_add_string("Double passe (Résolution pleine)", "fullres");
    }
    if let Some(l) = p.add_list("profile", "Profil", ComboType::List, ComboFormat::String) {
        match codec {
            "hevc" => {
                if c.ten_bit {
                    l.list_add_string("main10", "main10");
                }
                l.list_add_string("main", "main");
            }
            "av1" => {
                l.list_add_string("main", "main");
            }
            _ => {
                // OBS est compilé avec le SDK NVENC 13.
                if c.ten_bit {
                    l.list_add_string("high10", "high10");
                }
                for v in ["high", "main", "baseline"] {
                    l.list_add_string(v, v);
                }
            }
        }
    }
    if let Some(b) = p.add_bool("lookahead", "Prédiction (Look-ahead)") {
        b.set_long_description(Some(
            "Active la prédiction \n\nSi activée, cette fonctionnalité augmentera la qualité visuelle en déterminant \
             une meilleure distribution des débits au travers d'une analyse des prochaines images \nCela augmentera \
             l'utilisation de la carte graphique et la latence",
        ));
    }
    if let Some(b) = p.add_bool("adaptive_quantization", "Quantification adaptative") {
        b.set_long_description(Some(
            "Active la quantification adaptative temporelle/spatiale, ce qui optimise l'utilisation du débit pour \
             amélioration de la qualité visuelle, \nspécifiquement dans les situations avec du mouvement élevé, au \
             prix d'une utilisation de la carte graphique élevée. \n\n Anciennement connu sous le nom de \"Réglage \
             psycho-visuel\"",
        ));
    }
    if caps.devices > 1 {
        p.add_int("device", "GPU", -1, caps.devices as i32, 1);
    }
    if c.bframes > 0 {
        p.add_int("bf", "B-frames", 0, c.bframes as i32, 1);
    }
    if c.bref != 0
        && codec != "h264"
        && let Some(l) = p.add_list("bframe_ref_mode", "B-Frames de Référence", ComboType::List, ComboFormat::Int)
    {
        // `NV_ENC_BFRAME_REF_MODE_*`.
        l.list_add_int("Désactivé", 0);
        if c.bref & 1 != 0 {
            l.list_add_int("Tous", 1);
        }
        if c.bref & 2 != 0 {
            l.list_add_int("Uniquement les B-Frames intermédiaires", 2);
        }
    }
    // Encodage splitté : GPU qui encode l'AV1 (série 40 et après), plusieurs
    // puces, pilote 555+ (`has_broken_split_encoding`).
    if caps.av1.supported
        && c.engines > 1
        && caps.driver_major >= 555
        && (codec == "hevc" || codec == "av1")
        && let Some(l) = p.add_list("split_encode", "Encodage splitté", ComboType::List, ComboFormat::Int)
    {
        // `NV_ENC_SPLIT_*_MODE` du SDK NVENC.
        l.list_add_int("Automatique", 0);
        l.list_add_int("Désactivé", 15);
        l.list_add_int("Division par deux", 2);
        if c.engines > 2 {
            l.list_add_int("Division par trois", 3);
        }
        if c.engines > 3 {
            l.list_add_int("Division par quatre", 4);
        }
    }
    if let Some(t) = p.add_text("opts", "Paramètres personnalisés de l'encodeur", TextType::Default) {
        t.set_long_description(Some(
            "Séparation de la liste d'options à appliquer sur le contrôle de taux et les paramètres du codec, \nbasé \
             sur leurs noms dans l'entête nvEncodeAPI. \ne.g. \"lookaheadDepth=16 aqStrength=4\"",
        ));
    }
    for k in ["repeat_headers", "force_cuda_tex", "disable_scenecut"] {
        if let Some(b) = p.add_bool(k, k) {
            b.set_visible(false);
        }
    }
}

fn amf(p: &mut Properties, codec: &str) {
    if let Some(l) = p.add_list("rate_control", "Contrôle du débit", ComboType::List, ComboFormat::String) {
        for v in ["CBR", "CQP", "VBR", "VBR_LAT", "QVBR", "HQVBR", "HQCBR"] {
            l.list_add_string(v, v);
        }
        l.set_modified_callback(|props, _, s| {
            let rc = s.get_string("rate_control");
            let cqp = rc.eq_ignore_ascii_case("CQP");
            let qvbr = rc.eq_ignore_ascii_case("QVBR");
            vis(props, "bitrate", !cqp && !qvbr);
            vis(props, "cqp", cqp || qvbr);
            true
        });
    }
    if let Some(n) = p.add_int("bitrate", "Débit", 50, 100_000, 50) {
        n.int_set_suffix(Some(" Kbps"));
    }
    p.add_int("cqp", "Niveau CQ", 0, if codec == "av1" { 63 } else { 51 }, 1);
    if let Some(n) = p.add_int("keyint_sec", "Intervalle d'images clés (0 = auto)", 0, 10, 1) {
        n.int_set_suffix(Some(" s"));
    }
    if let Some(l) = p.add_list("preset", "Préréglage", ComboType::List, ComboFormat::String) {
        if codec == "av1" {
            l.list_add_string("Haute qualité", "highQuality");
        }
        l.list_add_string("Qualité", "quality");
        l.list_add_string("Équilibré", "balanced");
        l.list_add_string("Vitesse", "speed");
    }
    if codec != "hevc"
        && let Some(l) = p.add_list("profile", "Profil", ComboType::List, ComboFormat::String)
    {
        if codec == "avc" {
            l.list_add_string("high", "high");
        }
        l.list_add_string("main", "main");
        if codec == "avc" {
            l.list_add_string("baseline", "baseline");
        }
    }
    if let Some(b) = p.add_bool("pre_analysis", "Pré-analyse") {
        b.set_long_description(Some(
            "Permet d'améliorer la qualité d'encodage au détriment des performances en calculant des mesures \
             supplémentaires telles que l'activité et la complexité spatiale.",
        ));
    }
    if codec != "hevc" {
        p.add_int("bf", "Nombre maximal de B-frames", 0, 5, 1);
    }
    if let Some(t) = p.add_text("ffmpeg_opts", "Options de FFmpeg / AMF", TextType::Default) {
        t.set_long_description(Some(
            "Utilisé pour spécifier des options personnalisées pour AMF ou FFmpeg. Par exemple, \"level=5.2 \
             profile=main\". Vérifiez la documentation de l'encodeur AMF pour plus de détails.",
        ));
    }
}

/// Anciennes valeurs de latence (`update_latency`).
fn qsv_update_latency(s: &mut Data) {
    let mut update = false;
    let mut async_depth = 4;
    if s.item("async_depth").is_some() {
        async_depth = s.get_int("async_depth");
        s.erase("async_depth");
        update = true;
    }
    let mut la_depth = 15;
    if s.item("la_depth").is_some() {
        la_depth = s.get_int("la_depth");
        s.erase("la_depth");
        update = true;
    }
    let rc = s.get_string("rate_control").to_owned();
    let lookahead = match rc.to_ascii_uppercase().as_str() {
        "LA_CBR" => Some("CBR"),
        "LA_VBR" => Some("VBR"),
        "LA_ICQ" => Some("ICQ"),
        _ => None,
    };
    if let Some(v) = lookahead {
        s.set_string("rate_control", v);
    }
    if update {
        let latency = if lookahead.is_some() {
            if la_depth == 0 || la_depth >= 15 { "normal" } else { "low" }
        } else if async_depth != 1 {
            "normal"
        } else {
            "ultra-low"
        };
        s.set_string("latency", latency);
    }
}

/// Anciens noms de vitesse et de contrôle du débit (`update_targetusage`,
/// `update_ratecontrol`).
fn qsv_update_names(s: &mut Data) {
    let tu = match s.get_string("target_usage").to_ascii_lowercase().as_str() {
        "veryslow" | "quality" => Some("TU1"),
        "slower" => Some("TU2"),
        "slow" => Some("TU3"),
        "medium" | "balanced" => Some("TU4"),
        "fast" => Some("TU5"),
        "faster" => Some("TU6"),
        "veryfast" | "speed" => Some("TU7"),
        _ => None,
    };
    if let Some(v) = tu {
        s.set_string("target_usage", v);
    }
    match s.get_string("rate_control").to_ascii_uppercase().as_str() {
        "VCM" => s.set_string("rate_control", "CBR"),
        "AVBR" => s.set_string("rate_control", "VBR"),
        _ => {}
    }
}

/// `obs_qsv_props`. ICQ demande un processeur Haswell ou plus récent : OBS
/// le propose aussi quand la plateforme est inconnue, ce qui est fait ici.
fn qsv_props(p: &mut Properties, codec: &str, ver: i32) {
    if let Some(l) = p.add_list("rate_control", "Contrôle du débit", ComboType::List, ComboFormat::String) {
        for v in ["CBR", "VBR", "CQP", "ICQ"] {
            l.list_add_string(v, v);
        }
        l.set_modified_callback(|props, _, s| {
            let rc = s.get_string("rate_control").to_ascii_uppercase();
            vis(props, "max_bitrate", rc == "VBR");
            vis(props, "bitrate", !(rc == "CQP" || rc == "ICQ"));
            for k in ["qpi", "qpb", "qpp", "cqp"] {
                vis(props, k, rc == "CQP");
            }
            vis(props, "icq_quality", rc == "ICQ");
            qsv_update_latency(s);
            qsv_update_names(s);
            true
        });
    }
    if let Some(n) = p.add_int("bitrate", "Débit", 50, 10_000_000, 50) {
        n.int_set_suffix(Some(" Kbps"));
    }
    if let Some(n) = p.add_int("max_bitrate", "Débit maximal", 50, 10_000_000, 50) {
        n.int_set_suffix(Some(" Kbps"));
    }
    if ver >= 2 {
        p.add_int("cqp", "CQP", 1, if codec == "av1" { 63 } else { 51 }, 1);
    } else {
        p.add_int("qpi", "QPI", 1, 51, 1);
        p.add_int("qpp", "QPP", 1, 51, 1);
        p.add_int("qpb", "QPB", 1, 51, 1);
    }
    p.add_int("icq_quality", "Qualité ICQ", 1, 51, 1);
    if let Some(l) = p.add_list("target_usage", "Utilisation ciblée", ComboType::List, ComboFormat::String) {
        for (v, n) in [
            ("TU1", "TU1 : La plus lente (meilleure qualité)"),
            ("TU2", "TU2 : Plus lente"),
            ("TU3", "TU3 : Lente"),
            ("TU4", "TU4 : Équilibrée (qualité moyenne)"),
            ("TU5", "TU5 : Rapide"),
            ("TU6", "TU6 : Plus rapide"),
            ("TU7", "TU7 : La plus rapide (meilleures performances)"),
        ] {
            l.list_add_string(n, v);
        }
    }
    if let Some(l) = p.add_list("profile", "Profil", ComboType::List, ComboFormat::String) {
        let names: &[&str] = match codec {
            "avc" => &["high", "main", "baseline"],
            "av1" => &["main"],
            _ => &["main", "main10"],
        };
        for v in names {
            l.list_add_string(v, v);
        }
    }
    if let Some(n) = p.add_int("keyint_sec", "Intervalle d'images clés (0 = auto)", 0, 20, 1) {
        n.int_set_suffix(Some(" s"));
    }
    if let Some(l) = p.add_list("latency", "Latence", ComboType::List, ComboFormat::String) {
        for v in ["ultra-low", "low", "normal"] {
            l.list_add_string(v, v);
        }
        l.set_long_description(Some(
            "Il y a un compromis entre latence et qualité.\nSi vous souhaitez une qualité supérieure, sélectionnez \
             le mode 'normal' qui peut engendrer plus de 2s de latence.\nSi vous avez besoin d'une latence \
             inférieure à 500 ms, sélectionnez le mode 'latence ultra faible'.",
        ));
    }
    p.add_int("bframes", "Images B", 0, 3, 1);
}

fn av1(p: &mut Properties, svt: bool) {
    if let Some(l) = p.add_list("rate_control", "Contrôle du débit", ComboType::List, ComboFormat::String) {
        for v in ["CBR", "CQP", "VBR"] {
            l.list_add_string(v, v);
        }
        l.set_modified_callback(|props, _, s| {
            let rc = s.get_string("rate_control");
            let cqp = rc.eq_ignore_ascii_case("CQP");
            vis(props, "bitrate", !cqp);
            vis(props, "max_bitrate", rc.eq_ignore_ascii_case("VBR"));
            vis(props, "cqp", cqp);
            true
        });
    }
    if let Some(n) = p.add_int("bitrate", "Débit", 50, 300_000, 50) {
        n.int_set_suffix(Some(" Kbps"));
    }
    p.add_int("cqp", "Niveau CQ", 1, 63, 1);
    if let Some(n) = p.add_int("keyint_sec", "Intervalle d'images clés (0 = auto)", 0, 10, 1) {
        n.int_set_suffix(Some(" s"));
    }
    if let Some(l) = p.add_list("preset", "Préréglage", ComboType::List, ComboFormat::Int) {
        if svt {
            for (n, v) in [
                ("Very likely too slow (6)", 6),
                ("Probably too slow (7)", 7),
                ("Seems okay (8)", 8),
                ("Might be better (9)", 9),
                ("A little bit faster? (10)", 10),
                ("Hmm, not bad speed (11)", 11),
                ("Whoa, although quality might be not so great (12)", 12),
            ] {
                l.list_add_int(n, v);
            }
        } else {
            for (n, v) in [("Probably too slow (7)", 7), ("Okay (8)", 8), ("Fast (9)", 9), ("Fastest (10)", 10)] {
                l.list_add_int(n, v);
            }
        }
    }
    p.add_text("ffmpeg_opts", "Options FFmpeg", TextType::Default);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonde_nvenc_et_proprietes() {
        let caps = parse_nvenc(
            "[general]\ndriver_ver=621.01\nnvenc_devices=1\nnvenc_supported=true\n\
             [h264]\ncodec_supported=1\nbframes=7\nlookahead=1\nlossless=1\n10bit=1\nbref=3\nengines=2\nuhq=1\n\
             [hevc]\ncodec_supported=1\nbframes=5\nbref=3\nengines=2\n10bit=1\n\
             [av1]\ncodec_supported=1\nbframes=31\nbref=7\nengines=2\n",
        )
        .unwrap();
        assert_eq!(caps.driver_major, 621);
        assert_eq!(caps.h264.bframes, 7);
        assert!(caps.h264.lossless && !caps.hevc.lossless);
        let p = properties("obs_nvenc_h264_tex", &caps).unwrap();
        assert!(p.contains("bf") && !p.contains("split_encode") && !p.contains("bframe_ref_mode"));
        let p = properties("obs_nvenc_hevc_tex", &caps).unwrap();
        assert!(p.contains("split_encode") && p.contains("bframe_ref_mode"));
        // Débit constant : la qualité ciblée est cachée.
        let mut s = Data::new();
        defaults("obs_nvenc_h264_tex", &caps, &mut s);
        let mut p = properties("obs_nvenc_h264_tex", &caps).unwrap();
        s.set_string("rate_control", "CQVBR");
        p.apply_settings(&mut s);
        assert!(p.get("target_quality").unwrap().visible() && !p.get("bitrate").unwrap().visible());
        assert!(parse_nvenc("[general]\nnvenc_supported=false\n").is_none());
        // QSV : anciens réglages convertis par le rappel du contrôle du débit.
        let mut s = Data::new();
        s.set_string("rate_control", "LA_VBR");
        s.set_int("la_depth", 10);
        s.set_string("target_usage", "veryfast");
        defaults("obs_qsv11_v2", &caps, &mut s);
        let mut p = properties("obs_qsv11_v2", &caps).unwrap();
        p.apply_settings(&mut s);
        assert_eq!(s.get_string("rate_control"), "VBR");
        assert_eq!(s.get_string("latency"), "low");
        assert_eq!(s.get_string("target_usage"), "TU7");
        assert!(s.item("la_depth").is_none());
        // Le rappel juge la visibilité avant la conversion (comme OBS) ; la
        // vue, redessinée, la juge ensuite sur « VBR ».
        p.apply_settings(&mut s);
        assert!(p.get("max_bitrate").unwrap().visible() && !p.get("cqp").unwrap().visible());
        assert!(properties("obs_qsv11", &caps).unwrap().contains("qpi"));
    }
}
