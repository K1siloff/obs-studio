//! Types de filtres d'obs-filters : nom affiché (traduction française du
//! module, l'anglais quand elle manque), drapeaux de sortie tels que libobs
//! les enregistre, `get_defaults` et `get_properties` de chacun, rappels
//! compris (`key_type_changed`, `relative_clicked`, `limit_cx_clicked`,
//! `sampling_modified`, `transform_changed`, `gamma_changed`,
//! `noise_suppress_method_modified`).

use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, PathType, Properties, PropertyContainer, TextType};

/// `OBS_SOURCE_VIDEO`.
pub const VIDEO: u32 = 1 << 0;
/// `OBS_SOURCE_AUDIO`.
pub const AUDIO: u32 = 1 << 1;
/// `OBS_SOURCE_ASYNC`.
pub const ASYNC: u32 = 1 << 2;

/// Un type de filtre.
#[derive(Clone, Copy, Debug)]
pub struct FilterType {
    /// Identifiant sans version (`id` du fichier).
    pub id: &'static str,
    /// Identifiant versionné (`versioned_id`).
    pub versioned: &'static str,
    pub name: &'static str,
    /// Drapeaux après `obs_register_source` : un filtre sans vidéo y
    /// devient asynchrone.
    pub flags: u32,
    /// `OBS_SOURCE_CAP_OBSOLETE` : absent du menu Ajouter.
    pub obsolete: bool,
}

const fn t(id: &'static str, versioned: &'static str, name: &'static str, flags: u32, obsolete: bool) -> FilterType {
    FilterType { id, versioned, name, flags, obsolete }
}

const AUDIO_FILTER: u32 = AUDIO | ASYNC;

/// Filtres enregistrés par obs-filters (`obs_module_load`), dans son ordre.
pub const TYPES: &[FilterType] = &[
    t("mask_filter", "mask_filter", "Masque d'image/mélange", VIDEO, true),
    t("mask_filter", "mask_filter_v2", "Masque d'image/mélange", VIDEO, false),
    t("crop_filter", "crop_filter", "Rogner / Encadrer", VIDEO, false),
    t("gain_filter", "gain_filter", "Gain", AUDIO_FILTER, false),
    t("basic_eq_filter", "basic_eq_filter", "Égaliseur 3 bandes", AUDIO_FILTER, false),
    t("hdr_tonemap_filter", "hdr_tonemap_filter", "Mappage tonal HDR", VIDEO, false),
    t("sdr_on_hdr_filter", "sdr_on_hdr_filter", "Composition SDR sur HDR (Override)", VIDEO, false),
    t("color_filter", "color_filter", "Correction des couleurs", VIDEO, true),
    t("color_filter", "color_filter_v2", "Correction des couleurs", VIDEO, false),
    t("scale_filter", "scale_filter", "Mise à l’échelle / Rapport d'affichage", VIDEO, false),
    t("scroll_filter", "scroll_filter", "Défilement", VIDEO, false),
    t("gpu_delay", "gpu_delay", "Délai de rendu", VIDEO, false),
    t("color_key_filter", "color_key_filter", "Incrustation par couleur", VIDEO, true),
    t("color_key_filter", "color_key_filter_v2", "Incrustation par couleur", VIDEO, false),
    t("clut_filter", "clut_filter", "Appliquer un LUT", VIDEO, false),
    t("sharpness_filter", "sharpness_filter", "Accentuer", VIDEO, true),
    t("sharpness_filter", "sharpness_filter_v2", "Accentuer", VIDEO, false),
    t("chroma_key_filter", "chroma_key_filter", "Incrustation par chrominance (Chroma Key)", VIDEO, true),
    t("chroma_key_filter", "chroma_key_filter_v2", "Incrustation par chrominance (Chroma Key)", VIDEO, false),
    t("async_delay_filter", "async_delay_filter", "Retard vidéo (asynchrone)", VIDEO | ASYNC, false),
    t("noise_suppress_filter", "noise_suppress_filter", "Suppression du bruit", AUDIO_FILTER, true),
    t("noise_suppress_filter", "noise_suppress_filter_v2", "Suppression du bruit", AUDIO_FILTER, false),
    t("invert_polarity_filter", "invert_polarity_filter", "Inverser la polarité", AUDIO_FILTER, false),
    t("noise_gate_filter", "noise_gate_filter", "Noise Gate", AUDIO_FILTER, false),
    t("compressor_filter", "compressor_filter", "Compresseur", AUDIO_FILTER, false),
    t("limiter_filter", "limiter_filter", "Limiteur", AUDIO_FILTER, false),
    t("expander_filter", "expander_filter", "Expandeur", AUDIO_FILTER, false),
    t("upward_compressor_filter", "upward_compressor_filter", "Compresseur vers le haut", AUDIO_FILTER, false),
    t("luma_key_filter", "luma_key_filter", "Incrustation par luminance (Luma Key)", VIDEO, true),
    t("luma_key_filter", "luma_key_filter_v2", "Incrustation par luminance (Luma Key)", VIDEO, false),
];

/// « User-defined shader » d'obs-shaderfilter, réécrit ici
/// (`shader_filter.rs`).
const SHADER: FilterType = FilterType {
    id: crate::shader_filter::ID,
    versioned: crate::shader_filter::ID,
    name: crate::shader_filter::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Move transition override » de Move (`move_transition.rs`) : laisse
/// passer l'image, ses réglages servent à la transition Move.
const MOVE_OVERRIDE: FilterType = FilterType {
    id: crate::move_transition::OVERRIDE_FILTER_ID,
    versioned: crate::move_transition::OVERRIDE_FILTER_ID,
    name: crate::move_transition::OVERRIDE_FILTER_NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Move Source » de Move (`move_filter.rs`) : laisse passer l'image et
/// fait glisser un élément de sa scène.
const MOVE_SOURCE: FilterType = FilterType {
    id: crate::move_filter::SOURCE_ID,
    versioned: crate::move_filter::SOURCE_ID,
    name: crate::move_filter::SOURCE_NAME,
    flags: VIDEO,
    obsolete: false,
};
/// « Move Source Swap » de Move (`move_filter/swap.rs`) : laisse passer
/// l'image ; deux éléments de la scène échangent leur place.
const MOVE_SWAP: FilterType = FilterType {
    id: crate::move_filter::SWAP_ID,
    versioned: crate::move_filter::SWAP_ID,
    name: crate::move_filter::SWAP_NAME,
    flags: VIDEO,
    obsolete: false,
};
/// « Move Video Capture Device » de Move (`move_filter/directshow.rs`) :
/// laisse passer l'image ; fait glisser les réglages d'une caméra.
const MOVE_DIRECTSHOW: FilterType = FilterType {
    id: crate::move_filter::DIRECTSHOW_ID,
    versioned: crate::move_filter::DIRECTSHOW_ID,
    name: crate::move_filter::DIRECTSHOW_NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Move Value » de Move (`move_filter/value.rs`) : laisse passer l'image
/// ou le son et fait glisser un réglage de sa source ou d'un autre de ses
/// filtres. Le filtre audio, sans vidéo, devient asynchrone.
const MOVE_VALUE: FilterType = FilterType {
    id: crate::move_filter::VALUE_ID,
    versioned: crate::move_filter::VALUE_ID,
    name: crate::move_filter::VALUE_NAME,
    flags: VIDEO,
    obsolete: false,
};
const MOVE_AUDIO_VALUE: FilterType = FilterType {
    id: crate::move_filter::AUDIO_VALUE_ID,
    versioned: crate::move_filter::AUDIO_VALUE_ID,
    name: crate::move_filter::VALUE_NAME,
    flags: AUDIO_FILTER,
    obsolete: false,
};

/// « Move Action » de Move (`move_filter/action.rs`) : laisse passer
/// l'image ou le son et lance une action au départ et à la fin du
/// mouvement.
const MOVE_ACTION: FilterType = FilterType {
    id: crate::move_filter::ACTION_ID,
    versioned: crate::move_filter::ACTION_ID,
    name: crate::move_filter::ACTION_NAME,
    flags: VIDEO,
    obsolete: false,
};
const MOVE_AUDIO_ACTION: FilterType = FilterType {
    id: crate::move_filter::AUDIO_ACTION_ID,
    versioned: crate::move_filter::AUDIO_ACTION_ID,
    name: crate::move_filter::ACTION_NAME,
    flags: AUDIO_FILTER,
    obsolete: false,
};

/// « Audio Move » de Move (`move_filter/audio.rs`) : laisse passer le son ;
/// son niveau déplace un élément, règle un nombre ou, passé un seuil,
/// montre un élément ou active un filtre.
const AUDIO_MOVE: FilterType = FilterType {
    id: crate::move_filter::AUDIO_MOVE_ID,
    versioned: crate::move_filter::AUDIO_MOVE_ID,
    name: crate::move_filter::AUDIO_MOVE_NAME,
    flags: AUDIO_FILTER,
    obsolete: false,
};

/// « Freeze » d'Exeldro (`freeze_filter.rs`) : fige l'image de sa cible.
const FREEZE: FilterType = FilterType {
    id: crate::freeze_filter::ID,
    versioned: crate::freeze_filter::ID,
    name: crate::freeze_filter::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Source Record » d'Exeldro (`source_record.rs`).
const SOURCE_RECORD: FilterType = FilterType {
    id: crate::source_record::ID,
    versioned: crate::source_record::ID,
    name: crate::source_record::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Scale To Sound » de Dimtpap (`scale_to_sound.rs`).
const SCALE_TO_SOUND: FilterType = FilterType {
    id: crate::scale_to_sound::ID,
    versioned: crate::scale_to_sound::ID,
    name: crate::scale_to_sound::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Dynamic Delay » d'Exeldro (`dynamic_delay.rs`).
const DYNAMIC_DELAY: FilterType = FilterType {
    id: crate::dynamic_delay::ID,
    versioned: crate::dynamic_delay::ID,
    name: crate::dynamic_delay::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// Filtres de « Replay Source » d'Exeldro (`replay_source.rs`) : rendu,
/// asynchrone (image et son), audio.
const REPLAY: FilterType = FilterType {
    id: crate::replay_source::FILTER_ID,
    versioned: crate::replay_source::FILTER_ID,
    name: crate::replay_source::FILTER_NAME,
    flags: VIDEO,
    obsolete: false,
};
const REPLAY_ASYNC: FilterType = FilterType {
    id: crate::replay_source::FILTER_ASYNC_ID,
    versioned: crate::replay_source::FILTER_ASYNC_ID,
    name: crate::replay_source::FILTER_ASYNC_NAME,
    flags: VIDEO | AUDIO | ASYNC,
    obsolete: false,
};
const REPLAY_AUDIO: FilterType = FilterType {
    id: crate::replay_source::FILTER_AUDIO_ID,
    versioned: crate::replay_source::FILTER_AUDIO_ID,
    name: crate::replay_source::FILTER_AUDIO_NAME,
    flags: AUDIO,
    obsolete: false,
};

/// « Directory watch media » d'Exeldro (`dir_watch_media.rs`).
const DIR_WATCH_MEDIA: FilterType = FilterType {
    id: crate::dir_watch_media::ID,
    versioned: crate::dir_watch_media::ID,
    name: crate::dir_watch_media::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Recursion Effect » d'Exeldro (`recursion_effect.rs`) : `OBS_SOURCE_SRGB`
/// et `OBS_SOURCE_CUSTOM_DRAW` n'y changent rien ici.
const RECURSION_EFFECT: FilterType = FilterType {
    id: crate::recursion_effect::ID,
    versioned: crate::recursion_effect::ID,
    name: crate::recursion_effect::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Time Warp Scan » d'Exeldro (`time_warp_scan.rs`).
const TIME_WARP_SCAN: FilterType = FilterType {
    id: crate::time_warp_scan::ID,
    versioned: crate::time_warp_scan::ID,
    name: crate::time_warp_scan::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « 3D Effect » d'Exeldro (`effect_3d.rs`).
const EFFECT_3D: FilterType = FilterType {
    id: crate::effect_3d::ID,
    versioned: crate::effect_3d::ID,
    name: crate::effect_3d::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Composite Blur » de FiniteSingularity (`composite_blur.rs`).
const COMPOSITE_BLUR: FilterType = FilterType {
    id: crate::composite_blur::ID,
    versioned: crate::composite_blur::ID,
    name: crate::composite_blur::NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Contour » de Stroke Glow Shadow (`stroke_glow.rs`).
const STROKE: FilterType = FilterType {
    id: crate::stroke_glow::STROKE_FILTER,
    versioned: crate::stroke_glow::STROKE_FILTER,
    name: crate::stroke_glow::STROKE_NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Lueur » de Stroke Glow Shadow (`stroke_glow.rs`).
const GLOW: FilterType = FilterType {
    id: crate::stroke_glow::GLOW_FILTER,
    versioned: crate::stroke_glow::GLOW_FILTER,
    name: crate::stroke_glow::GLOW_NAME,
    flags: VIDEO,
    obsolete: false,
};

/// « Ombre » de Stroke Glow Shadow (`stroke_glow.rs`).
const SHADOW: FilterType = FilterType {
    id: crate::stroke_glow::SHADOW_FILTER,
    versioned: crate::stroke_glow::SHADOW_FILTER,
    name: crate::stroke_glow::SHADOW_NAME,
    flags: VIDEO,
    obsolete: false,
};

/// Filtres d'autres modules qu'une collection peut contenir : reconnus
/// pour leur nom et leur liste (le filtre shader est rendu et réglable).
const OTHERS: &[FilterType] = &[
    SHADER,
    MOVE_OVERRIDE,
    MOVE_SOURCE,
    MOVE_SWAP,
    MOVE_VALUE,
    MOVE_AUDIO_VALUE,
    AUDIO_MOVE,
    MOVE_ACTION,
    MOVE_AUDIO_ACTION,
    MOVE_DIRECTSHOW,
    FREEZE,
    SOURCE_RECORD,
    COMPOSITE_BLUR,
    EFFECT_3D,
    SCALE_TO_SOUND,
    TIME_WARP_SCAN,
    RECURSION_EFFECT,
    DIR_WATCH_MEDIA,
    DYNAMIC_DELAY,
    REPLAY,
    REPLAY_ASYNC,
    REPLAY_AUDIO,
    STROKE,
    GLOW,
    SHADOW,
    FilterType {
        id: "vst_filter",
        versioned: "vst_filter",
        name: "Plug-in VST 2.x",
        flags: AUDIO_FILTER,
        obsolete: false,
    },
    FilterType {
        id: "nv_greenscreen_filter",
        versioned: "nv_greenscreen_filter",
        name: "Suppression d'arrière-plan NVIDIA",
        flags: VIDEO,
        obsolete: false,
    },
    FilterType {
        id: "nvidia_greenscreen_filter",
        versioned: "nvidia_greenscreen_filter",
        name: "Suppression d'arrière-plan NVIDIA",
        flags: VIDEO,
        obsolete: false,
    },
    FilterType {
        id: "nvidia_audiofx_filter",
        versioned: "nvidia_audiofx_filter",
        name: "NVIDIA Audio Effects",
        flags: AUDIO_FILTER,
        obsolete: false,
    },
];

/// Types de filtres inscrits (`obs_enum_filter_types`) : obs-filters, puis
/// le filtre shader.
pub fn registered() -> impl Iterator<Item = &'static FilterType> {
    TYPES.iter().chain([
        &SHADER,
        &MOVE_OVERRIDE,
        &MOVE_SOURCE,
        &MOVE_SWAP,
        &MOVE_VALUE,
        &MOVE_AUDIO_VALUE,
        &AUDIO_MOVE,
        &MOVE_ACTION,
        &MOVE_AUDIO_ACTION,
        &MOVE_DIRECTSHOW,
        &FREEZE,
        &SOURCE_RECORD,
    ])
}

/// Types de filtres inscrits par les scripts chargés (`obs_register_source`
/// avec `OBS_SOURCE_TYPE_FILTER`) ; un filtre sans vidéo y devient
/// asynchrone, `OBS_SOURCE_DEPRECATED` le retire du menu.
pub fn script_filters() -> Vec<&'static FilterType> {
    static CACHE: std::sync::Mutex<Vec<&'static FilterType>> = std::sync::Mutex::new(Vec::new());
    const DEPRECATED: u32 = 1 << 8;
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    crate::scripting_lua::gfx::script_types()
        .into_iter()
        .filter(|t| t.kind == 1)
        .map(|t| {
            let mut flags = t.flags & (VIDEO | AUDIO | ASYNC);
            if flags & VIDEO == 0 {
                flags |= ASYNC;
            }
            let ft = FilterType { id: t.id, versioned: t.id, name: t.name, flags, obsolete: t.flags & DEPRECATED != 0 };
            match cache.iter().find(|c| (c.id, c.name, c.flags, c.obsolete) == (ft.id, ft.name, ft.flags, ft.obsolete))
            {
                Some(c) => *c,
                None => {
                    let c: &'static FilterType = Box::leak(Box::new(ft));
                    cache.push(c);
                    c
                }
            }
        })
        .collect()
}

/// Le type d'un filtre de la collection (versionné d'abord, comme
/// `get_source_info2`), types des scripts compris.
pub fn info(versioned_or_id: &str) -> Option<&'static FilterType> {
    TYPES
        .iter()
        .chain(OTHERS)
        .find(|t| t.versioned == versioned_or_id)
        .or_else(|| TYPES.iter().chain(OTHERS).find(|t| t.id == versioned_or_id))
        .or_else(|| script_filters().into_iter().find(|t| t.id == versioned_or_id))
}

/// Type de filtre inscrit par OBS (pas par un script).
pub fn builtin(id: &str) -> bool {
    TYPES.iter().chain(OTHERS).any(|t| t.id == id || t.versioned == id)
}

/// Le filtre vient-il d'un script ?
pub fn is_script(versioned_or_id: &str) -> bool {
    script_filters().iter().any(|t| t.id == versioned_or_id)
}

/// Nom affiché d'un type de filtre (`obs_source_get_display_name`).
pub fn display_name(id: &str) -> &str {
    info(id).map_or(id, |t| t.name)
}

/// Le filtre va-t-il dans la liste « Filtres audio/vidéo » (asynchrones) ?
pub fn is_async(versioned_or_id: &str) -> bool {
    info(versioned_or_id).is_some_and(|t| t.flags & ASYNC != 0)
}

/// Drapeaux de sortie d'un type de source (vidéo, audio, asynchrone).
pub fn source_flags(id: &str) -> u32 {
    match id {
        "wasapi_input_capture" | "wasapi_output_capture" | "wasapi_process_output_capture" => AUDIO,
        "ffmpeg_source" | "vlc_source" | "dshow_input" => VIDEO | AUDIO | ASYNC,
        "game_capture" | "window_capture" | "browser_source" => VIDEO | AUDIO,
        _ => VIDEO,
    }
}

/// `filter_compatible` d'`OBSBasicFilters` : le filtre a-t-il sa place
/// dans la liste (`async`) de cette source ?
pub fn compatible(async_list: bool, source: u32, filter: u32) -> bool {
    let filter_video = filter & VIDEO != 0;
    let filter_async = filter & ASYNC != 0;
    let filter_audio = filter & AUDIO != 0;
    let audio = source & AUDIO != 0;
    let audio_only = source & VIDEO == 0;
    let async_source = source & ASYNC != 0;
    if async_list
        && ((audio_only && filter_video)
            || (!audio && !async_source)
            || (filter_audio && !audio)
            || (!async_source && !filter_audio))
    {
        return false;
    }
    (async_list && (filter_audio || filter_async)) || (!async_list && !filter_audio && !filter_async)
}

/// `filter_compatible` de libobs (coller un filtre) : la source a tout ce
/// que le filtre demande.
pub fn source_accepts(source: u32, filter: u32) -> bool {
    let av = VIDEO | AUDIO | ASYNC;
    let s = source & av;
    let mut f = filter & av;
    if f & AUDIO != 0 && f & VIDEO == 0 {
        f &= !ASYNC;
    }
    s & f == f
}

/// Menu « Ajouter » d'une liste : types actuels compatibles, triés par nom
/// (`std::string` compare les octets, comme `str` ici).
pub fn addable(async_list: bool, source: u32) -> Vec<&'static FilterType> {
    let mut v: Vec<&FilterType> = TYPES
        .iter()
        .chain([
            &SHADER,
            &MOVE_OVERRIDE,
            &FREEZE,
            &SOURCE_RECORD,
            &COMPOSITE_BLUR,
            &EFFECT_3D,
            &SCALE_TO_SOUND,
            &TIME_WARP_SCAN,
            &RECURSION_EFFECT,
            &DIR_WATCH_MEDIA,
            &DYNAMIC_DELAY,
            &REPLAY,
            &REPLAY_ASYNC,
            &REPLAY_AUDIO,
            &STROKE,
            &GLOW,
            &SHADOW,
        ])
        .chain(script_filters())
        .filter(|t| !t.obsolete && compatible(async_list, source, t.flags))
        .collect();
    v.sort_by(|a, b| a.name.cmp(b.name));
    v
}

/// `IMAGE_FILTER_EXTENSIONS` du masque, libellés du module.
const MASK_FILTER: &str = "Tous les fichiers Image (*.bmp *.jpg *.jpeg *.tga *.gif *.png);;Tous les fichiers (*.*)";

/// `SdrOnlyInfo`.
const SDR_ONLY: &str = "Note : Les paramètres s'appliquent uniquement aux vidéo SDR.";

/// Ce que les propriétés lisent ailleurs que dans les réglages.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    /// Résolution de base du profil (`obs_get_video_info`).
    pub base: (u32, u32),
    /// Sources audio pour la sidechain du compresseur, dans l'ordre
    /// d'`obs_enum_sources`, sans la source du filtre.
    pub audio_sources: Vec<String>,
    /// `obs_module_file("LUTs")` : dossier des LUT d'OBS installé.
    pub lut_dir: Option<String>,
    /// Filtre « Source Record ».
    pub record: crate::source_record::PropsCtx,
    /// Filtre VST : `(vstLoaded, isEditorOpen)`.
    pub vst: (bool, bool),
    /// Sources puis scènes (`obs_enum_sources`, `obs_enum_scenes`).
    pub sources: Vec<(String, bool)>,
    /// Sources des éléments de la scène du filtre (`None` : le filtre
    /// n'est pas sur une scène).
    pub parent_items: Option<Vec<String>>,
    /// Filtres de Move de la source du filtre puis de la source visée.
    pub move_filters: Vec<String>,
    /// Élément visé par un filtre de Move : a un cadre, est un média, a
    /// du son.
    pub move_target: Option<(bool, bool, bool)>,
    /// Ce que vise un filtre « Move Value ».
    pub move_value: Option<std::sync::Arc<crate::move_filter::ValueCtx>>,
    /// Ce que montrent les listes d'un filtre « Move Action ».
    pub move_action: Option<std::sync::Arc<crate::move_filter::ActionCtx>>,
    /// Ce que montrent les listes d'un filtre « Audio Move ».
    pub audio_move: Option<std::sync::Arc<crate::move_filter::AudioMoveCtx>>,
    /// Ce que montrent les listes d'un filtre « Move Source Swap ».
    pub move_swap: Option<std::sync::Arc<crate::move_filter::SwapCtx>>,
    /// Ce que montrent les listes d'un filtre « Move Video Capture Device ».
    pub move_directshow: Option<std::sync::Arc<crate::move_filter::DirectshowCtx>>,
}

/// `fill_out_plugins` : relu au plus toutes les 3 s (les propriétés sont
/// refaites à chaque image).
fn vst_plugins() -> Vec<(String, String)> {
    type Scan = (std::time::Instant, Vec<(String, String)>);
    static CACHE: std::sync::Mutex<Option<Scan>> = std::sync::Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match &*c {
        Some((t, l)) if t.elapsed() < std::time::Duration::from_secs(3) => l.clone(),
        _ => {
            let l = obs_platform::vst::scan();
            *c = Some((std::time::Instant::now(), l.clone()));
            l
        }
    }
}

/// `get_defaults` du filtre ; `false` s'il n'est pas d'obs-filters.
pub fn defaults(versioned: &str, s: &mut Data) -> bool {
    match versioned {
        "gain_filter"
        | "basic_eq_filter"
        | "noise_gate_filter"
        | "compressor_filter"
        | "limiter_filter"
        | "expander_filter"
        | "upward_compressor_filter"
        | "noise_suppress_filter"
        | "noise_suppress_filter_v2"
        | "invert_polarity_filter" => obs_audio::filters::defaults(versioned, s),
        "color_filter" => {
            for k in ["gamma", "contrast", "brightness", "saturation", "hue_shift"] {
                s.set_default_double(k, 0.0);
            }
            s.set_default_int("opacity", 100);
            s.set_default_int("color", 0x00FF_FFFF);
        }
        "color_filter_v2" => {
            for k in ["gamma", "contrast", "brightness", "saturation", "hue_shift"] {
                s.set_default_double(k, 0.0);
            }
            s.set_default_double("opacity", 1.0);
            s.set_default_int("color_multiply", 0x00FF_FFFF);
            s.set_default_int("color_add", 0);
        }
        "chroma_key_filter" | "chroma_key_filter_v2" | "color_key_filter" | "color_key_filter_v2" => {
            if versioned.ends_with("_v2") {
                s.set_default_double("opacity", 1.0);
            } else {
                s.set_default_int("opacity", 100);
            }
            s.set_default_double("contrast", 0.0);
            s.set_default_double("brightness", 0.0);
            s.set_default_double("gamma", 0.0);
            s.set_default_int("key_color", 0x00FF00);
            s.set_default_string("key_color_type", "green");
            if versioned.starts_with("chroma") {
                s.set_default_int("similarity", 400);
                s.set_default_int("smoothness", 80);
                s.set_default_int("spill", 100);
            } else {
                s.set_default_int("similarity", 80);
                s.set_default_int("smoothness", 50);
            }
        }
        "luma_key_filter" | "luma_key_filter_v2" => {
            s.set_default_double("luma_max", 1.0);
            s.set_default_double("luma_min", 0.0);
            s.set_default_double("luma_max_smooth", 0.0);
            s.set_default_double("luma_min_smooth", 0.0);
        }
        "sharpness_filter" | "sharpness_filter_v2" => s.set_default_double("sharpness", 0.08),
        "crop_filter" => s.set_default_bool("relative", true),
        "scroll_filter" => {
            s.set_default_bool("limit_size", false);
            s.set_default_int("cx", 100);
            s.set_default_int("cy", 100);
            s.set_default_bool("loop", true);
        }
        "scale_filter" => {
            s.set_default_string("sampling", "bicubic");
            // `T_NONE` : la valeur enregistrée est le texte traduit.
            s.set_default_string("resolution", "Aucune");
            s.set_default_bool("undistort", false);
        }
        "mask_filter" | "mask_filter_v2" => {
            s.set_default_string("type", "mask_color_filter.effect");
            s.set_default_int("color", 0xFF_FFFF);
            if versioned == "mask_filter_v2" {
                s.set_default_double("opacity", 1.0);
            } else {
                s.set_default_int("opacity", 100);
            }
        }
        "clut_filter" => {
            s.set_default_double("clut_amount", 1.0);
            s.set_default_bool("passthrough_alpha", false);
        }
        "hdr_tonemap_filter" => {
            s.set_default_int("transform", 0);
            s.set_default_int("sdr_white_level_nits", 300);
            s.set_default_int("hdr_input_maximum_nits", 4000);
            s.set_default_int("hdr_output_maximum_nits", 1000);
            s.set_default_int("sdr_input_maximum_nits", 1000);
            s.set_default_int("sdr_output_maximum_nits", 300);
        }
        "sdr_on_hdr_filter" => {
            s.set_default_int("gamma", 1);
            s.set_default_int("sdr_white_level_nits", 300);
            s.set_default_double("power", 2.4);
        }
        "gpu_delay" | "async_delay_filter" => {}
        "shader_filter" => crate::shader_filter::defaults(s),
        crate::move_transition::OVERRIDE_FILTER_ID => crate::move_transition::override_defaults(s),
        crate::move_filter::SOURCE_ID => crate::move_filter::source_defaults(s),
        crate::move_filter::VALUE_ID | crate::move_filter::AUDIO_VALUE_ID => crate::move_filter::value_defaults(s),
        crate::move_filter::ACTION_ID | crate::move_filter::AUDIO_ACTION_ID => crate::move_filter::action_defaults(s),
        crate::move_filter::AUDIO_MOVE_ID => crate::move_filter::audio_move_defaults(s),
        crate::move_filter::SWAP_ID => crate::move_filter::swap_defaults(s),
        crate::move_filter::DIRECTSHOW_ID => crate::move_filter::directshow_defaults(s),
        crate::freeze_filter::ID => crate::freeze_filter::defaults(s),
        crate::source_record::ID => crate::source_record::defaults(s),
        crate::composite_blur::ID => crate::composite_blur::defaults(s),
        crate::effect_3d::ID => crate::effect_3d::defaults(s),
        crate::scale_to_sound::ID => crate::scale_to_sound::defaults(s),
        crate::time_warp_scan::ID => crate::time_warp_scan::defaults(s),
        crate::recursion_effect::ID => crate::recursion_effect::defaults(s),
        crate::dir_watch_media::ID => crate::dir_watch_media::defaults(s),
        crate::dynamic_delay::ID => crate::dynamic_delay::defaults(s),
        id => match crate::stroke_glow::filter(id) {
            Some(kind) => crate::stroke_glow::defaults(kind, s),
            None => return false,
        },
    }
    true
}

fn vis(props: &mut Properties, name: &str, on: bool) {
    if let Some(p) = props.get_mut(name) {
        p.set_visible(on);
    }
}

fn sdr_only(p: &mut Properties) {
    p.add_text("sdr_only_info", SDR_ONLY, TextType::Info);
}

fn float_db(p: &mut Properties, key: &str, desc: &str, min: f64, max: f64, step: f64, suffix: &str) {
    if let Some(f) = p.add_float_slider(key, desc, min, max, step) {
        f.float_set_suffix(Some(suffix));
    }
}

fn int_ms(p: &mut Properties, key: &str, desc: &str, min: i32, max: i32, slider: bool) {
    let f = if slider { p.add_int_slider(key, desc, min, max, 1) } else { p.add_int(key, desc, min, max, 1) };
    if let Some(f) = f {
        f.int_set_suffix(Some(" ms"));
    }
}

/// Liste du type de couleur-clé, avec son rappel.
fn key_color_type(p: &mut Properties, red: bool) {
    if let Some(l) = p.add_list("key_color_type", "Type de couleur-clé", ComboType::List, ComboFormat::String) {
        l.list_add_string("Vert", "green");
        l.list_add_string("Bleu", "blue");
        if red {
            l.list_add_string("Rouge", "red");
        }
        l.list_add_string("Magenta", "magenta");
        l.list_add_string("Couleur personnalisée", "custom");
        l.set_modified_callback(|props, _, s| {
            vis(props, "key_color", s.get_string("key_color_type") == "custom");
            true
        });
    }
    p.add_color("key_color", "Couleur-clé");
}

/// `get_properties` du filtre (versionné), `None` s'il n'est pas porté.
pub fn properties(versioned: &str, s: &Data, ctx: &Ctx) -> Option<Properties> {
    if versioned == crate::move_transition::OVERRIDE_FILTER_ID {
        let names: Vec<String> = ctx.sources.iter().map(|(n, _)| n.clone()).collect();
        return Some(crate::move_transition::override_properties(
            ctx.parent_items.as_deref(),
            &names,
            &ctx.move_filters,
        ));
    }
    if versioned == crate::move_filter::SOURCE_ID {
        return Some(crate::move_filter::source_properties(&crate::move_filter::PropsCtx {
            scene: ctx.parent_items.is_some(),
            items: ctx.parent_items.clone().unwrap_or_default(),
            move_filters: ctx.move_filters.clone(),
            target: ctx.move_target,
        }));
    }
    if versioned == crate::move_filter::VALUE_ID || versioned == crate::move_filter::AUDIO_VALUE_ID {
        return Some(crate::move_filter::value_properties(&ctx.move_filters, ctx.move_value.clone()));
    }
    if versioned == crate::move_filter::ACTION_ID || versioned == crate::move_filter::AUDIO_ACTION_ID {
        return Some(crate::move_filter::action_properties(&ctx.move_filters, ctx.move_action.clone()));
    }
    if versioned == crate::move_filter::AUDIO_MOVE_ID {
        return Some(crate::move_filter::audio_move_properties(ctx.audio_move.clone()));
    }
    if versioned == crate::move_filter::SWAP_ID {
        return Some(crate::move_filter::swap_properties(ctx.move_swap.clone()));
    }
    if versioned == crate::freeze_filter::ID {
        return Some(crate::freeze_filter::properties());
    }
    if versioned == crate::source_record::ID {
        return Some(crate::source_record::properties(s, &ctx.record));
    }
    if let Some(kind) = crate::stroke_glow::filter(versioned) {
        return Some(crate::stroke_glow::properties(kind, false, &ctx.sources));
    }
    if versioned == crate::effect_3d::ID {
        return Some(crate::effect_3d::properties());
    }
    if versioned == crate::dynamic_delay::ID {
        return Some(crate::dynamic_delay::properties());
    }
    if crate::replay_source::is_filter(versioned) {
        return Some(crate::replay_source::filter_properties(versioned));
    }
    if versioned == crate::dir_watch_media::ID {
        return Some(crate::dir_watch_media::properties(s.get_string("dir")));
    }
    if versioned == crate::recursion_effect::ID {
        return Some(crate::recursion_effect::properties());
    }
    if versioned == crate::time_warp_scan::ID {
        return Some(crate::time_warp_scan::properties());
    }
    if versioned == crate::scale_to_sound::ID {
        return Some(crate::scale_to_sound::properties(&ctx.audio_sources));
    }
    if versioned == crate::composite_blur::ID {
        return Some(crate::composite_blur::properties(&ctx.sources));
    }
    if versioned == crate::move_filter::DIRECTSHOW_ID {
        return Some(crate::move_filter::directshow_properties(ctx.move_directshow.clone()));
    }
    let mut p = Properties::new();
    let v2 = versioned.ends_with("_v2");
    match versioned {
        "gain_filter" => float_db(&mut p, "db", "Gain", -30.0, 30.0, 0.1, " dB"),
        "basic_eq_filter" => {
            float_db(&mut p, "high", "Aiguës", -20.0, 20.0, 0.1, " dB");
            float_db(&mut p, "mid", "Medium", -20.0, 20.0, 0.1, " dB");
            float_db(&mut p, "low", "Basses", -20.0, 20.0, 0.1, " dB");
        }
        "noise_gate_filter" => {
            float_db(&mut p, "close_threshold", "Seuil de fermeture", -96.0, 0.0, 1.0, " dB");
            float_db(&mut p, "open_threshold", "Seuil d'ouverture", -96.0, 0.0, 1.0, " dB");
            int_ms(&mut p, "attack_time", "Temps d'attaque", 0, 10000, false);
            int_ms(&mut p, "hold_time", "Temps de maintien", 0, 10000, false);
            int_ms(&mut p, "release_time", "Temps de relâche", 0, 10000, false);
        }
        "compressor_filter" => {
            float_db(&mut p, "ratio", "Ratio", 1.0, 32.0, 0.5, ":1");
            float_db(&mut p, "threshold", "Seuil", -60.0, 0.0, 0.1, " dB");
            int_ms(&mut p, "attack_time", "Attaque", 1, 500, true);
            int_ms(&mut p, "release_time", "Relâchement", 1, 1000, true);
            float_db(&mut p, "output_gain", "Gain en Sortie", -32.0, 32.0, 0.1, " dB");
            if let Some(l) =
                p.add_list("sidechain_source", "Source pour la Sidechain/Ducking", ComboType::List, ComboFormat::String)
            {
                l.list_add_string("Aucune", "none");
                for name in &ctx.audio_sources {
                    l.list_add_string(name, name);
                }
            }
        }
        "limiter_filter" => {
            float_db(&mut p, "threshold", "Seuil", -60.0, 0.0, 0.1, " dB");
            int_ms(&mut p, "release_time", "Relâchement", 1, 1000, true);
        }
        "expander_filter" | "upward_compressor_filter" => {
            let upward = versioned == "upward_compressor_filter";
            if !upward && let Some(l) = p.add_list("presets", "Pré-réglages", ComboType::List, ComboFormat::String) {
                l.list_add_string("Expandeur", "expander");
                l.list_add_string("Gate", "gate");
                // `presets_changed` : seulement recharger.
                l.set_modified_callback(|_, _, _| true);
            }
            let (lo, hi) = if upward { (0.0, 1.0) } else { (1.0, 20.0) };
            float_db(&mut p, "ratio", "Ratio", lo, hi, 0.1, ":1");
            float_db(&mut p, "threshold", "Seuil", -60.0, 0.0, 0.1, " dB");
            int_ms(&mut p, "attack_time", "Attaque", 1, 100, true);
            int_ms(&mut p, "release_time", "Relâchement", 1, 1000, true);
            float_db(&mut p, "output_gain", "Gain en sortie", -32.0, 32.0, 0.1, " dB");
            if upward {
                // `obs_property_float_set_suffix` sur un entier : sans effet
                // dans OBS, le suffixe n'apparaît pas.
                p.add_int_slider("knee_width", "Largeur du coude", 0, 20, 1);
            } else if let Some(l) = p.add_list("detector", "Détection", ComboType::List, ComboFormat::String) {
                l.list_add_string("RMS", "RMS");
                l.list_add_string("Crête", "peak");
            }
        }
        "noise_suppress_filter" | "noise_suppress_filter_v2" => {
            if let Some(l) = p.add_list("method", "Méthode", ComboType::List, ComboFormat::String) {
                l.list_add_string("Speex (faible utilisation du processeur, faible qualité)", "speex");
                l.list_add_string("RNNoise (bonne qualité, plus d'utilisation du processeur)", "rnnoise");
                l.set_modified_callback(|props, _, s| {
                    vis(props, "suppress_level", s.get_string("method") == "speex");
                    true
                });
            }
            if let Some(f) = p.add_int_slider("suppress_level", "Seuil de suppression", -60, 0, 1) {
                f.int_set_suffix(Some(" dB"));
            }
        }
        "invert_polarity_filter" => {}
        "color_filter" => {
            p.add_float_slider("gamma", "Gamma", -3.0, 3.0, 0.01);
            p.add_float_slider("contrast", "Contraste", -2.0, 2.0, 0.01);
            p.add_float_slider("brightness", "Luminosité", -1.0, 1.0, 0.01);
            p.add_float_slider("saturation", "Saturation", -1.0, 5.0, 0.01);
            p.add_float_slider("hue_shift", "Décalage de teinte", -180.0, 180.0, 0.01);
            p.add_int_slider("opacity", "Opacité", 0, 100, 1);
            p.add_color_alpha("color", "Couleur");
        }
        "color_filter_v2" => {
            sdr_only(&mut p);
            p.add_float_slider("gamma", "Gamma", -3.0, 3.0, 0.01);
            p.add_float_slider("contrast", "Contraste", -4.0, 4.0, 0.01);
            p.add_float_slider("brightness", "Luminosité", -1.0, 1.0, 0.0001);
            p.add_float_slider("saturation", "Saturation", -1.0, 5.0, 0.01);
            p.add_float_slider("hue_shift", "Décalage de teinte", -180.0, 180.0, 0.01);
            p.add_float_slider("opacity", "Opacité", 0.0, 1.0, 0.0001);
            p.add_color("color_multiply", "Multiplication de couleur");
            p.add_color("color_add", "Addition de couleur");
        }
        "chroma_key_filter" | "chroma_key_filter_v2" | "color_key_filter" | "color_key_filter_v2" => {
            let chroma = versioned.starts_with("chroma");
            if v2 {
                sdr_only(&mut p);
            }
            key_color_type(&mut p, !chroma);
            p.add_int_slider("similarity", "Similitude (1-1000)", 1, 1000, 1);
            p.add_int_slider("smoothness", "Finesse (1-1000)", 1, 1000, 1);
            if chroma {
                p.add_int_slider("spill", "Réduction de déversement de couleur-clé (1-1000)", 1, 1000, 1);
            }
            if v2 {
                p.add_float_slider("opacity", "Opacité", 0.0, 1.0, 0.0001);
                p.add_float_slider("contrast", "Contraste", -4.0, 4.0, 0.01);
                p.add_float_slider("brightness", "Luminosité", -1.0, 1.0, 0.0001);
            } else {
                p.add_int_slider("opacity", "Opacité", 0, 100, 1);
                p.add_float_slider("contrast", "Contraste", -1.0, 1.0, 0.01);
                p.add_float_slider("brightness", "Luminosité", -1.0, 1.0, 0.01);
            }
            p.add_float_slider("gamma", "Gamma", -1.0, 1.0, 0.01);
        }
        "luma_key_filter" | "luma_key_filter_v2" => {
            sdr_only(&mut p);
            p.add_float_slider("luma_max", "Luminance max.", 0.0, 1.0, 0.0001);
            p.add_float_slider("luma_max_smooth", "Adoucissement luminance max.", 0.0, 1.0, 0.0001);
            p.add_float_slider("luma_min", "Luminance min.", 0.0, 1.0, 0.0001);
            p.add_float_slider("luma_min_smooth", "Adoucissement luminance min.", 0.0, 1.0, 0.0001);
        }
        "sharpness_filter" | "sharpness_filter_v2" => {
            sdr_only(&mut p);
            p.add_float_slider("sharpness", "Netteté", 0.0, 1.0, 0.01);
        }
        "crop_filter" => {
            if let Some(b) = p.add_bool("relative", "Relatif") {
                b.set_modified_callback(|props, _, s| {
                    let rel = s.get_bool("relative");
                    if let Some(l) = props.get_mut("left") {
                        l.set_description(Some(if rel { "À gauche" } else { "X" }));
                    }
                    if let Some(t) = props.get_mut("top") {
                        t.set_description(Some(if rel { "En haut" } else { "Y" }));
                    }
                    vis(props, "right", rel);
                    vis(props, "bottom", rel);
                    vis(props, "cx", !rel);
                    vis(props, "cy", !rel);
                    true
                });
            }
            p.add_int("left", "À gauche", -8192, 8192, 1);
            p.add_int("top", "En haut", -8192, 8192, 1);
            p.add_int("right", "À droite", -8192, 8192, 1);
            p.add_int("bottom", "En bas", -8192, 8192, 1);
            p.add_int("cx", "Largeur", 0, 8192, 1);
            p.add_int("cy", "Hauteur", 0, 8192, 1);
        }
        "scroll_filter" => {
            p.add_float_slider("speed_x", "Vitesse horizontale", -500.0, 500.0, 1.0);
            p.add_float_slider("speed_y", "Vitesse verticale", -500.0, 500.0, 1.0);
            if let Some(b) = p.add_bool("limit_cx", "Limiter la largeur") {
                b.set_modified_callback(|props, _, s| {
                    vis(props, "cx", s.get_bool("limit_cx"));
                    true
                });
            }
            p.add_int("cx", "Largeur", 1, 8192, 1);
            if let Some(b) = p.add_bool("limit_cy", "Limiter la hauteur") {
                b.set_modified_callback(|props, _, s| {
                    vis(props, "cy", s.get_bool("limit_cy"));
                    true
                });
            }
            p.add_int("cy", "Hauteur", 1, 8192, 1);
            p.add_bool("loop", "Boucler");
        }
        "scale_filter" => {
            if let Some(l) = p.add_list("sampling", "Échelle de filtrage", ComboType::List, ComboFormat::String) {
                l.list_add_string("Point", "point");
                l.list_add_string("Bilinéaire", "bilinear");
                l.list_add_string("Bicubique", "bicubic");
                l.list_add_string("Lanczos", "lanczos");
                l.list_add_string("Zone", "area");
                l.set_modified_callback(|props, _, s| {
                    let sampling = s.get_string("sampling").to_ascii_lowercase();
                    let undistort = !matches!(sampling.as_str(), "point" | "bilinear" | "area");
                    vis(props, "undistort", undistort);
                    true
                });
            }
            if let Some(l) = p.add_list("resolution", "Résolution", ComboType::Editable, ComboFormat::String) {
                l.list_add_string("Aucune", "Aucune");
                l.list_add_string("Résolution de base (canevas)", "Résolution de base (canevas)");
                for a in ["16:9", "16:10", "4:3", "1:1"] {
                    l.list_add_string(a, a);
                }
                for d in scale_downscales(ctx.base) {
                    l.list_add_string(&d, &d);
                }
            }
            p.add_bool("undistort", "Ne pas déformer le centre de l'image lors d'une mise à l'échelle ultra large");
        }
        "gpu_delay" => int_ms(&mut p, "delay_ms", "Retard", 0, 500, false),
        "async_delay_filter" => int_ms(&mut p, "delay_ms", "Retard", 0, 20000, false),
        "mask_filter" | "mask_filter_v2" => {
            sdr_only(&mut p);
            if let Some(l) = p.add_list("type", "Type ", ComboType::List, ComboFormat::String) {
                l.list_add_string("Masque alpha (canal de couleur)", "mask_color_filter.effect");
                l.list_add_string("Masque alpha (canal alpha)", "mask_alpha_filter.effect");
                l.list_add_string("Mélanger (multiplication)", "blend_mul_filter.effect");
                l.list_add_string("Mélanger (addition)", "blend_add_filter.effect");
                l.list_add_string("Mélanger (soustraction)", "blend_sub_filter.effect");
            }
            p.add_path("image_path", "Chemin d'accès", PathType::File, Some(MASK_FILTER), None);
            p.add_color("color", "Couleur");
            if v2 {
                p.add_float_slider("opacity", "Opacité", 0.0, 1.0, 0.0001);
            } else {
                p.add_int_slider("opacity", "Opacité", 0, 100, 1);
            }
            p.add_bool("stretch", "Étirer l'Image (ignorer ses proportions)");
        }
        "clut_filter" => {
            sdr_only(&mut p);
            p.add_path(
                "image_path",
                "Chemin d'accès",
                PathType::File,
                Some("PNG/Cube (*.cube *.png)"),
                ctx.lut_dir.as_deref(),
            );
            p.add_float_slider("clut_amount", "Quantité", 0.0, 1.0, 0.0001);
            p.add_bool("passthrough_alpha", "Ignorer l'alpha");
        }
        "hdr_tonemap_filter" => {
            p.add_text(
                "override_info",
                "OBS peut effectuer automatiquement le mappage des tons HDR vers SDR. N'utilisez ce filtre que si \
                 vous avez besoin d'un contrôle supplémentaire pour une source particulière.\nCe filtre n'a aucun \
                 effet sur les sources SDR.",
                TextType::Info,
            );
            if let Some(l) = p.add_list("transform", "Transformation tonale", ComboType::List, ComboFormat::Int) {
                l.list_add_int("SDR: Reinhard", 0);
                l.list_add_int("HDR : maxRGB", 1);
                l.list_add_int("SDR : maxRGB", 2);
                l.set_modified_callback(|props, _, s| {
                    let t = s.get_int("transform");
                    vis(props, "sdr_white_level_nits", t == 0);
                    vis(props, "hdr_input_maximum_nits", t == 1);
                    vis(props, "hdr_output_maximum_nits", t == 1);
                    vis(props, "sdr_input_maximum_nits", t == 2);
                    vis(props, "sdr_output_maximum_nits", t == 2);
                    true
                });
            }
            for (key, desc, lo) in [
                ("sdr_white_level_nits", "Niveau de blanc SDR", 80),
                ("hdr_input_maximum_nits", "Entrée HDR maximale", 5),
                ("hdr_output_maximum_nits", "Sortie HDR maximale", 5),
                ("sdr_input_maximum_nits", "Entrée SDR maximale", 5),
                ("sdr_output_maximum_nits", "Sortie SDR maximale", 5),
            ] {
                let hi = if key == "sdr_white_level_nits" { 480 } else { 10000 };
                if let Some(n) = p.add_int(key, desc, lo, hi, 1) {
                    n.int_set_suffix(Some(" nits"));
                }
            }
        }
        "sdr_on_hdr_filter" => {
            p.add_text(
                "override_info",
                "OBS peut effectuer automatiquement le mappage des tons HDR vers SDR. N'utilisez ce filtre que si \
                 vous avez besoin d'un contrôle supplémentaire pour une source particulière.\nCe filtre n'a aucun \
                 effet sur les sources SDR.",
                TextType::Info,
            );
            if let Some(l) = p.add_list("gamma", "Gamma", ComboType::List, ComboFormat::Int) {
                l.list_add_int("sRGB", 1);
                l.list_add_int("Puissance", 2);
                l.set_modified_callback(|props, _, s| {
                    vis(props, "power", s.get_int("gamma") == 2);
                    true
                });
            }
            if let Some(n) = p.add_int("sdr_white_level_nits", "Niveau de blanc SDR", 80, 480, 1) {
                n.int_set_suffix(Some(" nits"));
            }
            p.add_float("power", "Puissance", 1.8, 2.6, 0.1);
        }
        "shader_filter" => crate::shader_filter::properties(&mut p, s, &ctx.sources),
        // `vst_properties`, visibilité des boutons comme `vst_changed`.
        "vst_filter" => {
            use crate::vst_filter::{CLOSE, OPEN, OPEN_WHEN_ACTIVE};
            if let Some(l) = p.add_list("plugin_path", "Plug-in VST 2.x", ComboType::List, ComboFormat::String) {
                l.list_add_string("{Please select a plug-in}", "");
                for (name, path) in vst_plugins() {
                    l.list_add_string(&name, &path);
                }
            }
            let (loaded, open) = ctx.vst;
            if let Some(b) = p.add_button(OPEN, "Afficher l'interface graphique du plug-in", |_, _| false) {
                b.set_visible(loaded && !open);
            }
            if let Some(b) = p.add_button(CLOSE, "Fermer l'interface graphique du plug-in", |_, _| false) {
                b.set_visible(loaded && open);
            }
            p.add_bool(OPEN_WHEN_ACTIVE, "Ouvrir l'interface graphique du plug-in quand il est actif");
        }
        _ => return None,
    }
    Some(p)
}

/// Résolutions réduites de `scale_filter_properties` : la base divisée par
/// chaque facteur, tronquée vers zéro comme `(int)`.
fn scale_downscales(base: (u32, u32)) -> Vec<String> {
    const DOWNSCALES: [f64; 11] = [1.0, 1.25, 1.0 / 0.75, 1.5, 1.0 / 0.6, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0];
    DOWNSCALES
        .iter()
        .map(|d| format!("{}x{}", (f64::from(base.0) / d) as i32, (f64::from(base.1) / d) as i32))
        .collect()
}

/// Réglages effectifs et propriétés prêtes à dessiner, rappels appliqués.
pub fn build(versioned: &str, settings: &Data, ctx: &Ctx) -> Option<(Properties, Data)> {
    let mut eff = settings.clone();
    defaults(versioned, &mut eff);
    let mut p = properties(versioned, &eff, ctx)?;
    p.apply_settings(&mut eff);
    Some((p, eff))
}

/// `obs_module_file("LUTs")` d'obs-filters : le dossier de l'OBS installé,
/// barre finale comprise, s'il existe.
pub fn lut_dir() -> Option<String> {
    let p = crate::encoder_props::obs_root()?.join("data/obs-plugins/obs-filters/LUTs");
    p.is_dir().then(|| format!("{}/", p.to_string_lossy().replace('\\', "/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listes_d_obs_selon_la_source() {
        // Image : seulement des filtres d'effets, triés par nom.
        let img = source_flags("image_source");
        assert!(addable(true, img).is_empty());
        let names: Vec<&str> = addable(false, img).iter().map(|t| t.name).collect();
        // « 3D Effect » (module réécrit) passe devant, comme dans OBS.
        assert_eq!(names[..2], ["3D Effect", "Accentuer"]);
        assert!(names.contains(&"Incrustation par chrominance (Chroma Key)"));
        // Filtres des modules réécrits : Freeze, Composite Blur.
        assert!(names.contains(&"Freeze") && names.contains(&"Composite Blur"));
        assert!(!names.contains(&"Gain") && !names.contains(&"Retard vidéo (asynchrone)"));
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        // Micro : seulement l'audio, aucun obsolète (la liste d'effets
        // d'une source sans vidéo est cachée, comme `effectWidget`).
        let mic = source_flags("wasapi_input_capture");
        let a: Vec<&str> = addable(true, mic).iter().map(|t| t.versioned).collect();
        assert!(a.contains(&"noise_suppress_filter_v2") && !a.contains(&"noise_suppress_filter"));
        assert!(!a.contains(&"async_delay_filter"));
        // Webcam : audio et retard vidéo en haut, effets en bas.
        let cam = source_flags("dshow_input");
        assert!(addable(true, cam).iter().any(|t| t.id == "async_delay_filter"));
        assert!(addable(true, cam).iter().any(|t| t.id == "gain_filter"));
        // Capture de jeu (audio sans asynchrone) : audio seulement en haut.
        let game = source_flags("game_capture");
        assert!(!addable(true, game).iter().any(|t| t.id == "async_delay_filter"));
        assert!(addable(true, game).iter().any(|t| t.id == "gain_filter"));
        // Coller : un filtre audio ne va pas sur une image.
        assert!(!source_accepts(img, info("gain_filter").unwrap().flags));
        assert!(source_accepts(mic, info("gain_filter").unwrap().flags));
        assert!(!source_accepts(img, info("async_delay_filter").unwrap().flags));
        assert!(source_accepts(img, info("color_filter_v2").unwrap().flags));
    }

    #[test]
    fn proprietes_et_rappels() {
        let ctx = Ctx { base: (1920, 1080), ..Ctx::default() };
        let (p, eff) = build("chroma_key_filter_v2", &Data::new(), &ctx).unwrap();
        assert!(!p.get("key_color").unwrap().visible());
        assert_eq!(eff.get_int("similarity"), 400);
        let mut s = Data::new();
        s.set_string("key_color_type", "custom");
        let (p, _) = build("chroma_key_filter_v2", &s, &ctx).unwrap();
        assert!(p.get("key_color").unwrap().visible());

        let (p, _) = build("crop_filter", &Data::new(), &ctx).unwrap();
        assert!(p.get("right").unwrap().visible() && !p.get("cx").unwrap().visible());
        let mut s = Data::new();
        s.set_bool("relative", false);
        let (p, _) = build("crop_filter", &s, &ctx).unwrap();
        assert_eq!(p.get("left").unwrap().description(), Some("X"));
        assert!(p.get("cx").unwrap().visible() && !p.get("bottom").unwrap().visible());

        let (p, eff) = build("scale_filter", &Data::new(), &ctx).unwrap();
        assert_eq!(eff.get_string("resolution"), "Aucune");
        assert!(p.get("undistort").unwrap().visible(), "bicubique par défaut");
        let items: Vec<String> = p
            .get("resolution")
            .unwrap()
            .list()
            .unwrap()
            .items
            .iter()
            .map(|i| i.name.as_deref().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(items[6], "1920x1080");
        assert_eq!(items[7], "1536x864");
        assert_eq!(items[8], "1440x810", "1920 / (1 / 0.75)");
        assert_eq!(items.last().unwrap(), "640x360");

        let (p, _) = build("noise_suppress_filter_v2", &Data::new(), &ctx).unwrap();
        assert!(!p.get("suppress_level").unwrap().visible(), "RNNoise par défaut");
        let (p, eff) = build("hdr_tonemap_filter", &Data::new(), &ctx).unwrap();
        assert!(
            p.get("sdr_white_level_nits").unwrap().visible() && !p.get("hdr_input_maximum_nits").unwrap().visible()
        );
        assert_eq!(eff.get_int("hdr_input_maximum_nits"), 4000);
        let mut s = Data::new();
        s.set_string("presets", "gate");
        assert_eq!(build("expander_filter", &s, &ctx).unwrap().1.get_double("ratio"), 10.0);
        // VST : boutons selon l'état du plug-in.
        let (p, _) = build("vst_filter", &Data::new(), &ctx).unwrap();
        assert!(!p.get("open_vst_settings").unwrap().visible());
        assert!(!p.get("close_vst_settings").unwrap().visible());
        let (p, _) = build("vst_filter", &Data::new(), &Ctx { vst: (true, false), ..ctx.clone() }).unwrap();
        assert!(p.get("open_vst_settings").unwrap().visible());
        assert!(!p.get("close_vst_settings").unwrap().visible());
        assert_eq!(
            p.get("plugin_path").unwrap().list().unwrap().items[0].name.as_deref(),
            Some("{Please select a plug-in}")
        );

        let ctx = Ctx { audio_sources: vec!["Micro".into()], ..ctx };
        let (p, _) = build("compressor_filter", &Data::new(), &ctx).unwrap();
        assert_eq!(p.get("sidechain_source").unwrap().list().unwrap().items.len(), 2);
    }
}
