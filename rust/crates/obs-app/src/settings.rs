//! Paramètres modifiables (`OBSBasicSettings`) : la page Vidéo, portée avec
//! sa logique (listes de résolutions, réductions proposées, filtre de mise à
//! l'échelle, trois façons de régler les images par seconde) et son
//! enregistrement dans `basic.ini` : seules les valeurs touchées sont
//! écrites, comme les propriétés « changed » des widgets d'OBS.

use crate::App;
use crate::model::Loaded;
use crate::settings_audio::*;
use crate::settings_hotkeys::{HotkeysForm, hotkeys_page};
use crate::theme::*;
use eframe::egui::{self, Margin, RichText, Stroke};
use egui_phosphor::regular as icon;
use obs_config::{Config, OpenType};
use std::path::{Path, PathBuf};

/// Liste « Valeurs courantes » d'OBS (`fpsCommon`, `OBSBasicSettings.ui`).
pub(crate) const FPS_COMMON: [&str; 10] =
    ["10", "20", "24 NTSC", "25 PAL", "29.97", "30", "48", "50 PAL", "59.94", "60"];

/// Réductions proposées pour la résolution de sortie (`vals`).
const VALS: [f64; 11] = [1.0, 1.25, 1.0 / 0.75, 1.5, 1.0 / 0.6, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0];

/// Filtres de mise à l'échelle, dans l'ordre de la liste d'OBS.
pub(crate) const SCALE_TYPES: [(&str, &str); 4] = [
    ("bilinear", "Bilinéaire (le plus rapide, mais flou en cas de mise à l'échelle)"),
    ("area", "Zone (somme pondérée, 4/6/9 échantillons)"),
    ("bicubic", "Bicubique (mise à l'échelle avec netteté accentuée, 16 échantillons)"),
    ("lanczos", "Lanczos (mise à l'échelle avec netteté accentuée, 36 échantillons)"),
];
const SCALE_UNAVAILABLE: &str = "[Les résolutions sont identiques, aucune réduction d'échelle n'est requise]";
const INVALID_RES: &str =
    "Valeurs de résolution non-valides. Elles doivent être au format [largeur]x[hauteur] (par exemple 1920x1080)";
const FPS_TYPES: [&str; 3] = [
    "Valeurs courantes pour le débit d'images (FPS)",
    "Valeurs entières pour le débit d'images (FPS)",
    "Débit d'images (FPS) sous forme de fraction",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tok {
    Digit,
    Alpha,
    Other,
}

/// `lexer_getbasetoken` avec `IGNORE_WHITESPACE` : chiffres et lettres
/// (ASCII) groupés, tout autre caractère seul.
fn base_tokens(s: &str) -> Vec<(Tok, &str)> {
    let b = s.as_bytes();
    let kind = |c: u8| match c {
        b' ' | b'\r' | b'\t' | b'\n' => None,
        b'0'..=b'9' => Some(Tok::Digit),
        b'a'..=b'z' | b'A'..=b'Z' => Some(Tok::Alpha),
        _ => Some(Tok::Other),
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let Some(k) = kind(b[i]) else {
            i += 1;
            continue;
        };
        let start = i;
        i += 1;
        if k != Tok::Other {
            while i < b.len() && kind(b[i]) == Some(k) {
                i += 1;
            }
        } else {
            // Un caractère « autre » forme un jeton à lui seul (octets UTF-8
            // d'un même caractère compris).
            while i < b.len() && !s.is_char_boundary(i) {
                i += 1;
            }
        }
        out.push((k, &s[start..i]));
    }
    out
}

/// `ConvertResText` : « 1920x1080 », bornes 32 à 16384 comprises.
pub(crate) fn convert_res_text(s: &str) -> Option<(u32, u32)> {
    let t = base_tokens(s);
    let [(Tok::Digit, w), (Tok::Alpha, x), (Tok::Digit, h)] = t.as_slice() else { return None };
    if !x.eq_ignore_ascii_case("x") {
        return None;
    }
    // `std::stoul` (32 bits sous Windows) : un nombre trop grand échoue.
    let cx: u32 = w.parse().ok()?;
    let cy: u32 = h.parse().ok()?;
    if cx > 16384 || cy > 16384 || cx < 32 || cy < 32 {
        return None;
    }
    Some((cx, cy))
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// `aspect_ratio` : 8:5 s'écrit 16:10.
pub(crate) fn aspect_ratio(cx: u32, cy: u32) -> (u32, u32) {
    let g = gcd(cx, cy).max(1);
    match (cx / g, cy / g) {
        (8, 5) => (16, 10),
        r => r,
    }
}

fn res_string(cx: u32, cy: u32) -> String {
    format!("{cx}x{cy}")
}

fn aspect_text((cx, cy): (u32, u32)) -> String {
    let (a, b) = aspect_ratio(cx, cy);
    format!("Format d'image {a}:{b}")
}

/// Widgets modifiés depuis le chargement (propriété « changed » d'OBS).
#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct Changed {
    pub base: bool,
    pub output: bool,
    pub scale: bool,
    pub fps_type: bool,
    pub fps_common: bool,
    pub fps_int: bool,
    pub fps_num: bool,
    pub fps_den: bool,
}

impl Changed {
    fn any(&self) -> bool {
        *self != Self::default()
    }
}

/// Page Vidéo des paramètres.
#[derive(Clone, Debug)]
pub(crate) struct VideoForm {
    pub base_text: String,
    pub output_text: String,
    pub base_list: Vec<String>,
    pub output_list: Vec<String>,
    /// `outputCX` / `outputCY` : dernière sortie valide saisie.
    output_cx: u32,
    output_cy: u32,
    pub base_aspect: String,
    pub scaled_aspect: String,
    /// Valeur du filtre (`bilinear`…) et liste disponible ou non.
    pub scale: String,
    pub scale_enabled: bool,
    pub fps_type: usize,
    pub fps_common: String,
    pub fps_int: i64,
    pub fps_num: i64,
    pub fps_den: i64,
    pub changed: Changed,
    /// `videoMsg` : résolution non valide.
    pub msg: String,
    /// Résolutions imposées par le service de diffusion : la sortie devient
    /// une liste fermée (`UpdateResFPSLimits`).
    pub locked_res: Option<Vec<String>>,
    /// Débit d'images maximal du service (0 : aucun) : débits courants
    /// au-delà et types entier ou fraction grisés.
    pub max_fps: i64,
}

/// `sscanf("%lf")` d'un débit courant (« 24 NTSC » vaut 24).
pub(crate) fn fps_value(s: &str) -> f64 {
    let t = s.trim_start();
    let n = t.bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count();
    t[..n].parse().unwrap_or(0.0)
}

impl VideoForm {
    /// `LoadVideoSettings`. `screens` : tailles physiques des écrans ;
    /// `primary` : taille par défaut de la base (écran principal).
    pub fn load(c: &Config, screens: &[(u32, u32)], primary: (u32, u32)) -> Self {
        let uint = |k: &str, d: u64| if c.has_user_value("Video", k) { c.get_uint("Video", k) } else { d };
        let cx = uint("BaseCX", primary.0 as u64) as u32;
        let cy = uint("BaseCY", primary.1 as u64) as u32;
        let (dcx, dcy) = default_output(cx, cy);
        let out_cx = uint("OutputCX", dcx as u64) as u32;
        let out_cy = uint("OutputCY", dcy as u64) as u32;

        let mut base_list: Vec<String> = Vec::new();
        for &(w, h) in screens.iter().chain(&[(1920, 1080), (1280, 720)]) {
            let r = res_string(w, h);
            if !base_list.contains(&r) {
                base_list.push(r);
            }
        }
        let mut f = Self {
            base_text: res_string(cx, cy),
            output_text: String::new(),
            base_list,
            output_list: Vec::new(),
            output_cx: 0,
            output_cy: 0,
            base_aspect: String::new(),
            scaled_aspect: String::new(),
            scale: c.get_string("Video", "ScaleType").unwrap_or("bicubic").to_owned(),
            scale_enabled: false,
            fps_type: 0,
            fps_common: String::new(),
            fps_int: 0,
            fps_num: 0,
            fps_den: 0,
            changed: Changed::default(),
            msg: String::new(),
            locked_res: None,
            max_fps: 0,
        };
        // `LoadResolutionLists` (chargement : les signaux ne marquent rien).
        let out = res_string(out_cx, out_cy);
        f.recalc_output(&out);
        f.reset_downscales(cx, cy, true);
        f.output_text = out;
        f.base_aspect = aspect_text((cx, cy));
        // `LoadFPSData`
        let common = c.get_string("Video", "FPSCommon").unwrap_or("30");
        f.fps_common = FPS_COMMON.iter().find(|v| **v == common).unwrap_or(&FPS_COMMON[4]).to_string();
        f.fps_int = uint("FPSInt", 30) as i64;
        f.fps_num = uint("FPSNum", 30) as i64;
        f.fps_den = uint("FPSDen", 1) as i64;
        f.fps_type = match uint("FPSType", 0) {
            t @ 0..=2 => t as usize,
            _ => 0,
        };
        f.load_downscale_filters(true);
        f
    }

    /// `RecalcOutputResPixels`
    fn recalc_output(&mut self, text: &str) {
        if let Some((cx, cy)) = convert_res_text(text) {
            self.output_cx = cx;
            self.output_cy = cy;
            self.scaled_aspect = aspect_text((cx, cy));
        }
    }

    /// `LoadDownscaleFilters` : la liste est refaite, ce qui la marque
    /// modifiée hors chargement (signal de la liste dans OBS).
    fn load_downscale_filters(&mut self, loading: bool) {
        if self.base_text == self.output_text {
            self.scale_enabled = false;
        } else {
            self.scale_enabled = true;
            self.scale = match self.scale.as_str() {
                "bilinear" | "lanczos" | "area" => self.scale.clone(),
                _ => "bicubic".into(),
            };
        }
        if !loading {
            self.changed.scale = true;
        }
    }

    /// `ResetDownscales` (partie résolution de sortie), sans effet sur une
    /// liste imposée par le service.
    fn reset_downscales(&mut self, cx: u32, cy: u32, loading: bool) {
        if self.locked_res.is_some() {
            return;
        }
        let (mut out_cx, mut out_cy) = (self.output_cx, self.output_cy);
        let old = if out_cx == 0 || out_cy == 0 {
            out_cx = cx;
            out_cy = cy;
            self.base_text.clone()
        } else {
            res_string(out_cx, out_cy)
        };
        self.output_list.clear();
        let mut best = String::new();
        let mut best_diff = i32::MAX;
        for v in VALS {
            let dcx = ((cx as f64 / v) as u32) & 0xFFFF_FFFC;
            let dcy = ((cy as f64 / v) as u32) & 0xFFFF_FFFE;
            let res = res_string(dcx, dcy);
            self.output_list.push(res.clone());
            // Calcul en `int` comme le C (débordement compris).
            let new_px = dcx.wrapping_mul(dcy) as i32;
            let old_px = out_cx.wrapping_mul(out_cy) as i32;
            let diff = new_px.wrapping_sub(old_px).wrapping_abs();
            if diff < best_diff {
                best = res;
                best_diff = diff;
            }
        }
        let base_aspect = cx as f32 / cy as f32;
        let out_aspect = out_cx as f32 / out_cy as f32;
        let close = (base_aspect - out_aspect).abs() <= 0.01;
        self.output_text = if close { old } else { best };
        if !loading {
            // `on_outputResolution_editTextChanged`
            let t = self.output_text.clone();
            self.recalc_output(&t);
            self.load_downscale_filters(false);
        }
        if !close {
            self.changed.output = true;
        }
    }

    /// `ResFPSValid` : sortie dans la liste du service, débit courant
    /// sous son maximum.
    pub fn res_fps_valid(&self, res: &[(i64, i64)], max_fps: i64) -> bool {
        if res.is_empty() && max_fps == 0 {
            return true;
        }
        if !res.is_empty() {
            let (Some(cx), Some(cy)) = crate::services::scan_res(&self.output_text) else { return false };
            if !res.contains(&(cx, cy)) {
                return false;
            }
        }
        if max_fps > 0 && (self.fps_type != 0 || fps_value(&self.fps_common) as f32 > max_fps as f32) {
            return false;
        }
        true
    }

    /// Valeurs compatibles les plus proches (`set_closest_res` et boucle de
    /// `UpdateResFPSLimits`) : résolution et débit courant ≤ maximum.
    pub fn closest(&self, res: &[(i64, i64)], max_fps: i64) -> ((i64, i64), Option<usize>) {
        let (a, b) = crate::services::scan_res(&self.output_text);
        let (mut cx, mut cy) = (a.unwrap_or(0), b.unwrap_or(0));
        let (sx, sy) = (cx, cy);
        let mut best = i64::from(i32::MAX);
        for &(rx, ry) in res {
            let d = (sx - rx).abs() + (sy - ry).abs();
            if d < best {
                best = d;
                (cx, cy) = (rx, ry);
            }
        }
        let mut fps = None;
        if max_fps > 0 {
            let cur = match self.fps_type {
                1 => self.fps_int as f64,
                2 => self.fps_num as f64 / self.fps_den as f64,
                _ => fps_value(&self.fps_common),
            };
            let mut best = 1_000_000_000_000.0;
            for (i, f) in FPS_COMMON.iter().enumerate() {
                let v = fps_value(f);
                if v > max_fps as f64 {
                    continue;
                }
                let d = (v - cur).abs();
                if d < best {
                    best = d;
                    fps = Some(i);
                }
            }
        }
        ((cx, cy), fps)
    }

    /// Fin de `UpdateResFPSLimits` : sortie limitée aux résolutions du
    /// service (la plus proche choisie) ou rendue libre, débit ramené sous le
    /// maximum. `marked` : valeurs incompatibles remplacées (`!valid`).
    pub fn enforce(
        &mut self,
        res: &[(i64, i64)],
        max_fps: i64,
        (cx, cy): (i64, i64),
        fps: Option<usize>,
        marked: bool,
    ) {
        if !res.is_empty() {
            self.locked_res = Some(res.iter().map(|(a, b)| format!("{a}x{b}")).collect());
            self.output_text = if res.contains(&(cx, cy)) { format!("{cx}x{cy}") } else { String::new() };
            if marked {
                self.changed.output = true;
            }
            let t = self.output_text.clone();
            self.recalc_output(&t);
            // Format et filtre suivent la sortie (OBS les laisse figés avec
            // sa liste fermée) ; rien n'est marqué modifié pour autant.
            self.load_downscale_filters(true);
        } else if self.locked_res.take().is_some() {
            // `RecreateOutputResolutionWidget` puis `ResetDownscales` : la
            // liste des réductions revient, le texte reste.
            let text = self.output_text.clone();
            if let Some((bcx, bcy)) = convert_res_text(&self.base_text) {
                self.reset_downscales(bcx, bcy, true);
            }
            self.output_text = text;
        }
        self.max_fps = max_fps;
        if max_fps > 0 {
            if self.fps_type != 0 {
                self.fps_type = 0;
                self.changed.fps_type = true;
            }
            if let Some(i) = fps
                && self.fps_common != FPS_COMMON[i]
            {
                self.fps_common = FPS_COMMON[i].into();
                self.changed.fps_common = true;
            }
            if marked {
                self.changed.fps_type = true;
                self.changed.fps_common = true;
            }
        }
    }

    /// Choix dans la liste imposée (`VideoChangedResolution`).
    pub fn output_picked(&mut self) {
        if self.valid() {
            self.changed.output = true;
        }
        let t = self.output_text.clone();
        self.recalc_output(&t);
        self.load_downscale_filters(true);
    }

    /// `ValidResolutions`
    fn valid(&mut self) -> bool {
        let ok = convert_res_text(&self.base_text).is_some() && convert_res_text(&self.output_text).is_some();
        self.msg = if ok { String::new() } else { INVALID_RES.into() };
        ok
    }

    /// Texte de la résolution de base modifié.
    pub fn base_edited(&mut self) {
        if self.valid() {
            self.changed.base = true;
            if let Some((cx, cy)) = convert_res_text(&self.base_text) {
                self.base_aspect = aspect_text((cx, cy));
                self.reset_downscales(cx, cy, false);
            }
        }
    }

    /// Texte de la résolution de sortie modifié.
    pub fn output_edited(&mut self) {
        if self.valid() {
            self.changed.output = true;
        }
        let t = self.output_text.clone();
        self.recalc_output(&t);
        self.load_downscale_filters(false);
    }

    /// `SaveVideoSettings` : seules les valeurs modifiées sont écrites.
    pub fn save(&self, c: &mut Config) {
        if self.changed.base
            && let Some((cx, cy)) = convert_res_text(&self.base_text)
        {
            c.set_uint("Video", "BaseCX", cx as u64);
            c.set_uint("Video", "BaseCY", cy as u64);
        }
        if self.changed.output
            && let Some((cx, cy)) = convert_res_text(&self.output_text)
        {
            c.set_uint("Video", "OutputCX", cx as u64);
            c.set_uint("Video", "OutputCY", cy as u64);
        }
        if self.changed.fps_type {
            c.set_uint("Video", "FPSType", self.fps_type as u64);
        }
        if self.changed.fps_common {
            c.set_string("Video", "FPSCommon", &self.fps_common);
        }
        if self.changed.fps_int {
            c.set_int("Video", "FPSInt", self.fps_int);
        }
        if self.changed.fps_num {
            c.set_int("Video", "FPSNum", self.fps_num);
        }
        if self.changed.fps_den {
            c.set_int("Video", "FPSDen", self.fps_den);
        }
        if self.changed.scale {
            c.set_string("Video", "ScaleType", &self.scale);
        }
    }
}

/// Sortie par défaut d'OBS : pas plus de pixels que 1280x720
/// (`InitBasicConfigDefaults`, `scaled_vals`).
fn default_output(cx: u32, cy: u32) -> (u32, u32) {
    const SCALED: [f64; 11] = [1.0, 1.25, 1.0 / 0.75, 1.5, 1.0 / 0.6, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0];
    let (mut sx, mut sy) = (cx, cy);
    let mut i = 0;
    while (sx as u64 * sy as u64) > 1280 * 720 && i < SCALED.len() {
        let s = SCALED[i];
        i += 1;
        sx = (cx as f64 / s) as u32;
        sy = (cy as f64 / s) as u32;
    }
    (sx, sy)
}

/// Page des paramètres ouverte.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tab {
    General,
    Appearance,
    Stream,
    Output,
    Video,
    Audio,
    Hotkeys,
    Accessibility,
    Advanced,
    Summary,
}

/// Les pages, leur nom et leur icône.
const TABS: [(Tab, &str, &str); 10] = [
    (Tab::General, "Général", icon::GEAR_SIX),
    (Tab::Appearance, "Apparence", icon::PALETTE),
    (Tab::Stream, "Stream (flux)", icon::BROADCAST),
    (Tab::Output, "Sortie", icon::EXPORT),
    (Tab::Audio, "Audio", icon::SPEAKER_HIGH),
    (Tab::Video, "Vidéo", icon::MONITOR),
    (Tab::Hotkeys, "Raccourcis clavier", icon::KEYBOARD),
    (Tab::Accessibility, "Accessibilité", icon::WHEELCHAIR),
    (Tab::Advanced, "Avancé", icon::SLIDERS_HORIZONTAL),
    (Tab::Summary, "Résumé du profil", icon::INFO),
];

/// Bouton choisi dans la fenêtre « Paramètres ».
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
    None,
    Ok,
    Cancel,
    Apply,
}

/// État de la fenêtre de paramètres : formulaires chargés depuis le profil.
pub(crate) struct SettingsState {
    pub tab: Tab,
    pub video: VideoForm,
    pub audio: AudioForm,
    pub hotkeys: HotkeysForm,
    pub general: crate::settings_general::GeneralForm,
    pub a11y: crate::a11y::A11yForm,
    pub appearance: crate::settings_appearance::AppearanceForm,
    pub stream: crate::settings_stream::StreamForm,
    pub output: crate::settings_output::OutputForm,
    pub advanced: crate::settings_advanced::AdvancedForm,
    /// Contrôles d'encodeur et de résolution liés au service de diffusion.
    pub checks: crate::stream_checks::StreamChecks,
    /// `basic.ini` du profil.
    pub path: PathBuf,
    /// `user.ini` (réglages de l'utilisateur).
    pub user_path: PathBuf,
    /// `global.ini` (réglages de l'application : priorité, rendu…).
    pub app_path: PathBuf,
    pub error: Option<String>,
}

pub(crate) fn screens() -> (Vec<(u32, u32)>, (u32, u32)) {
    let mons = obs_platform::capture::monitors();
    let list: Vec<(u32, u32)> = mons.iter().map(|m| (m.width.max(0) as u32, m.height.max(0) as u32)).collect();
    let primary = mons.iter().find(|m| m.primary).map_or((1920, 1080), |m| (m.width as u32, m.height as u32));
    (list, primary)
}

impl SettingsState {
    pub fn load(
        profile_ini: &Path,
        user_ini: &Path,
        tab: Tab,
        l: Option<&Loaded>,
        hotkeys: HotkeysForm,
        interface: crate::a11y::Interface,
    ) -> Result<Self, String> {
        let c = Config::open(profile_ini, OpenType::Always).map_err(|e| format!("{e:?}"))?;
        let u = Config::open(user_ini, OpenType::Always).map_err(|e| format!("{e:?}"))?;
        let (list, primary) = screens();
        let int = |k: &str, d: i64| if c.get_string("Video", k).is_some() { c.get_int("Video", k) } else { d };
        let output = (int("OutputCX", 1920) as u32, int("OutputCY", 1080) as u32);
        let (num, den) = match int("FPSType", 0) {
            1 => (int("FPSInt", 30) as u32, 1),
            2 => (int("FPSNum", 30) as u32, int("FPSDen", 1).max(1) as u32),
            _ => crate::model::fps_common(c.get_string("Video", "FPSCommon").unwrap_or("30")),
        };
        let obs_dir = user_ini.parent().unwrap_or(Path::new("."));
        let app_path = obs_dir.join("global.ini");
        let app = Config::open(&app_path, OpenType::Always).map_err(|e| format!("{e:?}"))?;
        let mut stream = crate::settings_stream::StreamForm::load(
            profile_ini.parent().unwrap_or(Path::new(".")),
            &c,
            crate::services::Catalog::load(Some(&crate::services::config_dir(obs_dir))),
            output,
            num as f64 / den.max(1) as f64,
        );
        // Ni le principal ni les canevas temporaires (`EPHEMERAL`).
        stream.canvases = l.map_or_else(Vec::new, |l| {
            l.canvases
                .iter()
                .filter(|(i, _)| i.flags & (1 << 4) == 0)
                .map(|(i, _)| (i.uuid.clone(), i.name.clone()))
                .collect()
        });
        let base = (int("BaseCX", primary.0 as i64) as u32, int("BaseCY", primary.1 as i64) as u32);
        let output_form = crate::settings_output::OutputForm::load(
            &c,
            profile_ini.parent().unwrap_or(Path::new(".")),
            crate::encoders::Encoders::load(Some(obs_dir)),
            base,
            output,
            u.get_bool("General", "EnableCustomServerVodTrack"),
        );
        let checks = crate::stream_checks::StreamChecks::new(&stream);
        Ok(Self {
            tab,
            checks,
            video: VideoForm::load(&c, &list, primary),
            audio: AudioForm::load(&c, &u, l),
            hotkeys,
            general: crate::settings_general::GeneralForm::load(&u, &app, &c, Some(obs_dir)),
            a11y: crate::a11y::A11yForm::load(&u, interface),
            appearance: crate::settings_appearance::AppearanceForm::load(
                crate::themes::find(user_ini.parent().map(|d| d.join("themes")).as_deref()),
                &u,
            ),
            stream,
            output: output_form,
            advanced: crate::settings_advanced::AdvancedForm::load(&app, &u, &c),
            path: profile_ini.to_owned(),
            user_path: user_ini.to_owned(),
            app_path,
            error: None,
        })
    }

    fn dirty(&self) -> bool {
        self.video.changed.any()
            || self.audio.any()
            || self.hotkeys.any()
            || self.general.any()
            || self.a11y.any()
            || self.appearance.any()
            || self.stream.any()
            || self.output.any()
            || self.advanced.any()
    }
}

/// Champ modifiable avec sa liste (`QComboBox` éditable).
fn edit_combo(ui: &mut egui::Ui, id: &str, text: &mut String, items: &[String]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let r = ui.add(egui::TextEdit::singleline(text).desired_width(200.0));
        if r.changed() {
            changed = true;
        }
        egui::ComboBox::from_id_salt(id).selected_text("").width(28.0).show_ui(ui, |ui| {
            for it in items {
                if ui.selectable_label(it == text, it).clicked() && it != text {
                    *text = it.clone();
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Liste déroulante sur des libellés fixes ; renvoie l'index choisi.
fn pick(ui: &mut egui::Ui, id: &str, items: &[&str], current: usize, width: f32) -> Option<usize> {
    pick_with(ui, id, items, current, width, |_| true)
}

/// `pick` dont certains éléments sont grisés (`SetComboItemEnabled`).
fn pick_with(
    ui: &mut egui::Ui,
    id: &str,
    items: &[&str],
    current: usize,
    width: f32,
    enabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut out = None;
    let r = egui::ComboBox::from_id_salt(id).selected_text(items[current]).width(width).show_ui(ui, |ui| {
        for (i, n) in items.iter().enumerate() {
            let item = ui.add_enabled(enabled(i), egui::Button::selectable(current == i, *n));
            if item.clicked() && current != i {
                out = Some(i);
            }
        }
    });
    // Nom accessible : l'élément choisi (la liste n'a pas de libellé).
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, items[current]));
    out
}

/// Libellé de formulaire aligné à droite (`QFormLayout` d'OBS).
pub(crate) fn form_label(ui: &mut egui::Ui, text: &str) {
    form_label_colored(ui, text, PARAGRAPH());
}

pub(crate) fn form_label_colored(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    ui.allocate_ui_with_layout(egui::vec2(340.0, 24.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_size(egui::vec2(340.0, 24.0));
        ui.label(RichText::new(text).color(color));
    });
}

/// Bloc de la page (`QGroupBox`).
pub(crate) fn group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(SECTION())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(4.0)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(RichText::new(title).font(medium(15.0)).color(TITLE()));
                ui.add_space(8.0);
            }
            add(ui);
        });
    ui.add_space(12.0);
}

fn video_page(ui: &mut egui::Ui, v: &mut VideoForm) {
    group(ui, "", |ui| {
        egui::Grid::new("video-form").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            form_label(ui, "Résolution de base (canevas)");
            ui.horizontal(|ui| {
                let list = v.base_list.clone();
                if edit_combo(ui, "base-res", &mut v.base_text, &list) {
                    v.base_edited();
                }
                ui.label(RichText::new(&v.base_aspect).color(ICON()));
            });
            ui.end_row();
            form_label(ui, "Résolution de Sortie (mise à l'échelle)");
            ui.horizontal(|ui| {
                if let Some(list) = v.locked_res.clone() {
                    // Liste fermée : seules les résolutions du service.
                    let cur = list.iter().position(|r| *r == v.output_text);
                    let names: Vec<&str> = list.iter().map(String::as_str).collect();
                    let shown = cur.map_or("", |i| names[i]);
                    let mut out = None;
                    let r = egui::ComboBox::from_id_salt("out-res-service").selected_text(shown).width(226.0).show_ui(
                        ui,
                        |ui| {
                            for (i, n) in names.iter().enumerate() {
                                if ui.selectable_label(cur == Some(i), *n).clicked() && cur != Some(i) {
                                    out = Some(i);
                                }
                            }
                        },
                    );
                    r.response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Résolution de Sortie (mise à l'échelle)")
                    });
                    if let Some(i) = out {
                        v.output_text.clone_from(&list[i]);
                        v.output_picked();
                    }
                } else {
                    let list = v.output_list.clone();
                    if edit_combo(ui, "out-res", &mut v.output_text, &list) {
                        v.output_edited();
                    }
                }
                ui.label(RichText::new(&v.scaled_aspect).color(ICON()));
            });
            ui.end_row();
            form_label(ui, "Filtrage de la mise à l'échelle");
            ui.add_enabled_ui(v.scale_enabled, |ui| {
                let shown = if v.scale_enabled {
                    SCALE_TYPES.iter().find(|(k, _)| *k == v.scale).map_or("", |(_, n)| n)
                } else {
                    SCALE_UNAVAILABLE
                };
                egui::ComboBox::from_id_salt("scale").selected_text(shown).width(460.0).show_ui(ui, |ui| {
                    for (k, n) in SCALE_TYPES {
                        if ui.selectable_label(v.scale == k, n).clicked() && v.scale != k {
                            v.scale = k.into();
                            v.changed.scale = true;
                        }
                    }
                });
            });
            ui.end_row();
            ui.allocate_ui_with_layout(
                egui::vec2(340.0, 24.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.set_min_size(egui::vec2(340.0, 24.0));
                    let limited = v.max_fps > 0;
                    if let Some(i) = pick_with(ui, "fps-type", &FPS_TYPES, v.fps_type, 300.0, |i| i == 0 || !limited) {
                        v.fps_type = i;
                        v.changed.fps_type = true;
                    }
                },
            );
            ui.horizontal(|ui| match v.fps_type {
                0 => {
                    let cur = FPS_COMMON.iter().position(|f| *f == v.fps_common).unwrap_or(4);
                    let max = v.max_fps;
                    let ok = |i: usize| max == 0 || fps_value(FPS_COMMON[i]) <= max as f64;
                    if let Some(i) = pick_with(ui, "fps-common", &FPS_COMMON, cur, 120.0, ok) {
                        v.fps_common = FPS_COMMON[i].into();
                        v.changed.fps_common = true;
                    }
                }
                1 => {
                    if ui.add(egui::DragValue::new(&mut v.fps_int).range(1..=120)).changed() {
                        v.changed.fps_int = true;
                    }
                }
                _ => {
                    ui.label(RichText::new("Numérateur").color(ICON()));
                    if ui.add(egui::DragValue::new(&mut v.fps_num).range(1..=1_000_000)).changed() {
                        v.changed.fps_num = true;
                    }
                    ui.label(RichText::new("Dénominateur").color(ICON()));
                    if ui.add(egui::DragValue::new(&mut v.fps_den).range(1..=1_000_000)).changed() {
                        v.changed.fps_den = true;
                    }
                }
            });
            ui.end_row();
        });
        if !v.msg.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new(&v.msg).color(WARNING()));
        }
    });
}

fn audio_page(ui: &mut egui::Ui, a: &mut AudioForm, adv: &mut crate::settings_advanced::AdvancedForm) {
    group(ui, "Général", |ui| {
        egui::Grid::new("audio-general").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            form_label(ui, "Fréquence d'échantillonnage");
            if let Some(i) = pick(ui, "sample-rate", &SAMPLE_RATES, a.sample_rate, 160.0) {
                a.sample_rate = i;
                a.changed.sample_rate = true;
            }
            ui.end_row();
            form_label(ui, "Canaux");
            if let Some(i) = pick(ui, "channels", &CHANNELS, a.channels, 160.0) {
                a.pick_channels(i);
            }
            ui.end_row();
        });
        if a.restart_needed() {
            ui.add_space(8.0);
            ui.label(RichText::new(RESTART).color(WARNING()));
        }
        let w = a.warnings();
        if !w.is_empty() {
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(w).color(WARNING())).wrap());
        }
    });
    group(ui, "Périphériques audio globaux", |ui| {
        egui::Grid::new("audio-devices").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            for (i, (key, _, label, _)) in GLOBALS.iter().enumerate() {
                let d = &mut a.devices[i];
                form_label_colored(ui, label, if d.missing { WARNING() } else { PARAGRAPH() });
                let shown = d.items.iter().find(|(_, v)| *v == d.current).map_or("", |(n, _)| n.as_str()).to_owned();
                egui::ComboBox::from_id_salt(("global", *key)).selected_text(shown).width(420.0).show_ui(ui, |ui| {
                    for (n, v) in &d.items {
                        if ui.selectable_label(*v == d.current, n).clicked() && *v != d.current {
                            d.current = v.clone();
                            a.changed.sources = true;
                        }
                    }
                });
                ui.end_row();
            }
        });
    });
    group(ui, "VU-mètre", |ui| {
        egui::Grid::new("audio-meters").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            form_label(ui, "Taux de décroissance");
            let names: Vec<&str> = DECAYS.iter().map(|(n, _)| *n).collect();
            if let Some(i) = pick(ui, "decay", &names, a.decay, 220.0) {
                a.decay = i;
                a.changed.decay = true;
            }
            ui.end_row();
            form_label(ui, "Type de crête pour le VU-mètre");
            if let Some(i) = pick(ui, "peak", &PEAKS, a.peak, 320.0) {
                a.peak = i;
                a.changed.peak = true;
            }
            ui.end_row();
        });
    });
    group(ui, "Avancé", |ui| {
        egui::Grid::new("audio-avance").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            crate::settings_advanced::audio_group(ui, adv);
            form_label(ui, "");
            let mut ll = a.low_latency;
            if crate::settings_general::check(
                ui,
                &mut ll,
                a.loaded_low_latency(),
                "Mode de mise en mémoire tampon audio faible (Pour les sorties Decklink/NDI)",
            )
            .changed()
            {
                a.toggle_low_latency(ll);
            }
            ui.end_row();
        });
    });
    if a.push.is_empty() {
        return;
    }
    group(ui, "Raccourcis clavier", |ui| {
        egui::Grid::new("audio-push").num_columns(2).spacing([16.0, 14.0]).show(ui, |ui| {
            for p in &mut a.push {
                form_label(ui, &p.name);
                ui.vertical(|ui| {
                    let mut c = false;
                    c |= ui.checkbox(&mut p.ptm, "Activer \"Appuyer-pour-désactiver\" (Push-to-mute)").changed();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Délai du \"Appuyer-pour-désactiver\" (Push-to-mute)").color(ICON()));
                        c |= ui
                            .add(egui::DragValue::new(&mut p.ptm_delay).range(0..=i32::MAX).suffix("\u{a0}ms"))
                            .changed();
                    });
                    c |= ui.checkbox(&mut p.ptt, "Activer le \"Appuyer-pour-parler\" (Push-to-talk)").changed();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Délai du \"Appuyer-pour-parler\" (Push-to-talk)").color(ICON()));
                        c |= ui
                            .add(egui::DragValue::new(&mut p.ptt_delay).range(0..=i32::MAX).suffix("\u{a0}ms"))
                            .changed();
                    });
                    if c {
                        a.changed.sources = true;
                    }
                });
                ui.end_row();
            }
        });
    });
}

/// Confirmation des choix audio (multicanal, tampon faible latence).
fn audio_modal(ctx: &egui::Context, a: &mut AudioForm) {
    let Some(ask) = a.ask else { return };
    let (title, text) = match ask {
        AudioAsk::Surround(..) => (
            "Activer le son multicanal ?",
            format!("{RESTART}\n\n{MULTI_WARNING}\n\nÊtes vous sûr de vouloir activer le son multicanal ?"),
        ),
        AudioAsk::LowLatency => (
            "Activer le mode de mise en mémoire tampon audio à faible latence ?",
            format!(
                "{LL_WARNING}\n\nÊtes-vous sûr de vouloir activer le mode de mise en mémoire tampon à faible latence ?"
            ),
        ),
    };
    let mut answer = None;
    crate::fenetre::Modal::new(egui::Id::unique("audio-ask")).show(ctx, |ui| {
        ui.set_max_width(520.0);
        crate::fenetre::heading(ui, title, 16.0);
        ui.add_space(8.0);
        ui.add(egui::Label::new(RichText::new(text.clone()).color(PARAGRAPH())).wrap());
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(ACCENT())).clicked() {
                answer = Some(true);
            }
            let no = egui::Button::new(RichText::new("Non").color(TITLE())).fill(BORDER());
            if ui.add(no).clicked() || crate::fenetre::closing() {
                answer = Some(false);
            }
        });
    });
    if let Some(y) = answer {
        a.answer(y);
    }
}

impl App {
    pub(crate) fn profile_ini(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join("basic/profiles").join(self.profile_dir.as_ref()?).join("basic.ini"))
    }

    fn load_settings(&self, tab: Tab) -> Result<SettingsState, String> {
        let path = self.profile_ini().ok_or("aucun profil")?;
        let user = self.dir.as_ref().ok_or("aucun dossier")?.join("user.ini");
        let mut groups: Vec<crate::settings_hotkeys::Group> = self
            .scene_hk
            .iter()
            .map(|h| crate::settings_hotkeys::Group {
                uuid: h.uuid.clone(),
                name: h.name.clone(),
                frontend: false,
                scene: h.is_scene,
                ids: h.ids(),
            })
            .collect();
        if let Some(f) = &self.frontend_hk {
            groups.push(crate::settings_hotkeys::Group {
                uuid: String::new(),
                name: String::new(),
                frontend: true,
                scene: false,
                ids: f.ids(),
            });
        }
        groups.extend(self.audio_ctl.iter().filter_map(|c| {
            let h = c.hotkeys.as_ref()?;
            Some(crate::settings_hotkeys::Group {
                uuid: c.uuid.clone(),
                name: c.name.clone(),
                frontend: false,
                scene: false,
                ids: h.ids.clone(),
            })
        }));
        groups.extend(self.source_hk.iter().map(|h| crate::settings_hotkeys::Group {
            uuid: h.uuid.clone(),
            name: h.name.clone(),
            frontend: false,
            scene: false,
            ids: h.ids.clone(),
        }));
        let hotkeys = HotkeysForm::load(&self.hotkeys, groups);
        SettingsState::load(&path, &user, tab, self.loaded.as_ref().ok(), hotkeys, self.interface)
    }

    /// Charge le formulaire s'il ne l'est pas (premier affichage, profil
    /// changé).
    fn settings_state(&mut self) -> Option<&mut SettingsState> {
        let path = self.profile_ini()?;
        if self.settings.as_ref().is_none_or(|s| s.path != path) {
            let tab = self.settings.as_ref().map_or(Tab::Video, |s| s.tab);
            match self.load_settings(tab) {
                Ok(s) => self.settings = Some(s),
                Err(e) => {
                    self.notify(format!("basic.ini illisible : {e}"));
                    return None;
                }
            }
        }
        self.settings.as_mut()
    }

    /// `SaveSettings` : `basic.ini`, `user.ini`, puis les sources de la
    /// collection (appuyer pour couper / parler, périphériques globaux) ;
    /// le profil est relu et l'interface suit.
    pub(crate) fn apply_settings(&mut self) {
        let Some(s) = self.settings.as_mut() else { return };
        let write = |path: &Path, f: &mut dyn FnMut(&mut Config)| -> Result<(), String> {
            let mut c = Config::open(path, OpenType::Always).map_err(|e| format!("{e:?}"))?;
            f(&mut c);
            c.save_safe("tmp", None).map_err(|e| format!("{e:?}"))
        };
        // `SaveHotkeySettings` : nouvelles combinaisons dans le gestionnaire ;
        // celles de l'interface vont dans [Hotkeys] de basic.ini.
        let changes = s.hotkeys.changes();
        for (id, combos, _) in &changes {
            self.hotkeys.load_bindings(*id, combos);
        }
        let frontend_changed: Vec<obs_hotkey::HotkeyId> =
            changes.iter().filter(|(_, _, u)| u.is_none()).map(|(id, _, _)| *id).collect();
        let frontend = &self.frontend_hk;
        // Transitions rapides : leurs touches vont aussi dans la collection
        // (`SaveQuickTransitions`).
        if let Some(f) = frontend
            && frontend_changed.iter().any(|&i| f.is_quick(i))
            && let Some(d) = self.doc.as_mut()
        {
            d.set_quick_transitions(&self.quick, |q| f.quick_bindings(q));
        }
        let mut user_cfg = None;
        let mut stream_err = None;
        let result = write(&s.path, &mut |c| {
            // Page Stream : service.json puis [Stream1] (`SaveStream1Settings`).
            if s.stream.any()
                && let Err(e) = s.stream.save(c)
            {
                stream_err = Some(e);
            }
            // Page Sortie : [Output], [SimpleOutput], [AdvOut].
            if s.output.any() {
                s.output.save(c);
            }
            s.video.save(c);
            // Page Général : statistiques au démarrage ([General]).
            if s.general.any() {
                s.general.save_basic(c);
            }
            // Page Avancé : [Video], [Audio], [Output], [SimpleOutput].
            if s.advanced.any() {
                s.advanced.save_basic(c);
            }
            if let Some(f) = frontend {
                f.save(c, &frontend_changed);
            }
            let mut u = Config::open(&s.user_path, OpenType::Always).ok();
            if let Some(u) = u.as_mut() {
                s.audio.save_config(c, u);
            }
            user_cfg = u;
        });
        if let Err(e) = result {
            s.error = Some(format!("basic.ini non écrit : {e}"));
            return;
        }
        if let Some(e) = stream_err {
            s.error = Some(format!("service.json non écrit : {e}"));
            return;
        }
        if s.output.any()
            && let Err(e) = s.output.save_encoder_files()
        {
            s.error = Some(format!("réglages de l'encodeur non écrits : {e}"));
            return;
        }
        if s.audio.changed.low_latency
            && let Some(u) = user_cfg
            && let Err(e) = u.save_safe("tmp", None)
        {
            s.error = Some(format!("user.ini non écrit : {e:?}"));
            return;
        }
        // Page Avancé (`SaveAdvancedSettings`) : global.ini et user.ini ;
        // l'atténuation de Windows et le focus des raccourcis suivent aussitôt.
        if s.advanced.any() {
            let mut ducking = false;
            if let Err(e) = write(&s.app_path, &mut |a| ducking = s.advanced.save_app(a)) {
                s.error = Some(format!("global.ini non écrit : {e}"));
                return;
            }
            if let Err(e) = write(&s.user_path, &mut |u| s.advanced.save_user(u)) {
                s.error = Some(format!("user.ini non écrit : {e}"));
                return;
            }
            if ducking {
                obs_platform::system::disable_audio_ducking(s.advanced.now.ducking_off);
            }
            self.ducking_off = s.advanced.now.ducking_off;
            s.advanced.now.hotkey_focus.clone_into(&mut self.hotkey_focus);
            self.hotkeys_on = None;
        }
        // Page Général : user.ini, puis le logiciel suit (magnétisme, mode
        // studio, fenêtres masquées aux captures).
        if s.general.any() {
            if let Err(e) = write(&s.user_path, &mut |u| s.general.save(u)) {
                s.error = Some(format!("user.ini non écrit : {e}"));
                return;
            }
            if !cfg!(test) && s.general.extra.language != s.general.extra_original.language {
                crate::langue::set(&s.general.extra.language);
            }
            if s.general.app_changed()
                && let Err(e) = write(&s.app_path, &mut |a| s.general.save_app(a))
            {
                s.error = Some(format!("global.ini non écrit : {e}"));
                return;
            }
            self.general = s.general.now;
            self.tray_cfg = crate::tray::TrayCfg::read(self.dir.as_deref());
            self.mv_cfg = crate::multiview::MvCfg::read(self.dir.as_deref());
            self.snapping = crate::xform::snapping(self.dir.as_deref());
        }
        // Apparence : [Appearance] de user.ini (`SaveAppearanceSettings`),
        // puis le thème, la taille de police et la densité s'appliquent.
        if s.appearance.any() {
            if let Err(e) = write(&s.user_path, &mut |u| s.appearance.save(u)) {
                s.error = Some(format!("user.ini non écrit : {e}"));
                return;
            }
            let mut a = s.appearance.now.clone();
            a.density = s.appearance.checked_density();
            crate::themes::activate(&self.egui_ctx, &s.appearance.themes, &a);
            self.appearance = a;
        }
        // Accessibilité : [Accessibility] de user.ini (`SaveA11ySettings`),
        // puis l'aperçu et les vumètres changent de couleurs aussitôt.
        if s.a11y.colors_changed() {
            if let Err(e) = write(&s.user_path, &mut |u| s.a11y.now.save(u)) {
                s.error = Some(format!("user.ini non écrit : {e}"));
                return;
            }
            crate::a11y::set_colors(s.a11y.now.effective());
        }
        if s.a11y.ui != s.a11y.ui_original {
            let ui = crate::a11y::Interface { reduce_motion: s.a11y.ui.reduce_motion, ..self.interface };
            if !self.layout.ephemeral
                && let Err(e) = ui.save()
            {
                s.error = Some(format!("interface.json non écrit : {e}"));
                return;
            }
            self.interface = ui;
            crate::theme::set_reduced_motion(&self.egui_ctx, ui.reduce_motion);
        }
        if s.audio.changed.sources
            && let Some(doc) = self.doc.as_mut()
        {
            for p in &s.audio.push {
                doc.edit_source_quiet(&p.uuid, |src| {
                    src.push_to_mute = p.ptm;
                    src.push_to_mute_delay = p.ptm_delay.max(0) as u64;
                    src.push_to_talk = p.ptt;
                    src.push_to_talk_delay = p.ptt_delay.max(0) as u64;
                });
            }
            for (i, (key, input, _, name)) in GLOBALS.iter().enumerate() {
                let id = if *input { "wasapi_input_capture" } else { "wasapi_output_capture" };
                doc.reset_audio_device(key, id, &s.audio.devices[i].current, name);
            }
        }
        // « hotkeys » de chaque source touchée réécrit dans la collection.
        let tab = s.tab;
        if let Some(doc) = self.doc.as_mut() {
            let touched = |uuid: &str| changes.iter().any(|(_, _, u)| u.as_deref() == Some(uuid));
            for c in &self.audio_ctl {
                let Some(h) = &c.hotkeys else { continue };
                if touched(&c.uuid) {
                    let data = h.data();
                    doc.edit_source_quiet(&c.uuid, |src| src.hotkeys = data);
                }
            }
            for h in &self.scene_hk {
                if touched(&h.uuid) {
                    let data = h.data();
                    doc.edit_source_quiet(&h.uuid, |src| src.hotkeys = data);
                }
            }
            // Raccourcis propres au type (média, diaporama) : ajoutés à
            // ceux du son, la source n'a qu'un objet « hotkeys ».
            for h in &self.source_hk {
                if touched(&h.uuid) {
                    let data = h.data();
                    doc.edit_source_quiet(&h.uuid, |src| src.hotkeys.apply(&data));
                }
            }
        }
        if let (Some(dir), Some(p)) = (self.dir.clone(), self.profile_dir.clone()) {
            self.profile = crate::model::profile(&dir, &p);
        }
        // Type de crête : les vumètres ouverts suivent (`profileSettingChanged`).
        let true_peak = self.true_peak();
        for st in &self.strips {
            st.meter.lock().unwrap_or_else(|e| e.into_inner()).volmeter.set_peak_meter_type(if true_peak {
                obs_audio::PeakMeterType::True
            } else {
                obs_audio::PeakMeterType::Sample
            });
        }
        // Nouveau canevas, sources globales : l'aperçu et le mixeur suivent.
        self.refresh();
        self.settings = self.load_settings(tab).ok();
    }

    /// Saisie d'un raccourci : les touches vont au champ et à rien d'autre.
    pub(crate) fn capture_hotkey(&mut self, ctx: &egui::Context) {
        let Some(s) = self.settings.as_mut().filter(|s| s.hotkeys.listening.is_some()) else { return };
        s.hotkeys.capture(ctx);
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                )
            })
        });
    }

    /// Ouvre la fenêtre « Paramètres », relue depuis le profil.
    pub(crate) fn open_settings(&mut self) {
        if !self.settings_open {
            self.settings = self.load_settings(Tab::General).ok();
        }
        self.settings_open = true;
    }

    /// Fenêtre « Paramètres » (`OBSBasicSettings`) : les pages à gauche, OK,
    /// Annuler et Appliquer en bas ; elle bloque les autres fenêtres.
    pub(crate) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = true;
        let mut choice = Choice::None;
        let listening = self.settings.as_ref().is_some_and(|s| s.hotkeys.listening.is_some());
        crate::fenetre::Window::new("Paramètres")
            .id(egui::Id::unique("parametres"))
            .open(&mut open)
            .modal(true)
            // Échap peut être le raccourci qu'on saisit.
            .escape(!listening)
            .default_size([1100.0, 760.0])
            .min_size([820.0, 480.0])
            .show(ctx, |ui| {
                let ctx = ui.ctx().clone();
                self.capture_hotkey(&ctx);
                egui::Panel::bottom("parametres-boutons")
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::new().inner_margin(Margin { top: 10, ..Margin::ZERO }))
                    .show(ui, |ui| choice = self.settings_buttons(ui));
                egui::Panel::left("parametres-pages")
                    .exact_size(190.0)
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(egui::Frame::new().fill(SECTION()).corner_radius(6).inner_margin(6))
                    .show(ui, |ui| self.settings_list(ui));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().inner_margin(Margin { left: 12, ..Margin::ZERO }))
                    .show(ui, |ui| {
                        let tab = self.settings.as_ref().map(|s| s.tab);
                        egui::ScrollArea::vertical()
                            .id_salt(("parametres", tab.map(|t| t as u8)))
                            .auto_shrink(false)
                            .show(ui, |ui| {
                                self.settings_content(ui);
                                if tab == Some(Tab::Summary) {
                                    self.settings_summary(ui);
                                }
                            });
                    });
                // Question avant de fermer (`QueryChanges`).
                if self.settings_ask {
                    match ask_save(&ctx) {
                        Some(Some(true)) => choice = Choice::Ok,
                        Some(Some(false)) => choice = Choice::Cancel,
                        Some(None) => self.settings_ask = false,
                        None => {}
                    }
                }
            });
        if !open && choice == Choice::None && !self.settings_ask {
            if self.settings.as_ref().is_some_and(SettingsState::dirty) {
                self.settings_ask = true;
            } else {
                choice = Choice::Cancel;
            }
        }
        match choice {
            Choice::None => {}
            Choice::Apply => self.apply_settings(),
            Choice::Ok => {
                self.settings_ask = false;
                // Rien d'enregistrable (OBS ouvert, valeur à corriger) : la
                // fenêtre reste ouverte et dit pourquoi.
                if self.settings_blocked().is_none() {
                    if self.settings.as_ref().is_some_and(SettingsState::dirty) {
                        self.apply_settings();
                    }
                    if self.settings.as_ref().is_none_or(|s| s.error.is_none()) {
                        self.close_settings();
                    }
                }
            }
            Choice::Cancel => {
                self.restore_theme(ctx);
                self.close_settings();
            }
        }
    }

    fn close_settings(&mut self) {
        self.settings_open = false;
        self.settings_ask = false;
        self.settings = None;
    }

    /// Thème en aperçu : retour à celui enregistré (`savedTheme`).
    fn restore_theme(&mut self, ctx: &egui::Context) {
        if let Some(s) = &self.settings
            && (s.appearance.now.theme != s.appearance.original.theme
                || s.appearance.now.accent != s.appearance.original.accent)
        {
            crate::themes::activate(ctx, &s.appearance.themes, &s.appearance.original);
        }
    }

    /// Ce qui empêche d'enregistrer des réglages modifiés.
    fn settings_blocked(&self) -> Option<String> {
        let s = self.settings.as_ref()?;
        if !s.dirty() {
            return None;
        }
        if !self.can_manage() {
            return Some(
                "OBS est ouvert : il réécrirait le profil en se fermant. Fermez-le pour appliquer.".to_owned(),
            );
        }
        if !s.video.msg.is_empty() {
            return Some(s.video.msg.to_string());
        }
        if s.output.any() { s.output.blocker(&s.stream).map(|b| b.to_string()) } else { None }
    }

    /// Boutons de la fenêtre : OK, Annuler, Appliquer (`buttonBox`).
    fn settings_buttons(&mut self, ui: &mut egui::Ui) -> Choice {
        let mut choice = Choice::None;
        let dirty = self.settings.as_ref().is_some_and(SettingsState::dirty);
        let blocked = self.settings_blocked();
        ui.horizontal(|ui| {
            let error = self.settings.as_ref().and_then(|s| s.error.clone()).or_else(|| blocked.clone());
            if let Some(e) = error {
                let w = (ui.available_width() - 330.0).max(120.0);
                ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
                    ui.add(egui::Label::new(RichText::new(e).color(WARNING())).wrap());
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = egui::vec2(96.0, 30.0);
                let ok = blocked.is_none();
                if ui.add_enabled(dirty && ok, egui::Button::new("Appliquer").min_size(size)).clicked() {
                    choice = Choice::Apply;
                }
                if ui.add(egui::Button::new("Annuler").min_size(size)).clicked() {
                    choice = Choice::Cancel;
                }
                let b = egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY()).min_size(size);
                if ui.add_enabled(ok, b).clicked() {
                    choice = Choice::Ok;
                }
            });
        });
        choice
    }

    /// Pages de la fenêtre (`listWidget`).
    fn settings_list(&mut self, ui: &mut egui::Ui) {
        let Some(s) = self.settings_state() else { return };
        for (t, name, glyph) in TABS {
            let on = s.tab == t;
            let color = if on { TITLE() } else { PARAGRAPH() };
            let text = RichText::new(format!("{glyph}   {name}")).color(color);
            let b = egui::Button::new(text)
                .fill(if on { PRIMARY() } else { egui::Color32::TRANSPARENT })
                .stroke(Stroke::NONE)
                .right_text("")
                .min_size(egui::vec2(ui.available_width(), 34.0));
            if ui.add(b).clicked() {
                s.tab = t;
            }
        }
    }

    pub(crate) fn settings_editor(&mut self, ui: &mut egui::Ui) {
        let can_write = self.can_manage();
        let obs_open = self.obs_open;
        let ctx = ui.ctx().clone();
        let Some(s) = self.settings_state() else {
            ui.label(RichText::new("Aucun profil d'OBS trouvé.").color(ICON()));
            return;
        };
        ui.horizontal(|ui| {
            for (t, name, _) in TABS {
                let on = s.tab == t;
                let b = egui::Button::new(RichText::new(name).color(if on { TITLE() } else { ICON() }))
                    .fill(if on { BORDER() } else { SECTION() })
                    .stroke(Stroke::new(1.0, if on { ACCENT() } else { BORDER() }));
                if ui.add(b).clicked() {
                    s.tab = t;
                }
            }
        });
        ui.add_space(12.0);
        self.settings_content(ui);
        let Some(s) = self.settings.as_mut().filter(|s| s.tab != Tab::Summary) else { return };
        let dirty = s.dirty();
        if let Some(e) = &s.error {
            ui.label(RichText::new(e).color(WARNING()));
        }
        // `QueryAllowedToClose` : encodeur, format ou pistes manquants.
        let blocker = if s.output.any() { s.output.blocker(&s.stream) } else { None };
        if let Some(b) = blocker {
            ui.label(RichText::new(b).color(WARNING()));
        }
        let mut apply = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            let ok = dirty && can_write && s.video.msg.is_empty() && blocker.is_none();
            if ui.add_enabled(ok, egui::Button::new(RichText::new("Appliquer").color(TITLE())).fill(ACCENT())).clicked()
            {
                apply = true;
            }
            if ui
                .add_enabled(dirty, egui::Button::new(RichText::new("Annuler").color(TITLE())).fill(BORDER()))
                .clicked()
            {
                cancel = true;
            }
            if dirty && obs_open {
                ui.label(
                    RichText::new("OBS est ouvert : il réécrirait le profil en se fermant. Fermez-le pour appliquer.")
                        .color(WARNING()),
                );
            }
        });
        if cancel {
            let tab = s.tab;
            self.restore_theme(&ctx);
            self.settings = self.load_settings(tab).ok();
        }
        if apply {
            self.apply_settings();
        }
    }

    /// Contenu de la page choisie.
    fn settings_content(&mut self, ui: &mut egui::Ui) {
        let can_write = self.can_manage();
        let ctx = ui.ctx().clone();
        let hk = self.hotkeys.clone();
        let Some(s) = self.settings_state() else {
            ui.label(RichText::new("Aucun profil d'OBS trouvé.").color(ICON()));
            return;
        };
        // Questions d'OBS quand le service change (encodeur, résolution).
        s.checks.step(&ctx, &mut s.stream, &mut s.output, &mut s.video);
        // Compte déconnecté : appliqué tout de suite, comme `Auth::Save`
        // sans compte.
        if std::mem::take(&mut s.stream.disconnected)
            && can_write
            && let Ok(mut c) = Config::open(&s.path, OpenType::Existing)
            && c.remove_value("Auth", "Type")
            && let Err(e) = c.save_safe("tmp", None)
        {
            s.error = Some(format!("{e:?}"));
        }
        match s.tab {
            Tab::Summary => {}
            Tab::General => {
                let rb = s.output.replay_buffer_on();
                crate::settings_general::general_page(ui, &mut s.general, rb);
            }
            Tab::Stream => crate::settings_stream::stream_page(ui, &mut s.stream),
            Tab::Output => crate::settings_output::output_page(ui, &mut s.output, &s.stream),
            Tab::Appearance => {
                crate::settings_appearance::appearance_page(ui, &mut s.appearance);
                // Thème choisi : l'interface le prend aussitôt, avec la
                // taille et la densité enregistrées (`SetTheme`).
                if std::mem::take(&mut s.appearance.preview) {
                    let a = crate::themes::Appearance {
                        theme: s.appearance.now.theme.clone(),
                        accent: s.appearance.now.accent.clone(),
                        ..s.appearance.original.clone()
                    };
                    crate::themes::activate(&ctx, &s.appearance.themes, &a);
                }
            }
            Tab::Video => video_page(ui, &mut s.video),
            Tab::Advanced => {
                let (protocol, kbps, mkv) = (s.stream.protocol(), s.output.delay_kbps(), s.output.remux_mkv());
                crate::settings_advanced::advanced_page(ui, &mut s.advanced, &protocol, kbps, mkv);
            }
            Tab::Audio => {
                audio_page(ui, &mut s.audio, &mut s.advanced);
                audio_modal(&ctx, &mut s.audio);
            }
            Tab::Hotkeys => group(ui, "", |ui| hotkeys_page(ui, &mut s.hotkeys, &hk)),
            Tab::Accessibility => crate::a11y::a11y_page(ui, &mut s.a11y),
        }
    }
}

/// « Valider les modifications » (`QueryChanges`) : `Some(None)` pour rester.
fn ask_save(ctx: &egui::Context) -> Option<Option<bool>> {
    let mut answer = None;
    crate::fenetre::Modal::new(egui::Id::unique("parametres-question")).show(ctx, |ui| {
        ui.set_width(400.0);
        crate::fenetre::heading(ui, "Valider les modifications", 15.0);
        ui.add_space(6.0);
        ui.label("Vous avez des modifications non enregistrées. Voulez-vous les enregistrer ?");
        ui.add_space(14.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::fenetre::cancel(ui, "Annuler") {
                answer = Some(None);
            }
            if ui.button("Non").clicked() {
                answer = Some(Some(false));
            }
            let yes = egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY());
            if ui.add(yes).clicked() {
                answer = Some(Some(true));
            }
        });
    });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texte_de_resolution_comme_obs() {
        assert_eq!(convert_res_text("1920x1080"), Some((1920, 1080)));
        assert_eq!(convert_res_text(" 1280 X 720 "), Some((1280, 720)));
        assert_eq!(convert_res_text("1920x1080x"), None);
        assert_eq!(convert_res_text("19.2x1080"), None);
        assert_eq!(convert_res_text("31x1080"), None);
        assert_eq!(convert_res_text("16385x1080"), None);
        assert_eq!(convert_res_text("1920×1080"), None);
        assert_eq!(convert_res_text("99999999999x1080"), None);
        assert_eq!(aspect_ratio(1920, 1080), (16, 9));
        assert_eq!(aspect_ratio(1440, 900), (16, 10));
        assert_eq!(aspect_ratio(2560, 1080), (64, 27));
    }

    fn form(ini: &str) -> VideoForm {
        let dir = std::env::temp_dir().join(format!("obs-rs-video-{}", ini.len()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("basic.ini");
        std::fs::write(&p, ini).unwrap();
        let c = Config::open(&p, OpenType::Existing).unwrap();
        VideoForm::load(&c, &[(2560, 1440)], (2560, 1440))
    }

    #[test]
    fn reductions_et_sortie_la_plus_proche() {
        let mut f = form("[Video]\nBaseCX=1920\nBaseCY=1080\nOutputCX=1280\nOutputCY=720\n");
        assert_eq!(f.base_list, vec!["2560x1440", "1920x1080", "1280x720"]);
        assert_eq!(f.output_list[0], "1920x1080");
        assert_eq!(f.output_list[1], "1536x864");
        assert_eq!(f.output_list[2], "1440x810");
        assert_eq!(f.output_text, "1280x720");
        assert!(f.scale_enabled);
        assert_eq!(f.scale, "bicubic");
        assert_eq!(f.changed, Changed::default());
        // Base 2560x1440 : même format, la sortie choisie reste 1280x720.
        f.base_text = "2560x1440".into();
        f.base_edited();
        assert_eq!(f.output_text, "1280x720");
        assert!(f.changed.base && f.changed.scale && !f.changed.output);
        // Base 4:3 : la réduction la plus proche en pixels de 1280x720.
        f.base_text = "1024x768".into();
        f.base_edited();
        assert!(f.changed.output);
        assert!(f.output_list.contains(&f.output_text));
        // Sortie égale à la base : filtre indisponible.
        f.output_text = "1024x768".into();
        f.output_edited();
        assert!(!f.scale_enabled);
        // Texte invalide : message d'OBS, rien de marqué en plus.
        f.base_text = "abc".into();
        f.base_edited();
        assert_eq!(f.msg, INVALID_RES);
    }

    #[test]
    fn fps_et_enregistrement_des_seules_valeurs_touchees() {
        let mut f = form("[Video]\nFPSType=7\nFPSCommon=33\n");
        assert_eq!(f.fps_type, 0);
        assert_eq!(f.fps_common, "29.97");
        assert_eq!(f.base_text, "2560x1440");
        // Sortie par défaut : pas plus de pixels que 1280x720.
        assert_eq!(f.output_text, "1280x720");
        f.fps_type = 1;
        f.changed.fps_type = true;
        f.fps_int = 60;
        f.changed.fps_int = true;
        let dir = std::env::temp_dir().join("obs-rs-video-save");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("basic.ini");
        std::fs::write(&p, "[Video]\nFPSType=7\n[Twitch]\nToken=x\n").unwrap();
        let mut c = Config::open(&p, OpenType::Existing).unwrap();
        f.save(&mut c);
        c.save_safe("tmp", None).unwrap();
        let c = Config::open(&p, OpenType::Existing).unwrap();
        assert_eq!(c.get_uint("Video", "FPSType"), 1);
        assert_eq!(c.get_int("Video", "FPSInt"), 60);
        assert!(!c.has_user_value("Video", "BaseCX"));
        assert!(!c.has_user_value("Video", "ScaleType"));
        assert!(c.has_user_value("Twitch", "Token"));
    }
}
