//! Rendu des scènes par le moteur vidéo (`obs-video`) : l'arbre de dessin
//! est construit comme `scene_video_render` (éléments visibles dans
//! l'ordre, `render_item` avec ou sans texture intermédiaire), puis rendu
//! sur le GPU de l'interface et affiché dans l'aperçu.

use crate::model::Loaded;
use eframe::egui;
use obs_data::Data;
use obs_scene::{Affine2, BlendMethod, BlendType, Canvas, ScaleFilter, Scene, SceneItem, Source};
use obs_video::{Blend, Engine, Layer, Node, TexId, Texture, Transition, TransitionFx};
use std::collections::HashMap;

#[path = "video_filters.rs"]
mod filters;
#[path = "video_move.rs"]
mod moves;

/// Traitement de l'alpha d'une image (`gs_image_alpha_mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alpha {
    /// `GS_IMAGE_ALPHA_PREMULTIPLY`
    Premultiply,
    /// `GS_IMAGE_ALPHA_PREMULTIPLY_SRGB` (« alpha linéaire »).
    PremultiplySrgb,
    /// `GS_IMAGE_ALPHA_STRAIGHT` (masques).
    Straight,
}

/// Une cible : sa texture et son identifiant dans egui.
struct Target {
    tex: Texture,
    egui: Option<egui::TextureId>,
    /// Rendu OpenGL de l'interface : copie relue chaque image.
    handle: Option<egui::TextureHandle>,
    /// Image d'interface du dernier rendu : une vue montrée deux fois dans
    /// la même image (aperçu et projecteur…) n'est rendue qu'une fois.
    frame: u64,
}

/// Image décodée d'une source image (`struct image_source`).
struct Img {
    id: TexId,
    size: (u32, u32),
    /// Fichier et `linear_alpha` au chargement : relue s'ils changent.
    path: String,
    alpha: Alpha,
    /// `unload` : libérée quand la source n'est plus affichée.
    unload: bool,
    /// Date du fichier, relue chaque seconde (`image_source_tick`).
    modified: Option<std::time::SystemTime>,
    checked: std::time::Instant,
    /// Dernière image d'interface où la source était affichée.
    seen: u64,
    anim: Option<Anim>,
}

/// GIF animé (`gs_image_file_ex` avec `is_animated_gif`).
pub(crate) struct Anim {
    /// Images complètes, prémultipliées.
    frames: Vec<Vec<u8>>,
    /// `get_time` de chaque image, en nanosecondes.
    delays: Vec<u64>,
    /// `gif_info->loop_max` (0 : sans fin).
    loop_max: u32,
    pub(crate) cur_frame: usize,
    cur_time: u64,
    pub(crate) cur_loop: u32,
    /// `last_time` : instant du dernier tick.
    last: Option<std::time::Instant>,
}

impl Anim {
    /// `calculate_new_frame`
    fn calculate_new_frame(&mut self, elapsed: u64, loops: u32) -> usize {
        let mut new_frame = self.cur_frame;
        self.cur_time += elapsed;
        loop {
            let t = self.delays[new_frame];
            if self.cur_time <= t {
                break;
            }
            self.cur_time -= t;
            new_frame += 1;
            if new_frame == self.frames.len() {
                if loops == 0 || {
                    self.cur_loop += 1;
                    self.cur_loop < loops
                } {
                    new_frame = 0;
                } else if self.cur_loop == loops {
                    new_frame -= 1;
                    break;
                }
            }
        }
        new_frame
    }

    /// Pixels de l'image affichée.
    pub(crate) fn current(&self) -> &[u8] {
        &self.frames[self.cur_frame]
    }

    /// `gs_image_file_ex_tick` : vrai quand l'image affichée change.
    pub(crate) fn tick(&mut self, elapsed: u64) -> bool {
        let loops = if self.loop_max >= 0xFFFF { 0 } else { self.loop_max };
        if loops == 0 || self.cur_loop < loops {
            let new_frame = self.calculate_new_frame(elapsed, loops);
            if new_frame != self.cur_frame {
                self.cur_frame = new_frame;
                return true;
            }
        }
        false
    }

    /// `restart_gif`
    fn restart(&mut self) {
        self.cur_frame = 0;
        self.cur_loop = 0;
        self.cur_time = 0;
    }
}

/// `loop_max` de libnsgif : 1 sans extension NETSCAPE2.0 / ANIMEXTS1.0,
/// sinon la valeur lue (+1 quand elle n'est pas nulle).
fn gif_loop_max(d: &[u8]) -> u32 {
    let mut loop_max = 1;
    if d.len() < 13 {
        return loop_max;
    }
    let mut p = 13;
    if d[10] & 0x80 != 0 {
        p += 3 * (2usize << (d[10] & 7));
    }
    // Saute une suite de sous-blocs ; rend la position après le bloc nul.
    let skip_sub_blocks = |mut p: usize| -> Option<usize> {
        loop {
            let n = *d.get(p)? as usize;
            p += 1 + n;
            if n == 0 {
                return Some(p);
            }
        }
    };
    while let Some(&b) = d.get(p) {
        match b {
            0x21 => {
                let data = &d[p + 1..];
                if data.len() >= 17
                    && data[0] == 0xFF
                    && data[1] == 0x0B
                    && (&data[2..13] == b"NETSCAPE2.0" || &data[2..13] == b"ANIMEXTS1.0")
                    && data[13] == 0x03
                    && data[14] == 0x01
                {
                    loop_max = u32::from(data[15]) | (u32::from(data[16]) << 8);
                    if loop_max > 0 {
                        loop_max += 1;
                    }
                }
                match skip_sub_blocks(p + 2) {
                    Some(n) => p = n,
                    None => break,
                }
            }
            0x2C => {
                let Some(flags) = d.get(p + 9) else { break };
                p += 10;
                if flags & 0x80 != 0 {
                    p += 3 * (2usize << (flags & 7));
                }
                // Taille minimale du code LZW, puis les données.
                match skip_sub_blocks(p + 1) {
                    Some(n) => p = n,
                    None => break,
                }
            }
            _ => break,
        }
    }
    loop_max
}

/// `gs_premultiply_xyza_loop` (`linear_alpha` désactivé),
/// `gs_premultiply_xyza_srgb_loop`, ou rien (alpha droit).
fn premultiply(rgba: &mut [u8], alpha: Alpha) {
    match alpha {
        Alpha::PremultiplySrgb => obs_video::premultiply_srgb(rgba),
        Alpha::Premultiply => obs_video::premultiply(rgba),
        Alpha::Straight => {}
    }
}

/// `gs_image_file_ex_init` : image fixe ou GIF animé décodé en entier.
/// Taille, pixels de la première image, animation.
pub(crate) type Decoded = ((u32, u32), Vec<u8>, Option<Anim>);

pub(crate) fn decode_image(path: &str, alpha: Alpha) -> Option<Decoded> {
    use image::AnimationDecoder;
    let gif =
        std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    if gif {
        let data = std::fs::read(path).ok()?;
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&data)).ok()?;
        let frames = dec.into_frames().collect_frames().ok()?;
        if frames.len() > 1 {
            let size = frames[0].buffer().dimensions();
            // `Bad texture dimensions`
            if size.0 > 4096 || size.1 > 4096 {
                log::warn!("Bad texture dimensions ({}x{}) in '{path}'", size.0, size.1);
                return None;
            }
            let delays = frames
                .iter()
                .map(|f| {
                    let (n, d) = f.delay().numer_denom_ms();
                    // Délai en centièmes de seconde, 100 ms quand il est nul.
                    let cs = u64::from(n) / u64::from(d.max(1)) / 10;
                    if cs == 0 { 100_000_000 } else { cs * 10_000_000 }
                })
                .collect();
            let frames: Vec<Vec<u8>> = frames
                .into_iter()
                .map(|f| {
                    let mut px = f.into_buffer().into_raw();
                    premultiply(&mut px, alpha);
                    px
                })
                .collect();
            let first = frames[0].clone();
            let anim = Anim {
                frames,
                delays,
                loop_max: gif_loop_max(&data),
                cur_frame: 0,
                cur_time: 0,
                cur_loop: 0,
                last: None,
            };
            return Some((size, first, Some(anim)));
        }
    }
    let mut rgba = image::open(path).ok()?.to_rgba8();
    let size = rgba.dimensions();
    premultiply(&mut rgba, alpha);
    Some((size, rgba.into_raw(), None))
}

/// Texte rendu par GDI+ : réglages, image, fichier lu.
struct Text {
    params: obs_platform::text::TextParams,
    id: TexId,
    size: (u32, u32),
    /// Lecture depuis un fichier (`read_from_file`) : chemin, date, dernier
    /// contrôle (`TextSource::Tick`).
    file: Option<(String, Option<std::time::SystemTime>, std::time::Instant)>,
    file_text: String,
}

pub struct Video {
    engine: Engine,
    /// `None` : périphérique à part, images relues et envoyées à egui.
    render_state: Option<eframe::egui_wgpu::RenderState>,
    targets: HashMap<String, Target>,
    /// Cible de l'image des sorties, à la taille de sortie.
    outputs_target: Option<obs_video::Texture>,
    /// Cible de la vue de la caméra virtuelle.
    vcam_target: Option<obs_video::Texture>,
    /// Cibles des filtres « Source Record ».
    record_targets: HashMap<String, obs_video::Texture>,
    /// Cible des sorties d'un canevas de plus (vertical).
    canvas_target: Option<obs_video::Texture>,
    /// Vidéo multipiste : une cible par qualité.
    track_targets: Vec<Option<obs_video::Texture>>,
    /// Images par chemin (`None` : illisible).
    images: HashMap<String, Option<Img>>,
    /// Textes par source.
    texts: HashMap<String, Text>,
    next_id: TexId,
    /// Numéro de l'image d'interface en cours (`begin_frame`).
    frame: u64,
    /// Un élément réservé à une sortie a été rencontré pendant le rendu
    /// d'une sortie (enregistrement sélectif).
    selective_seen: bool,
    /// Dernière image du programme rendue pour une sortie : (image
    /// d'interface, taille, mise à l'échelle, conversion, relecture), reprise
    /// par les autres sorties de la même image (stream et enregistrement
    /// rendus une fois, comme `render_output_texture` d'OBS).
    out_share: Option<OutShare>,
    /// Images de luma chargées, par nom de fichier.
    lumas: HashMap<String, TexId>,
    /// Ce que montre le programme (`transition_sources[0]`) ; `None` tant
    /// que rien n'y est passé.
    program: Option<Option<ProgSrc>>,
    /// Transition de scène en cours : B et la transition.
    program_next: Option<(Option<ProgSrc>, Running)>,
    /// Visibilité de chaque élément (uuid de la scène, id) à l'image
    /// précédente : un changement lance sa transition.
    item_vis: HashMap<(String, i64), bool>,
    /// Transitions d'affichage (`true`) ou de masquage en cours.
    item_trans: HashMap<(String, i64), (bool, Running)>,
    /// Scènes A et B de l'aperçu des transitions, pour un canevas.
    preview: Option<Loaded>,
    /// Diaporamas, par source.
    slides: HashMap<String, crate::slideshow::SlideShow>,
    /// Sources « Source Clone », par source.
    clones: HashMap<String, crate::source_clone::CloneState>,
    /// Sources « Contour », « Lueur » et « Ombre ».
    stroke_glow: HashMap<String, StrokeGlow>,
    /// Sources « Gradient » : texture dessinée pour leurs réglages.
    gradients: HashMap<String, Gradient>,
    /// Sources rendues pour connaître leur taille (garde contre une boucle).
    probing: Vec<String>,
    /// Sources média, par source.
    media: HashMap<String, MediaSlot>,
    /// Sources « Replay Source » : lecture, et la texture de l'image
    /// montrée avec l'image qu'elle porte.
    pub(crate) replays: HashMap<String, crate::replay_source::Player>,
    replay_tex: HashMap<String, (TexId, crate::replay_source::Img)>,
    /// Captures d'écran, par uuid.
    screens: HashMap<String, ScreenSlot>,
    /// Captures de fenêtre, par source.
    windows: HashMap<String, WindowSlot>,
    /// Captures de jeu, par source.
    games: HashMap<String, GameSlot>,
    /// Périphériques de capture vidéo, par source.
    dshow: HashMap<String, crate::dshow_source::Slot>,
    /// Sources navigateur, par source.
    browsers: HashMap<String, BrowserSlot>,
    /// Stingers : transitions de la collection (`t\0<nom>`), des éléments
    /// (`i\0<scène>\0<id>\0<affichage>`) et de l'aperçu des propriétés
    /// (`p\0<clé>`).
    stingers: HashMap<String, crate::stinger::Stinger>,
    /// Textures des vidéos des stingers et de leurs caches, par uuid.
    stinger_tex: HashMap<String, (TexId, u64)>,
    /// Canaux de sortie du profil (voie du son des stingers).
    audio_channels: usize,
    /// Signaux média des diaporamas pas encore relayés.
    slide_events: Vec<(String, crate::media::MediaEvent)>,
    /// États des filtres vidéo, par uuid de filtre.
    filter_states: HashMap<String, filters::FilterState>,
    /// Transitions « User-defined shader », par réglages.
    shader_transitions: HashMap<u64, filters::ShaderTransition>,
    /// Transitions Move en cours, par clé de lancement.
    move_plans: HashMap<String, moves::MovePlan>,
    /// Filtres de Move que les transitions Move lancées ont déclenchés.
    move_events: Vec<crate::move_filter::Event>,
    /// Sortie en cours de rendu (enregistrement sélectif) ; `None` pour
    /// l'aperçu, les projecteurs et la caméra virtuelle, qui montrent tout.
    render_for: Option<crate::selective::Output>,
    /// Fréquence d'images du profil (`fps_num`, `fps_den`).
    pub fps: (u32, u32),
    /// Blanc SDR du profil, en nits (`obs_get_video_sdr_white_level`).
    pub sdr_white: f32,
    /// Crête HDR nominale du profil (`obs_get_video_hdr_nominal_peak_level`).
    pub hdr_peak: f32,
    /// Taille de chaque source rendue, filtres compris
    /// (`obs_source_get_width`).
    sizes: HashMap<String, (u32, u32)>,
    /// Sources écrites en Lua : taille et dessins de `video_render` pour
    /// l'image en cours, par source.
    pub script_frames: HashMap<String, ((u32, u32), Vec<Node>)>,
    /// Filtres écrits en Lua : taille et dessins de `video_render`, où la
    /// texture `FILTER_INPUT` est leur cible.
    pub script_filter_frames: HashMap<String, ((u32, u32), Vec<Node>)>,
    /// Taille de la cible de chaque filtre de script à la dernière image.
    pub filter_inputs: HashMap<String, (u32, u32)>,
    /// Sources que chaque rendu de script dessine
    /// (`obs_source_video_render`), par rang.
    pub script_refs: HashMap<String, Vec<String>>,
    /// Taille de sortie de chaque filtre vidéo à la dernière image.
    filter_outputs: HashMap<String, (u32, u32)>,
    /// Taille propre de chaque source rendue, sans ses filtres.
    base_sizes: HashMap<String, (u32, u32)>,
    /// Textures créées par les scripts (`gs_image_file_ex_init_texture`).
    script_tex: std::collections::HashSet<TexId>,
    /// Canaux des keyers de Downstream Keyer (vue, canal), dans l'ordre.
    keyers: Vec<((String, i64), crate::downstream_keyer::Slot)>,
    /// Stingers choisis par les keyers : clé, nom, réglages.
    keyer_stingers: Vec<(String, String, Data)>,
    /// Dernière taille de chaque « Output Source » (`context->width`).
    out_sizes: HashMap<String, (u32, u32)>,
    /// « Output Source » en cours de rendu (récursion).
    out_rendering: Vec<String>,
}

/// `RESET_INTERVAL_SEC` : délai entre deux essais de duplication.
const RESET_INTERVAL_SEC: f32 = 3.0;

/// Textures des canevas rendus pour la vidéo multipiste.
const TRACK_BASE: obs_video::TexId = u64::MAX - 0x100;

/// Qualité due de la vidéo multipiste : canevas, taille, mise à l'échelle.
pub type TrackWant = Option<(usize, (u32, u32), i64)>;

/// Relecture du programme partagée : image d'interface, taille, mise à
/// l'échelle, conversion, relecture.
type OutShare = (u64, (u32, u32), i64, Option<Yuv>, obs_video::Readback);

/// Lignes Y, U, V de la conversion en NV12 d'une sortie (`color_vec0..2`).
pub type Rows = [[f32; 4]; 3];

/// Conversion en NV12 d'une sortie : ses lignes, et si l'image reste sur
/// le GPU (encodeur qui la copie sur place) ou est relue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Yuv {
    pub rows: Rows,
    pub gpu: bool,
}

/// Image de `base` mise à la taille d'une sortie.
fn scaled(nodes: Vec<Node>, base: (u32, u32), out: (u32, u32), scale_type: i64) -> Vec<Node> {
    if out == base {
        return nodes;
    }
    vec![Node::Filter(Box::new(obs_video::Filter {
        xf: Affine2::IDENTITY,
        width: out.0,
        height: out.1,
        in_width: base.0,
        in_height: base.1,
        input: nodes,
        fx: obs_video::FilterFx::Scale { kind: output_scale_kind(scale_type, base, out), undistort: None },
        srgb: true,
        premultiplied: true,
        hdr_in: false,
        tonemap: false,
    }))]
}

/// Cible GPU d'une sortie : chacune a la sienne, relue à part.
#[derive(Clone, Copy)]
enum OutTarget {
    Outputs,
    Vcam,
    Canvas,
}

/// Une capture d'écran (`struct duplicator_capture`, méthode DXGI).
#[derive(Default)]
struct ScreenSlot {
    settings: Option<Data>,
    monitor_id: String,
    capture_cursor: bool,
    force_sdr: bool,
    dup: Option<obs_platform::screen::Duplicator>,
    /// Méthode choisie (`choose_method`) et capture WGC.
    method: Option<obs_platform::screen::Method>,
    wgc: Option<obs_platform::wgc::Wgc>,
    /// `MinUpdateInterval` de WGC (la moitié d'une image du profil).
    min_interval_hns: i64,
    /// Dernière image prise et son numéro.
    current: Option<(u64, std::sync::Arc<obs_platform::screen::Frame>)>,
    /// Taille de la texture (0 : rien à dessiner), position de l'écran
    /// sur le bureau, rotation.
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    rot: i32,
    reset_timeout: f32,
    showing: bool,
    last_tick: Option<std::time::Instant>,
    cursor: obs_platform::screen::CursorCapture,
    tex: Option<(TexId, u64)>,
    cursor_tex: Option<(TexId, u64)>,
    /// Dernière image d'interface où elle a été rendue.
    seen: u64,
}

impl ScreenSlot {
    /// `update_settings`
    fn update(&mut self, s: &Data) {
        use obs_platform::screen::{choose_method, wgc_supported};
        self.method = Some(choose_method(s.get_int("method"), wgc_supported()));
        self.monitor_id = s.get_string("monitor_id").to_owned();
        self.capture_cursor = s.get_bool("capture_cursor");
        self.force_sdr = s.get_bool("force_sdr");
        self.dup = None;
        self.current = None;
        self.width = 0;
        self.height = 0;
        self.x = 0;
        self.y = 0;
        self.rot = 0;
        self.reset_timeout = RESET_INTERVAL_SEC;
        self.settings = Some(s.clone());
    }

    /// `free_capture_data`
    fn free(&mut self) {
        self.wgc = None;
        self.dup = None;
        self.current = None;
        self.cursor.free();
        self.width = 0;
        self.height = 0;
        self.x = 0;
        self.y = 0;
        self.rot = 0;
        self.reset_timeout = 0.0;
    }

    /// `duplicator_capture_tick` (méthode DXGI).
    fn tick(&mut self, showing: bool, seconds: f32) {
        // Écran caché : la capture s'arrête tout à fait.
        if !showing {
            if self.showing {
                self.free();
                self.showing = false;
            }
            return;
        }
        if !self.showing {
            self.reset_timeout = RESET_INTERVAL_SEC;
        }
        if self.method == Some(obs_platform::screen::Method::Wgc) {
            self.tick_wgc(seconds);
            if !self.showing {
                self.showing = true;
            }
            return;
        }
        // DXGI : une capture WGC laissée par la méthode d'avant s'en va.
        self.wgc = None;
        if self.dup.is_none() {
            self.reset_timeout += seconds;
            if self.reset_timeout >= RESET_INTERVAL_SEC {
                self.dup = obs_platform::screen::Duplicator::open(&self.monitor_id);
                self.reset_timeout = 0.0;
            }
        }
        if let Some(d) = self.dup.clone() {
            if self.capture_cursor {
                self.cursor.capture();
            }
            if d.lost() {
                self.free();
            } else {
                let (serial, f) = d.frame();
                if let Some(f) = f {
                    self.current = Some((serial, f));
                }
                // `reset_capture_data`
                if self.width == 0 {
                    let desc = d.desc();
                    (self.width, self.height) = self.current.as_ref().map_or((0, 0), |(_, f)| (f.width, f.height));
                    (self.x, self.y, self.rot) = (desc.x, desc.y, desc.rot);
                }
            }
        }
        if !self.showing {
            self.showing = true;
        }
    }

    /// Partie WGC de `duplicator_capture_tick` : la capture ouverte toutes
    /// les 3 s tant qu'elle manque ; le curseur est celui de WGC.
    fn tick_wgc(&mut self, seconds: f32) {
        use obs_platform::wgc::{Options, Target, Wgc};
        self.dup = None;
        if self.wgc.is_none() {
            self.reset_timeout += seconds;
            if self.reset_timeout >= RESET_INTERVAL_SEC {
                let opts = Options {
                    cursor: self.capture_cursor,
                    force_sdr: self.force_sdr,
                    client_area: false,
                    min_interval_hns: self.min_interval_hns,
                };
                self.wgc = Wgc::open(&Target::Monitor(self.monitor_id.clone()), opts);
                self.reset_timeout = 0.0;
            }
        }
        // `winrt_capture_width` / `_height` : la texture écrite, 0 sinon.
        match &self.wgc {
            Some(w) => {
                let (serial, f) = w.frame();
                if let Some(f) = f {
                    (self.width, self.height) = (f.width, f.height);
                    self.current = Some((serial, f));
                }
            }
            None => {
                self.current = None;
                (self.width, self.height) = (0, 0);
            }
        }
        self.rot = 0;
    }

    /// `duplicator_capture_width` / `_height`
    fn size(&self) -> (u32, u32) {
        if self.rot % 180 == 0 { (self.width, self.height) } else { (self.height, self.width) }
    }
}

/// `WC_CHECK_TIMER`, `RESIZE_CHECK_TIME`, `CURSOR_CHECK_TIME` de
/// `window-capture.c`.
const WC_CHECK_TIMER: f32 = 1.0;
const RESIZE_CHECK_TIME: f32 = 0.2;
const CURSOR_CHECK_TIME: f32 = 0.2;

/// Une capture de fenêtre (`struct window_capture`).
#[derive(Default)]
struct WindowSlot {
    settings: Option<Data>,
    /// `title`, `class`, `executable` ; `None` pour une valeur illisible
    /// (`ms_build_window_strings` ne rend alors rien).
    info: Option<obs_platform::capture::WindowInfo>,
    method: obs_platform::wincap::Method,
    priority: i64,
    cursor: bool,
    client_area: bool,
    force_sdr: bool,
    /// Signal `hooked` émis (fenêtre accrochée).
    hooked: bool,
    /// `dc_capture` (BitBlt) : `None` une fois libérée.
    capture: Option<obs_platform::wincap::DcCapture>,
    /// Dernière image copiée par BitBlt (`texture_written`).
    dc_frame: Option<(u64, std::sync::Arc<obs_platform::screen::Frame>)>,
    previously_failed: bool,
    wgc: Option<obs_platform::wgc::Wgc>,
    wgc_frame: Option<(u64, std::sync::Arc<obs_platform::screen::Frame>)>,
    min_interval_hns: i64,
    resize_timer: f32,
    check_window_timer: f32,
    cursor_check_time: f32,
    /// `window` (0 : aucune).
    window: isize,
    last_rect: (i32, i32),
    showing: bool,
    last_tick: Option<std::time::Instant>,
    tex: Option<(TexId, u64)>,
    wgc_tex: Option<(TexId, u64)>,
    /// Dernière image d'interface où elle a été rendue.
    seen: u64,
}

impl WindowSlot {
    /// `update_settings` puis `force_reset`.
    fn update(&mut self, s: &Data) {
        use obs_platform::wincap::choose_method;
        self.info = obs_platform::capture::WindowInfo::decode(s.get_string("window"));
        let class = self.info.as_ref().map(|i| i.class.as_str());
        self.method = choose_method(s.get_int("method"), obs_platform::screen::wgc_supported(), class);
        self.priority = s.get_int("priority");
        self.cursor = s.get_bool("cursor");
        self.force_sdr = s.get_bool("force_sdr");
        self.client_area = s.get_bool("client_area");
        self.settings = Some(s.clone());
        self.force_reset();
    }

    /// `force_reset`
    fn force_reset(&mut self) {
        self.window = 0;
        self.resize_timer = RESIZE_CHECK_TIME;
        self.check_window_timer = WC_CHECK_TIMER;
        self.cursor_check_time = CURSOR_CHECK_TIME;
        self.previously_failed = false;
    }

    /// `dc_capture_free`
    fn free_dc(&mut self) {
        self.capture = None;
        self.dc_frame = None;
    }

    fn free_wgc(&mut self) {
        self.wgc = None;
        self.wgc_frame = None;
    }

    /// `wc_hide`
    fn hide(&mut self) {
        self.free_wgc();
        self.last_rect = (0, 0);
        self.hooked = false;
    }

    /// `window_normal`
    fn window_normal(&self) -> bool {
        use obs_platform::wincap::{is_iconic, is_window};
        is_window(self.window) && !is_iconic(self.window)
    }

    /// `wc_tick`
    fn tick(&mut self, showing: bool, seconds: f32) {
        use obs_platform::capture::SearchMode;
        use obs_platform::wincap::{self as wc, DcCapture, Method};
        if !showing {
            if self.showing {
                self.hide();
                self.showing = false;
            }
            return;
        }
        self.showing = true;
        let mut reset_capture = false;
        if self.window == 0 || !wc::is_window(self.window) {
            self.hooked = false;
            let Some(info) = self.info.clone() else {
                self.free_dc();
                return;
            };
            self.check_window_timer += seconds;
            if self.check_window_timer < WC_CHECK_TIMER {
                self.free_dc();
                return;
            }
            self.free_wgc();
            self.check_window_timer = 0.0;
            let found = if self.method == Method::Wgc {
                wc::find_window_top_level(SearchMode::IncludeMinimized, self.priority, &info)
            } else {
                wc::find_window(SearchMode::IncludeMinimized, self.priority, &info)
            };
            self.window = found.unwrap_or(0);
            if self.window == 0 {
                self.free_dc();
                return;
            }
            self.previously_failed = false;
            reset_capture = true;
        } else if wc::is_iconic(self.window) || !wc::is_visible(self.window) {
            // Fenêtre invisible : WGC ne s'ouvrirait pas.
            return;
        }

        self.cursor_check_time += seconds;
        if self.cursor_check_time >= CURSOR_CHECK_TIME {
            // Par processus : une application peut avoir des fenêtres
            // enfants au premier plan.
            let hidden = wc::cursor_hidden(self.window);
            if let Some(c) = &mut self.capture {
                c.cursor_hidden = hidden;
            }
            if let Some(w) = &self.wgc {
                w.show_cursor(!hidden);
            }
            self.cursor_check_time = 0.0;
        }

        match self.method {
            Method::BitBlt => {
                let rect = wc::client_size(self.window);
                if !reset_capture {
                    self.resize_timer += seconds;
                    if self.resize_timer >= RESIZE_CHECK_TIME {
                        if rect != self.last_rect {
                            reset_capture = true;
                        }
                        self.resize_timer = 0.0;
                    }
                }
                if reset_capture {
                    self.resize_timer = 0.0;
                    self.last_rect = rect;
                    self.free_dc();
                    let c = DcCapture::new(rect.0.max(0) as u32, rect.1.max(0) as u32, self.cursor);
                    if !self.hooked && c.valid {
                        self.hooked = true;
                    }
                    self.capture = Some(c);
                }
                if let Some(c) = &mut self.capture
                    && let Some((serial, f)) = c.capture(self.window)
                {
                    self.dc_frame = Some((serial, std::sync::Arc::new(f)));
                }
            }
            Method::Wgc => {
                use obs_platform::wgc::{Options, Target, Wgc};
                if self.window != 0 && self.wgc.is_none() && !self.previously_failed {
                    let opts = Options {
                        cursor: self.cursor,
                        force_sdr: self.force_sdr,
                        client_area: self.client_area,
                        min_interval_hns: self.min_interval_hns,
                    };
                    self.wgc = Wgc::open(&Target::Window(self.window), opts);
                    if self.wgc.is_none() {
                        self.previously_failed = true;
                    } else if !self.hooked {
                        self.hooked = true;
                    }
                }
                if let Some(w) = &self.wgc {
                    let (serial, f) = w.frame();
                    if let Some(f) = f {
                        self.wgc_frame = Some((serial, f));
                    }
                }
            }
            Method::Other => {}
        }
    }

    /// `wc_width` / `wc_height`
    fn size(&self) -> (u32, u32) {
        if !self.window_normal() {
            return (0, 0);
        }
        match self.method {
            obs_platform::wincap::Method::Wgc => match (&self.wgc, &self.wgc_frame) {
                (Some(_), Some((_, f))) => (f.width, f.height),
                _ => (0, 0),
            },
            _ => self.capture.as_ref().map_or((0, 0), |c| (c.width, c.height)),
        }
    }
}

/// Réglages d'une capture de jeu (`get_config`).
pub(crate) fn game_config(s: &Data) -> obs_platform::gamecap::Config {
    use obs_platform::gamecap::{Config, Mode};
    let window = s.get_string("window");
    // `using_older_non_mode_format`
    let mode = if s.has_user_value("capture_any_fullscreen") && !s.has_user_value("capture_mode") {
        if s.get_bool("capture_any_fullscreen") { Mode::Any } else { Mode::Window }
    } else {
        Mode::from_setting(s.get_string("capture_mode"))
    };
    Config {
        mode,
        window: obs_platform::capture::WindowInfo::decode(window),
        window_set: !window.is_empty(),
        priority: s.get_int("priority"),
        force_shmem: s.get_bool("sli_compatibility"),
        cursor: s.get_bool("capture_cursor"),
        allow_transparency: s.get_bool("allow_transparency"),
        premultiplied_alpha: s.get_bool("premultiplied_alpha"),
        limit_framerate: s.get_bool("limit_framerate"),
        capture_overlays: s.get_bool("capture_overlays"),
        anticheat_hook: s.get_bool("anti_cheat_hook"),
        hook_rate: s.get_int("hook_rate"),
        is_10a2_2100pq: s.get_string("rgb10a2_space") == "2100pq",
    }
}

/// Une capture de jeu (`struct game_capture`) et ses textures.
struct GameSlot {
    cap: obs_platform::gamecap::GameCapture,
    settings: Option<Data>,
    last_tick: Option<std::time::Instant>,
    /// Fenêtre annoncée au son de la source (`reconfigure_audio_source`).
    audio_window: Option<isize>,
    tex: Option<(TexId, u64)>,
    cursor_tex: Option<(TexId, u64)>,
    seen: u64,
}

/// Une source navigateur (`BrowserSource`) et sa texture.
struct BrowserSlot {
    src: obs_platform::cef::BrowserSource,
    settings: Option<Data>,
    tex: Option<(TexId, u64)>,
    seen: u64,
}

/// Réglages lus par `BrowserSource::Update`.
fn browser_config(s: &Data) -> obs_platform::cef::Config {
    let is_local = s.get_bool("is_local_file");
    obs_platform::cef::Config {
        is_local,
        url: s.get_string(if is_local { "local_file" } else { "url" }).to_owned(),
        width: s.get_int("width") as i32,
        height: s.get_int("height") as i32,
        fps_custom: s.get_bool("fps_custom"),
        fps: s.get_int("fps") as i32,
        shutdown: s.get_bool("shutdown"),
        restart: s.get_bool("restart_when_active"),
        css: s.get_string("css").to_owned(),
        reroute_audio: s.get_bool("reroute_audio"),
        control_level: s.get_int("webpage_control_level") as i32,
    }
}

/// `obs-plugins/64bit` d'OBS : libcef.dll et obs-browser-page.exe.
pub(crate) fn browser_files_dir() -> Option<std::path::PathBuf> {
    let root = crate::encoder_props::obs_bin_dir()?.parent()?.parent()?.to_path_buf();
    Some(root.join("obs-plugins").join("64bit"))
}

/// `data/obs-plugins/win-capture` d'OBS (crochet, aides d'injection).
fn win_capture_files() -> obs_platform::gamecap::Files {
    let dir = crate::encoder_props::obs_bin_dir()
        .and_then(|b| b.parent()?.parent().map(|r| r.join("data").join("obs-plugins").join("win-capture")))
        .unwrap_or_default();
    obs_platform::gamecap::Files::new(&dir)
}

/// Rotation de `duplicator_capture_render` : l'image de l'écran tournée,
/// puis ramenée dans `[0, largeur] × [0, hauteur]`.
fn screen_rotation(rot: i32, w: f32, h: f32) -> Affine2 {
    match rot {
        90 => Affine2 { a: 0.0, b: 1.0, c: -1.0, d: 0.0, tx: h, ty: 0.0 },
        180 => Affine2 { a: -1.0, b: 0.0, c: 0.0, d: -1.0, tx: w, ty: h },
        270 => Affine2 { a: 0.0, b: -1.0, c: 1.0, d: 0.0, tx: 0.0, ty: w },
        _ => Affine2::IDENTITY,
    }
}

/// Une source média et sa texture (identifiant, image envoyée).
struct MediaSlot {
    src: crate::media::MediaSource,
    /// Liste de lecture d'une source VLC, lue par `src`.
    playlist: Option<crate::vlc_source::Playlist>,
    tex: Option<(TexId, u64)>,
    /// Dernière image d'interface où elle a été rendue.
    seen: u64,
}

/// Clé des images d'un diaporama : les diapositives sont des sources
/// image privées (`create_source_from_file`, `unload` faux).
fn slide_prefix(owner: &str) -> String {
    format!("{owner}\u{0}diapo\u{0}")
}

fn slide_source(owner: &str, path: &str) -> Source {
    let mut st = Data::new();
    st.set_string("file", path);
    st.set_bool("unload", false);
    let mut d = Data::new();
    d.set_string("id", "image_source");
    d.set_string("name", path);
    d.set_string("uuid", &format!("{}{path}", slide_prefix(owner)));
    d.set_obj("settings", st);
    Source::from_data(&d)
}

/// Images de `luma_wipes` d'obs-transitions, embarquées.
const LUMA_FILES: [(&str, &[u8]); 34] = [
    (
        "barndoor-botleft.png",
        include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/barndoor-botleft.png"),
    ),
    ("barndoor-h.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/barndoor-h.png")),
    (
        "barndoor-topleft.png",
        include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/barndoor-topleft.png"),
    ),
    ("barndoor-v.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/barndoor-v.png")),
    ("blinds-h.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/blinds-h.png")),
    ("box-botleft.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/box-botleft.png")),
    ("box-botright.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/box-botright.png")),
    ("box-topleft.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/box-topleft.png")),
    ("box-topright.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/box-topright.png")),
    ("burst.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/burst.png")),
    (
        "checkerboard-small.png",
        include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/checkerboard-small.png"),
    ),
    ("circles.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/circles.png")),
    ("clock.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/clock.png")),
    ("cloud.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/cloud.png")),
    ("curtain.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/curtain.png")),
    ("fan.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/fan.png")),
    ("fractal.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/fractal.png")),
    ("iris.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/iris.png")),
    ("linear-h.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/linear-h.png")),
    ("linear-topleft.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/linear-topleft.png")),
    ("linear-topright.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/linear-topright.png")),
    ("linear-v.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/linear-v.png")),
    (
        "parallel-zigzag-h.png",
        include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/parallel-zigzag-h.png"),
    ),
    (
        "parallel-zigzag-v.png",
        include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/parallel-zigzag-v.png"),
    ),
    ("sinus9.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/sinus9.png")),
    ("spiral.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/spiral.png")),
    ("square.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/square.png")),
    ("squares.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/squares.png")),
    ("stripes.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/stripes.png")),
    ("strips-h.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/strips-h.png")),
    ("strips-v.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/strips-v.png")),
    ("watercolor.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/watercolor.png")),
    ("zigzag-h.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/zigzag-h.png")),
    ("zigzag-v.png", include_bytes!("../../../../plugins/obs-transitions/data/luma_wipes/zigzag-v.png")),
];

/// Transition lancée (`obs_transition_start`) : type, réglages, début et
/// durée.
struct Running {
    id: String,
    settings: Data,
    start: std::time::Instant,
    duration: std::time::Duration,
    /// Mode manuel (barre en T) : valeur et cible (`transition_manual_val`,
    /// `transition_manual_target`), dernier tick.
    manual: Option<(f32, f32, std::time::Instant)>,
    /// Clé du stinger qui joue cette transition.
    stinger: Option<String>,
}

/// `calc_torquef` (math-extra.c)
fn calc_torquef(val1: f32, val2: f32, torque: f32, min_adjust: f32, t: f32) -> f32 {
    let mut out = val1;
    if (val1 - val2).abs() <= 1e-4 {
        return val2;
    }
    let mut dist = (val2 - val1) * torque;
    if dist > 0.0 {
        if dist < min_adjust {
            dist = min_adjust;
        }
        out += dist * t;
        if out > val2 {
            out = val2;
        }
    } else {
        if dist > -min_adjust {
            dist = -min_adjust;
        }
        out += dist * t;
        if out < val2 {
            out = val2;
        }
    }
    out
}

/// Ce que montre le programme : une scène, avec sa copie privée en mode
/// studio « Dupliquer la scène » (`obs_scene_duplicate`) et, avec
/// « Dupliquer les sources », celle de ses sources ; `None` : le noir
/// (fondu vers le noir).
#[derive(Clone)]
pub struct ProgSrc {
    pub uuid: String,
    pub dup: Option<std::rc::Rc<Dup>>,
}

pub struct Dup {
    pub scene: Scene,
    pub sources: Option<HashMap<String, Source>>,
}

impl ProgSrc {
    pub fn live(uuid: &str) -> Self {
        Self { uuid: uuid.to_owned(), dup: None }
    }

    /// Même cible : la même scène, sans copie privée (une copie est
    /// toujours nouvelle).
    fn same(a: &Option<ProgSrc>, b: &Option<ProgSrc>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => a.dup.is_none() && b.dup.is_none() && a.uuid == b.uuid,
            _ => false,
        }
    }
}

impl Running {
    fn new(id: &str, settings: &Data, ms: u32) -> Self {
        Self {
            id: id.to_owned(),
            settings: settings.clone(),
            start: std::time::Instant::now(),
            duration: std::time::Duration::from_millis(u64::from(ms)),
            manual: None,
            stinger: None,
        }
    }

    /// `calc_time`
    fn time(&self, now: std::time::Instant) -> f32 {
        if let Some((val, _, _)) = self.manual {
            return val;
        }
        if now <= self.start {
            return 0.0;
        }
        let ts = now.duration_since(self.start);
        if ts >= self.duration || self.duration.is_zero() {
            return 1.0;
        }
        (ts.as_nanos() as f64 / self.duration.as_nanos() as f64) as f32
    }
}

/// Une transition à durée fixe nulle (`cut_transition`) bascule tout de
/// suite.
pub(crate) fn instant(id: &str) -> bool {
    !matches!(
        id,
        "fade_transition"
            | "slide_transition"
            | "swipe_transition"
            | "fade_to_color_transition"
            | "wipe_transition"
            | STINGER
            | crate::shader_filter::TRANSITION_ID
            | crate::move_transition::ID
    )
}

pub(crate) const STINGER: &str = "obs_stinger_transition";

/// Clé du stinger d'une transition de la collection.
fn program_stinger_key(name: &str) -> String {
    format!("t\u{0}{name}")
}

/// Clé du stinger d'affichage ou de masquage d'un élément.
fn item_stinger_key(scene: &str, id: i64, show: bool) -> String {
    format!("i\u{0}{scene}\u{0}{id}\u{0}{}", u8::from(show))
}

/// Clé du stinger de l'aperçu des propriétés `key`.
fn preview_stinger_key(key: &str) -> String {
    format!("p\u{0}{key}")
}

/// Texture de l'image affichée d'une source média
/// (`obs_source_render_async_video`), envoyée quand elle change : alpha
/// prémultiplié en gamma (`DrawNonlinearAlpha`), ou en linéaire.
fn media_texture(
    engine: &mut Engine,
    next_id: &mut TexId,
    uuid: &str,
    src: &crate::media::MediaSource,
    slot: &mut Option<(TexId, u64)>,
) -> Option<((u32, u32), TexId)> {
    let (cur, serial) = src.frame();
    let f = cur?;
    let id = match *slot {
        Some((id, s)) if s == serial => id,
        other => {
            let id = other.map_or_else(
                || {
                    *next_id += 1;
                    *next_id - 1
                },
                |(id, _)| id,
            );
            upload_media_frame(engine, id, &f, src.linear_alpha());
            // `filter_async_video` : « Replay Filter Async » prend l'image
            // affichée.
            crate::replay_source::tap_media(uuid, &f, false);
            *slot = Some((id, serial));
            id
        }
    };
    Some(((f.width, f.height), id))
}

/// Envoi d'une image de média : alpha prémultiplié en gamma
/// (`DrawNonlinearAlpha`) ou en linéaire, sauf image opaque.
fn upload_media_frame(engine: &mut Engine, id: TexId, f: &crate::media::VideoFrame, linear_alpha: bool) {
    if f.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
        engine.upload(id, f.width, f.height, &f.rgba);
    } else {
        let mut px = f.rgba.clone();
        let how = if linear_alpha { Alpha::PremultiplySrgb } else { Alpha::Premultiply };
        premultiply(&mut px, how);
        engine.upload(id, f.width, f.height, &px);
    }
}

/// Envoi d'une image de périphérique : texture étendue convertie sur le
/// GPU, ou RGBA (alpha droit prémultiplié en linéaire).
fn upload_dshow_frame(engine: &mut Engine, id: TexId, f: &crate::dshow_source::Frame, sdr_white: f32, hdr_peak: f32) {
    if let Some(x) = &f.extended {
        engine.convert_yuv(id, &yuv_frame(f.width, f.height, x, sdr_white, hdr_peak));
    } else if f.straight_alpha && f.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255) {
        let mut px = f.rgba.clone();
        premultiply(&mut px, Alpha::PremultiplySrgb);
        engine.upload(id, f.width, f.height, &px);
    } else {
        engine.upload(id, f.width, f.height, &f.rgba);
    }
}

/// Image d'une source média dessinée à sa taille, puis par `xf`.
fn media_node(size: (u32, u32), tex: TexId, xf: Affine2, srgb: bool) -> Node {
    Node::Texture {
        xf,
        width: size.0 as f32,
        height: size.1 as f32,
        tex,
        blend: Blend::Premultiplied,
        srgb,
        point: false,
    }
}

/// Paramètres de `update_async_texrender` pour une image étendue :
/// technique de `select_conversion_technique`, matrice de l'image, niveaux
/// SDR / HDR de la vidéo (`hdr_lw` : `max_luminance`, nul pour un
/// périphérique).
fn yuv_frame<'a>(
    width: u32,
    height: u32,
    x: &'a crate::dshow_source::Extended,
    sdr_white: f32,
    hdr_peak: f32,
) -> obs_video::YuvFrame<'a> {
    use obs_platform::yuv::{Format, Transfer};
    use obs_video::{YuvKind, YuvTransfer};
    let (maximum_over_sdr_white_nits, hlg_exponent) = obs_platform::yuv::hdr_levels(x.trc, sdr_white, hdr_peak);
    obs_video::YuvFrame {
        width,
        height,
        luma: &x.planes.luma,
        chroma: &x.planes.chroma,
        chroma_width: x.planes.chroma_width,
        chroma_height: x.planes.chroma_height,
        depth: match x.planes.depth {
            obs_platform::yuv::Depth::Eight => obs_video::YuvDepth::Eight,
            obs_platform::yuv::Depth::P010 => obs_video::YuvDepth::P010,
            obs_platform::yuv::Depth::I010 => obs_video::YuvDepth::I010,
        },
        kind: match x.format {
            Format::Y800 if x.full_range => YuvKind::Y800Full,
            Format::Y800 => YuvKind::Y800Limited,
            _ => YuvKind::Yuv,
        },
        transfer: match x.transfer {
            Transfer::None => YuvTransfer::None,
            Transfer::Srgb => YuvTransfer::Srgb,
            Transfer::Pq => YuvTransfer::Pq,
            Transfer::Hlg => YuvTransfer::Hlg,
        },
        matrix: x.params.matrix,
        range_min: x.params.range_min,
        range_max: x.params.range_max,
        flip: x.flip,
        maximum_over_sdr_white_nits,
        hlg_exponent,
        hdr_lw: 0.0,
        hdr_lmax: hdr_peak,
    }
}

/// `mix_a` / `mix_b` des transitions d'obs-transitions (sans le stinger).
fn audio_mix(id: &str, settings: &Data, t: f32) -> (f32, f32) {
    match id {
        "slide_transition" | "swipe_transition" => {
            let c = obs_video::cubic_ease_in_out(t);
            (1.0 - c, c)
        }
        crate::move_transition::ID => crate::move_transition::audio_mix(t),
        "fade_to_color_transition" => {
            let mut s = settings.clone();
            crate::props_transitions::defaults(id, &mut s);
            let sp = s.get_int("switch_point") as f32 / 100.0;
            let lerp = |a: f32, b: f32, x: f32| a + (b - a) * x;
            (lerp(1.0 - t, 0.0, obs_video::smoothstep(0.0, sp, t)), lerp(0.0, t, obs_video::smoothstep(sp, 1.0, t)))
        }
        _ => (1.0 - t, t),
    }
}

const PREVIEW_A: &str = "\u{0}apercu-a";
const PREVIEW_B: &str = "\u{0}apercu-b";

/// Scènes privées `sourceA` et `sourceB` de l'aperçu des transitions
/// (`CreateTransitionScene`, `CreateLabel`) : couleurs 0xFFB26F52 et
/// 0xFF6FB252, lettre « A » ou « B » en Arial gras de min(hauteur, 300),
/// cadrée « à l'intérieur » de toute la scène.
fn preview_scenes(base: Canvas) -> Loaded {
    use serde_json::json;
    let (w, h) = (base.width, base.height);
    let mut sources = Vec::new();
    for (uuid, letter, color) in [(PREVIEW_A, "A", 0xFFB2_6F52u32), (PREVIEW_B, "B", 0xFF6F_B252)] {
        let bg = format!("{uuid}-fond");
        let label = format!("{uuid}-lettre");
        sources.push(json!({
            "name": format!("source{letter}"), "uuid": uuid, "id": "scene", "versioned_id": "scene",
            "settings": {"id_counter": 2, "custom_size": false, "items": [
                {"name": "background", "source_uuid": bg, "id": 1, "visible": true, "locked": false},
                {"name": "label", "source_uuid": label, "id": 2, "visible": true, "locked": false,
                 "align": 5, "bounds_type": 2, "bounds_align": 0, "bounds": {"x": w, "y": h}}]}
        }));
        sources.push(json!({
            "name": "background", "uuid": bg, "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {"width": w, "height": h, "color": color}
        }));
        sources.push(json!({
            "name": "label", "uuid": label, "id": "text_gdiplus", "versioned_id": "text_gdiplus_v3",
            "settings": {"text": format!(" {letter} "), "outline": false,
                         "font": {"face": "Arial", "flags": 1, "size": h.min(300)}}
        }));
    }
    let c = json!({"name": "apercu", "sources": sources});
    let data = obs_data::Data::from_json(&c.to_string()).unwrap_or_default();
    Loaded::from_collection(&obs_scene::SceneCollection::from_data(data), base)
}

/// Contenu d'une source : taille et dessins, en pixels de la source.
type Content = ((u32, u32), Vec<Node>);

/// `vec4_from_rgba_srgb` de la couleur d'une source couleur.
fn color_of(src: &Source) -> ((u32, u32), u32) {
    let s = &src.settings;
    // Valeurs par défaut de chaque version (`color-source.c`).
    let (dc, dw, dh) = match src.versioned_id.as_str() {
        "color_source" => (0xFFFF_FFFFu32, 400, 400),
        "color_source_v2" => (0xFFFF_FFFF, 1920, 1080),
        _ => (0xFFD1_D1D1, 1920, 1080),
    };
    let get = |k: &str, d: i64| if s.has_user_value(k) { s.get_int(k) } else { d };
    let size = (get("width", dw as i64).max(0) as u32, get("height", dh as i64).max(0) as u32);
    (size, get("color", dc as i64) as u32)
}

/// Son du programme (`obs_transition_audio_render`) : scène A (`None` :
/// le noir) et, pendant une transition, scène B avec les coefficients
/// `mix_a` et `mix_b` du moment.
pub struct ProgramAudio {
    pub a: Option<String>,
    pub b: Option<(Option<String>, f32, f32)>,
    /// Scènes des canaux des keyers et leurs coefficients.
    pub keyers: Vec<(Option<String>, f32)>,
}

/// Ce que montre la caméra virtuelle (source de `virtualCamView`).
pub enum ViewSrc {
    Program,
    /// Scène par uuid (aperçu ou scène choisie).
    Scene(String),
    /// Source seule par uuid.
    Source(String),
    Empty,
}

/// Source « Gradient » : sa texture et les réglages qu'elle montre.
struct Gradient {
    /// Réglages dessinés (JSON) : redessinée quand ils changent.
    key: String,
    tex: TexId,
    size: (u32, u32),
    seen: u64,
}

/// Une source de la collection par son identifiant : entrée, scène ou
/// canal audio global.
/// Source « Contour », « Lueur » ou « Ombre » entre deux images.
#[derive(Default)]
struct StrokeGlow {
    /// Textures de ses passes.
    ids: Vec<TexId>,
    rendering: bool,
    /// Dernière image où elle a été rendue, et ce qu'elle y dessine.
    seen: u64,
    done: Option<Content>,
}

fn any_source<'a>(l: &'a Loaded, uuid: &str) -> Option<&'a Source> {
    l.source(uuid)
        .or_else(|| l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == uuid))
        .or_else(|| l.scenes.iter().map(|(s, _)| s).find(|s| s.uuid == uuid))
}

/// Les dessins composés avec `m` (pixels locaux → cible).
fn transformed(nodes: Vec<Node>, m: &Affine2) -> Vec<Node> {
    nodes
        .into_iter()
        .map(|n| match n {
            Node::Solid { xf, width, height, color, blend, srgb } => {
                Node::Solid { xf: xf.then(m), width, height, color, blend, srgb }
            }
            Node::Texture { xf, width, height, tex, blend, srgb, point } => {
                Node::Texture { xf: xf.then(m), width, height, tex, blend, srgb, point }
            }
            Node::Opaque { xf, width, height, tex, multiplier, tonemap, opaque } => {
                Node::Opaque { xf: xf.then(m), width, height, tex, multiplier, tonemap, opaque }
            }
            Node::Layer(mut l) => {
                l.xf = l.xf.then(m);
                Node::Layer(l)
            }
            Node::Transition(mut t) => {
                t.xf = t.xf.then(m);
                Node::Transition(t)
            }
            Node::Filter(mut f) => {
                f.xf = f.xf.then(m);
                Node::Filter(f)
            }
            Node::Effect(mut e) => {
                e.xf = e.xf.then(m);
                Node::Effect(e)
            }
        })
        .collect()
}

/// `item_texture_enabled`
fn needs_texture(item: &SceneItem, bounds_crop: bool, nested_scene: bool) -> bool {
    !item.crop.is_empty()
        || bounds_crop
        || item.scale_filter != ScaleFilter::Disable
        || item.blend_method == BlendMethod::SrgbOff
        || item.blend_type != BlendType::Normal
        || nested_scene
}

impl Video {
    /// Sur le GPU de l'interface quand elle tourne avec wgpu, sinon sur un
    /// périphérique à part.
    /// Les images passent à egui par des textures partagées (interface en
    /// wgpu), sans relecture.
    #[cfg(test)]
    pub fn shares_textures(&self) -> bool {
        self.render_state.is_some()
    }

    pub fn new(render_state: Option<eframe::egui_wgpu::RenderState>) -> Option<Self> {
        let engine = match &render_state {
            Some(rs) => {
                let info = rs.adapter.get_info();
                log::info!("Renderer: {:?} on {} ({:?})", info.backend, info.name, info.device_type);
                Engine::new(rs.device.clone(), rs.queue.clone())
            }
            None => Engine::headless()?,
        };
        Some(Self {
            engine,
            render_state,
            targets: HashMap::new(),
            outputs_target: None,
            vcam_target: None,
            record_targets: HashMap::new(),
            canvas_target: None,
            track_targets: Vec::new(),
            images: HashMap::new(),
            texts: HashMap::new(),
            next_id: 1,
            selective_seen: false,
            out_share: None,
            frame: 1,
            lumas: HashMap::new(),
            program: None,
            program_next: None,
            item_vis: HashMap::new(),
            item_trans: HashMap::new(),
            preview: None,
            slides: HashMap::new(),
            clones: HashMap::new(),
            stroke_glow: HashMap::new(),
            gradients: HashMap::new(),
            probing: Vec::new(),
            media: HashMap::new(),
            replays: HashMap::new(),
            replay_tex: HashMap::new(),
            screens: HashMap::new(),
            windows: HashMap::new(),
            games: HashMap::new(),
            dshow: HashMap::new(),
            browsers: HashMap::new(),
            stingers: HashMap::new(),
            stinger_tex: HashMap::new(),
            audio_channels: 2,
            slide_events: Vec::new(),
            filter_states: HashMap::new(),
            shader_transitions: HashMap::new(),
            move_plans: HashMap::new(),
            move_events: Vec::new(),
            render_for: None,
            fps: (30, 1),
            sdr_white: 300.0,
            hdr_peak: 1000.0,
            sizes: HashMap::new(),
            script_frames: HashMap::new(),
            script_filter_frames: HashMap::new(),
            filter_inputs: HashMap::new(),
            script_refs: HashMap::new(),
            filter_outputs: HashMap::new(),
            base_sizes: HashMap::new(),
            script_tex: std::collections::HashSet::new(),
            keyers: Vec::new(),
            keyer_stingers: Vec::new(),
            out_sizes: HashMap::new(),
            out_rendering: Vec::new(),
        })
    }

    /// Texture d'un script : créée ou remplie (`gs_texture_create`,
    /// `gs_texture_set_image`).
    pub fn script_upload(&mut self, id: TexId, width: u32, height: u32, rgba: &[u8]) {
        if width == 0 || height == 0 || rgba.len() < (width * height * 4) as usize {
            return;
        }
        self.engine.upload(id, width, height, rgba);
        self.script_tex.insert(id);
    }

    /// Rendu des sources qu'un script dessine (`obs_source_video_render`).
    fn render_refs(&mut self, l: &Loaded, owner: &str, depth: usize) -> Vec<Vec<Node>> {
        let refs = self.script_refs.get(owner).cloned().unwrap_or_default();
        refs.iter()
            .map(|u| match l.source(u).cloned() {
                Some(s) if depth < 16 => self.content(l, &s, depth + 1).map(|c| c.1).unwrap_or_default(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// `obs_source_get_base_width` / `_height` à la dernière image : taille
    /// propre d'une source (sans ses filtres), ou sortie d'un filtre.
    pub fn base_size(&self, uuid: &str) -> Option<(u32, u32)> {
        self.filter_outputs.get(uuid).or_else(|| self.base_sizes.get(uuid)).copied()
    }

    /// Une source (ou une scène) rendue seule avec ses filtres et relue, à
    /// sa taille (`obs_source_video_render` de `ScreenshotObj`).
    pub(crate) fn source_rgba(&mut self, l: &Loaded, uuid: &str) -> Option<(u32, u32, Vec<u8>)> {
        let src = match l.source(uuid) {
            Some(s) => s.clone(),
            None => match l.scenes.iter().find(|(s, _)| s.uuid == uuid) {
                Some((s, _)) => s.clone(),
                // Un filtre : sa source rendue jusqu'à lui
                // (`obs_source_video_render` du filtre).
                None => {
                    let owner = l.sources.iter().find(|s| s.filters.iter().any(|f| f.uuid == uuid))?;
                    let mut s = owner.clone();
                    let k = s.filters.iter().position(|f| f.uuid == uuid)?;
                    s.filters.truncate(k + 1);
                    s
                }
            },
        };
        let ((w, h), nodes) = self.content(l, &src, 0)?;
        if w == 0 || h == 0 {
            return Some((w, h, Vec::new()));
        }
        let t = self.engine.create_target(w, h);
        self.engine.render(&t, &nodes);
        Some((w, h, self.engine.read(&t)))
    }

    /// Image d'une source de script rendue et relue (tests).
    #[cfg(test)]
    pub(crate) fn script_frame_rgba(&mut self, uuid: &str) -> Option<(u32, u32, Vec<u8>)> {
        let ((w, h), nodes) = self.script_frames.get(uuid)?.clone();
        let t = self.engine.create_target(w, h);
        self.engine.render(&t, &nodes);
        Some((w, h, self.engine.read(&t)))
    }

    /// `gs_texture_destroy` d'une texture de script.
    pub fn script_free(&mut self, id: TexId) {
        if self.script_tex.remove(&id) {
            self.engine.retain_textures(|t| t != id);
        }
    }

    /// Début d'une image d'interface : les sources image non affichées à
    /// l'image précédente avec « Décharger l'image quand elle n'est pas
    /// affichée » sont libérées (`image_source_hide`).
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        let mut freed = Vec::new();
        self.images.retain(|_, img| match img {
            Some(i) if i.unload && i.seen + 1 < frame => {
                freed.push(i.id);
                false
            }
            _ => true,
        });
        // Filtres qui n'ont pas été rendus à l'image précédente : leur
        // état est libéré (un défilement repart de zéro à l'affichage).
        // L'image figée d'un filtre « Freeze » reste tant que le filtre
        // existe (`freeze_sync`), source cachée comprise.
        let gone: Vec<String> = self
            .filter_states
            .iter()
            .filter(|(_, st)| st.seen + 1 < frame && st.freeze.is_none() && !st.keeps_frames())
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            if let Some(st) = self.filter_states.remove(&k) {
                freed.extend(st.textures());
            }
        }
        self.shader_transitions.retain(|_, st| {
            let keep = st.seen + 1 >= frame;
            if !keep {
                freed.extend(st.textures());
            }
            keep
        });
        self.stroke_glow.retain(|_, st| {
            let keep = st.seen + 1 >= frame;
            if !keep {
                freed.extend(&st.ids);
            }
            keep
        });
        self.gradients.retain(|_, g| {
            let keep = g.seen + 1 >= frame;
            if !keep {
                freed.push(g.tex);
            }
            keep
        });
        self.move_plans.retain(|_, p| p.seen + 1 >= frame);
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
    }

    /// Tailles des sources rendues, filtres compris.
    pub fn sizes(&self) -> &HashMap<String, (u32, u32)> {
        &self.sizes
    }

    /// Image d'une source image (`image_source_update`, `_tick`) :
    /// décodée et prémultipliée selon `linear_alpha`, relue quand le
    /// fichier change, GIF animé tant que la source est affichée.
    fn image(&mut self, src: &Source) -> Option<(TexId, (u32, u32))> {
        let st = &src.settings;
        let alpha = if st.get_bool("linear_alpha") { Alpha::PremultiplySrgb } else { Alpha::Premultiply };
        self.image_file(&src.uuid, st.get_string("file"), alpha, st.get_bool("unload"))
    }

    /// `obs_source_update` d'une source image : son fichier relu à la
    /// prochaine image.
    pub(crate) fn reload_image(&mut self, uuid: &str) {
        if let Some(Some(old)) = self.images.remove(uuid) {
            self.engine.retain_textures(|id| id != old.id);
        }
    }

    /// Image `path` gardée sous la clé `key`.
    fn image_file(&mut self, key: &str, path: &str, alpha: Alpha, unload: bool) -> Option<(TexId, (u32, u32))> {
        let modified = || std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let now = std::time::Instant::now();
        let mut reload = false;
        if let Some(Some(img)) = self.images.get_mut(key) {
            reload = img.path != path || img.alpha != alpha;
            // Fichier modifié : relu, comme OBS qui surveille sa date.
            if img.checked.elapsed().as_secs_f32() >= 1.0 {
                img.checked = now;
                reload |= modified() != img.modified;
            }
            img.unload = unload;
        } else if let Some(None) = self.images.get(key) {
            reload = true;
        }
        if reload && let Some(Some(old)) = self.images.remove(key) {
            self.engine.retain_textures(|id| id != old.id);
        }
        if !self.images.contains_key(key) {
            let img = decode_image(path, alpha).map(|(size, px, anim)| {
                let id = self.next_id;
                self.next_id += 1;
                self.engine.upload(id, size.0, size.1, &px);
                Img {
                    id,
                    size,
                    path: path.to_owned(),
                    alpha,
                    unload,
                    modified: modified(),
                    checked: now,
                    seen: self.frame,
                    anim,
                }
            });
            self.images.insert(key.to_owned(), img);
        }
        let frame = self.frame;
        let img = self.images.get_mut(key)?.as_mut()?;
        if let Some(a) = img.anim.as_mut() {
            // Source masquée puis réaffichée : `restart_gif`, puis
            // `last_time` repart de maintenant.
            if img.seen + 1 < frame {
                a.restart();
                a.last = None;
                self.engine.upload(img.id, img.size.0, img.size.1, &a.frames[0]);
            }
            if let Some(last) = a.last
                && a.tick(now.duration_since(last).as_nanos() as u64)
            {
                self.engine.upload(img.id, img.size.0, img.size.1, &a.frames[a.cur_frame]);
            }
            a.last = Some(now);
        }
        img.seen = frame;
        Some((img.id, img.size))
    }

    /// `TextSource::Update` puis `RenderText` quand les réglages changent.
    fn text(&mut self, src: &Source, base: (u32, u32)) -> Option<(TexId, (u32, u32))> {
        use obs_platform::text::{Align, TextParams, VAlign, main_string, rgb_to_bgr, transform_text};
        let mut s = src.settings.clone();
        crate::props::defaults(&src.versioned_id, base, &mut s);
        let font = s.get_obj("font").cloned().unwrap_or_default();
        let flags = font.get_int("flags");
        let u = |k: &str| s.get_int(k) as u32;
        let chatlog = s.get_bool("chatlog");
        let lines = s.get_int("chatlog_lines") as i32;
        let read_from_file = s.get_bool("read_from_file");
        // Fichier relu quand sa date change (contrôle chaque seconde).
        let entry = self.texts.get_mut(&src.uuid);
        let file_text = if read_from_file {
            let path = s.get_string("file").to_owned();
            let modified = || std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            match entry {
                Some(t) if t.file.as_ref().is_some_and(|(p, _, c)| *p == path && c.elapsed().as_secs_f32() < 1.0) => {
                    t.file_text.clone()
                }
                Some(t) if t.file.as_ref().is_some_and(|(p, m, _)| *p == path && *m == modified()) => {
                    if let Some(f) = t.file.as_mut() {
                        f.2 = std::time::Instant::now();
                    }
                    t.file_text.clone()
                }
                _ => {
                    // `os_quick_read_utf8_file`
                    let raw = std::fs::read(&path).ok().map(|b| {
                        let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).map(<[u8]>::to_vec).unwrap_or(b);
                        String::from_utf8_lossy(&b).into_owned()
                    });
                    let mut text = main_string(raw.as_deref().unwrap_or(""), chatlog, lines).to_owned();
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    if let Some(t) = self.texts.get_mut(&src.uuid) {
                        t.file = Some((path.clone(), modified(), std::time::Instant::now()));
                        t.file_text = text.clone();
                    }
                    text
                }
            }
        } else {
            let mut text = main_string(s.get_string("text"), chatlog, lines).to_owned();
            if !text.is_empty() {
                text.push('\n');
            }
            text
        };
        let gradient = s.get_bool("gradient");
        let (color, opacity) = (rgb_to_bgr(u("color")), u("opacity"));
        let params = TextParams {
            text: transform_text(&file_text, s.get_int("transform")),
            face: font.get_string("face").to_owned(),
            face_size: font.get_int("size") as i32,
            bold: flags & 1 != 0,
            italic: flags & 2 != 0,
            underline: flags & 4 != 0,
            strikeout: flags & 8 != 0,
            color,
            opacity,
            color2: if gradient { rgb_to_bgr(u("gradient_color")) } else { color },
            opacity2: if gradient { u("gradient_opacity") } else { opacity },
            gradient_dir: s.get_double("gradient_dir") as f32,
            bk_color: rgb_to_bgr(u("bk_color")),
            bk_opacity: u("bk_opacity"),
            align: match s.get_string("align") {
                "center" => Align::Center,
                "right" => Align::Right,
                _ => Align::Left,
            },
            valign: match s.get_string("valign") {
                "center" => VAlign::Center,
                "bottom" => VAlign::Bottom,
                _ => VAlign::Top,
            },
            vertical: s.get_bool("vertical"),
            antialiasing: s.get_bool("antialiasing"),
            use_outline: s.get_bool("outline"),
            outline_size: (u("outline_size") as f32).round(),
            outline_color: rgb_to_bgr(u("outline_color")),
            outline_opacity: u("outline_opacity"),
            use_extents: s.get_bool("extents"),
            old_extents: src.versioned_id != "text_gdiplus_v3",
            wrap: s.get_bool("extents_wrap"),
            extents_cx: u("extents_cx"),
            extents_cy: u("extents_cy"),
        };
        if let Some(t) = self.texts.get(&src.uuid)
            && t.params == params
        {
            return Some((t.id, t.size));
        }
        let img = obs_platform::text::render(&params)?;
        // BGRA de GDI+ vers RGBA, alpha non prémultiplié (dessin « Draw »
        // dans l'état de mélange de la scène).
        let mut rgba = img.bgra;
        for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
            px.swap(0, 2);
        }
        let id = match self.texts.get(&src.uuid) {
            Some(t) => t.id,
            None => {
                self.next_id += 1;
                self.next_id - 1
            }
        };
        self.engine.upload(id, img.width, img.height, &rgba);
        let size = (img.width, img.height);
        let (file, file_text_kept) = match self.texts.remove(&src.uuid) {
            Some(t) => (t.file, t.file_text),
            None => (None, String::new()),
        };
        let file = if read_from_file { file } else { None };
        let mut t = Text { params, id, size, file, file_text: file_text_kept };
        if read_from_file && t.file.is_none() {
            let path = s.get_string("file").to_owned();
            let m = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            t.file = Some((path, m, std::time::Instant::now()));
            t.file_text = file_text;
        }
        self.texts.insert(src.uuid.clone(), t);
        Some((id, size))
    }

    /// Images à relire (fichier changé, propriétés modifiées).
    pub fn forget_images(&mut self) {
        for c in self.clones.values_mut() {
            c.tex = None;
            c.processed = false;
        }
        for s in self.screens.values_mut() {
            s.tex = None;
            s.cursor_tex = None;
        }
        for w in self.windows.values_mut() {
            w.tex = None;
            w.wgc_tex = None;
        }
        for d in self.dshow.values_mut() {
            d.tex = None;
        }
        self.texts.clear();
        self.images.clear();
        self.filter_states.clear();
        self.stroke_glow.clear();
        self.gradients.clear();
        self.shader_transitions.clear();
        // Les textures des scripts leur appartiennent : elles restent.
        let keep = self.script_tex.clone();
        self.engine.retain_textures(|id| keep.contains(&id));
    }

    /// `obs_source_video_render` d'une source : sa taille et ses dessins,
    /// filtres vidéo compris.
    fn content(&mut self, l: &Loaded, src: &Source, depth: usize) -> Option<Content> {
        let raw = self.source_content(l, src, depth)?;
        self.base_sizes.insert(src.uuid.clone(), raw.0);
        let c = self.apply_filters(l, src, raw, depth);
        self.sizes.insert(src.uuid.clone(), c.0);
        Some(c)
    }

    /// Rendu propre de la source, sans ses filtres.
    fn source_content(&mut self, l: &Loaded, src: &Source, depth: usize) -> Option<Content> {
        match src.id.as_str() {
            "color_source" => {
                let (size, c) = color_of(src);
                let color = obs_video::color_srgb(c);
                Some((
                    size,
                    vec![Node::Solid {
                        xf: Affine2::IDENTITY,
                        width: size.0 as f32,
                        height: size.1 as f32,
                        color,
                        blend: Blend::Straight,
                        srgb: true,
                    }],
                ))
            }
            "image_source" => {
                let (tex, size) = self.image(src)?;
                Some((
                    size,
                    vec![Node::Texture {
                        xf: Affine2::IDENTITY,
                        width: size.0 as f32,
                        height: size.1 as f32,
                        tex,
                        blend: Blend::Premultiplied,
                        srgb: true,
                        point: false,
                    }],
                ))
            }
            "text_gdiplus" => {
                let (tex, size) = self.text(src, (l.base.width, l.base.height))?;
                Some((
                    size,
                    vec![Node::Texture {
                        xf: Affine2::IDENTITY,
                        width: size.0 as f32,
                        height: size.1 as f32,
                        tex,
                        blend: Blend::Straight,
                        srgb: true,
                        point: false,
                    }],
                ))
            }
            "ffmpeg_source" | "vlc_source" => {
                let frame = self.frame;
                let slot = self.media.get_mut(&src.uuid)?;
                slot.seen = frame;
                // Rien d'affiché : taille nulle (`async_active` faux).
                let Some((size, id)) =
                    media_texture(&mut self.engine, &mut self.next_id, &src.uuid, &slot.src, &mut slot.tex)
                else {
                    return Some(((0, 0), Vec::new()));
                };
                Some((size, vec![media_node(size, id, Affine2::IDENTITY, true)]))
            }
            "monitor_capture" => Some(self.screen_content(&src.uuid)),
            "window_capture" => Some(self.window_content(&src.uuid)),
            "game_capture" => Some(self.game_content(&src.uuid)),
            "browser_source" => Some(self.browser_content(&src.uuid)),
            "dshow_input" => Some(self.dshow_content(&src.uuid)),
            "slideshow" => {
                let owner = src.uuid.clone();
                if !self.slides.contains_key(&owner) {
                    self.update_slideshow(l, src, std::time::Instant::now());
                }
                let frame = self.frame;
                let ss = self.slides.get_mut(&owner)?;
                ss.seen = frame;
                let size = ss.size;
                let now = std::time::Instant::now();
                let shown = ss.shown.clone();
                let trans = ss.trans.as_ref().map(|t| (t.to.clone(), t.time(now).min(1.0)));
                let tr_id = ss.tr_id.unwrap_or("fade_transition");
                if size.0 == 0 || size.1 == 0 {
                    return Some((size, Vec::new()));
                }
                let slide = |v: &mut Self, path: Option<String>| -> Option<Vec<Node>> {
                    let path = path?;
                    let (tex, isz) = v.image(&slide_source(&owner, &path))?;
                    let (k, x, y) = crate::slideshow::slide_matrix(size, isz)?;
                    Some(vec![Node::Texture {
                        xf: Affine2 { a: k, d: k, tx: x, ty: y, ..Affine2::IDENTITY },
                        width: isz.0 as f32,
                        height: isz.1 as f32,
                        tex,
                        blend: Blend::Premultiplied,
                        srgb: true,
                        point: false,
                    }])
                };
                // `ss_video_render` : la transition privée, à la taille du
                // diaporama.
                let nodes = match trans {
                    Some((to, t)) => {
                        let a = slide(self, shown);
                        let b = slide(self, to);
                        match self.transition_fx(tr_id, &Data::new(), t) {
                            Some(fx) => vec![Node::Transition(Box::new(Transition {
                                xf: Affine2::IDENTITY,
                                width: size.0,
                                height: size.1,
                                a,
                                b,
                                matte: None,
                                fx,
                            }))],
                            None => b.unwrap_or_default(),
                        }
                    }
                    None => slide(self, shown).unwrap_or_default(),
                };
                Some((size, nodes))
            }
            crate::source_clone::ID => Some(self.clone_content(l, src, depth)),
            crate::gradient_source::ID => Some(self.gradient_content(src)),
            crate::replay_source::ID => Some(self.replay_content(&src.uuid)),
            id if crate::stroke_glow::source(id).is_some() => {
                Some(self.stroke_glow_content(l, src, crate::stroke_glow::source(id)?, depth))
            }
            crate::downstream_keyer::OUTPUT_ID => Some(self.output_source_content(l, src, depth)),
            "scene" | "group" if depth < 16 => {
                let (s, scene) = l.scene_or_group(&src.name)?;
                let (uuid, scene) = (s.uuid.clone(), scene.clone());
                let c = scene.size(l.base);
                let nodes = self.scene_nodes(l, &uuid, &scene, scene.canvas(l.base), depth + 1);
                Some(((c.width, c.height), nodes))
            }
            // Type défini par un script Lua (`obs_register_source`), avec
            // les sources qu'il dessine.
            _ => {
                let (size, nodes) = self.script_frames.get(&src.uuid).cloned()?;
                let refs = self.render_refs(l, &src.uuid, depth);
                Some((size, filters::resolve_script(nodes, &[], (0, 0), &refs)))
            }
        }
    }

    /// `source_clone_video_render` et la taille du clone
    /// (`source_clone_get_width`, `_get_height`) : la cible rendue telle
    /// quelle (sans ses filtres avec « Sans filtres »), ou, avec un tampon
    /// vidéo, rendue une fois par image dans une texture réduite.
    fn clone_content(&mut self, l: &Loaded, src: &Source, depth: usize) -> Content {
        let empty = ((1, 1), Vec::new());
        let Some(st) = self.clones.get(&src.uuid) else { return empty };
        let Some(target) = st.target.as_deref().and_then(|t| any_source(l, t)).cloned() else { return empty };
        let (buffer, no_filter, (cx, cy)) = (st.buffer_frame, st.no_filter, (st.cx, st.cy));
        let draw = |tex: TexId| {
            vec![Node::Texture {
                xf: Affine2::IDENTITY,
                width: cx as f32,
                height: cy as f32,
                tex,
                blend: Blend::Premultiplied,
                srgb: true,
                point: false,
            }]
        };
        if buffer > 0
            && st.processed
            && let Some(tex) = st.tex
        {
            return ((cx, cy), draw(tex));
        }
        // `rendering` : le clone se dessine lui-même (scène qui le contient).
        if st.rendering || depth >= 16 {
            let size = if buffer > 0 {
                (cx, cy)
            } else {
                let m = if no_filter { &self.base_sizes } else { &self.sizes };
                m.get(&target.uuid).copied().unwrap_or((0, 0))
            };
            return (size, Vec::new());
        }
        if let Some(st) = self.clones.get_mut(&src.uuid) {
            st.rendering = true;
        }
        let c =
            if no_filter { self.source_content(l, &target, depth + 1) } else { self.content(l, &target, depth + 1) };
        let c = c.unwrap_or(((0, 0), Vec::new()));
        let Some(st) = self.clones.get_mut(&src.uuid) else { return c };
        st.rendering = false;
        if buffer == 0 {
            return c;
        }
        if st.source_cx == 0 || st.source_cy == 0 {
            return ((cx, cy), Vec::new());
        }
        let tex = *st.tex.get_or_insert_with(|| {
            self.next_id += 1;
            self.next_id - 1
        });
        // `gs_ortho(0, source_cx, 0, source_cy)` dans une cible de `cx × cy`.
        let m = Affine2 { a: cx as f32 / st.source_cx as f32, d: cy as f32 / st.source_cy as f32, ..Affine2::IDENTITY };
        st.processed = true;
        // `gs_texrender_begin` : GS_RGBA vidé, mélange ONE / ZERO.
        self.engine.render_to_texture(tex, cx, cy, false, &transformed(c.1, &m));
        ((cx, cy), draw(tex))
    }

    /// Source « Contour », « Lueur » ou « Ombre »
    /// (`stroke_filter_video_render`, `glow_filter_video_render`) : l'effet
    /// seul, autour de la source qu'elle montre ; rendu une fois par image.
    /// `gradient_update` (dessiné une fois par changement de réglages, dans
    /// une texture gardée) puis `gradient_video_render` : la texture, à la
    /// taille réglée, sans sRGB.
    fn gradient_content(&mut self, src: &Source) -> Content {
        let key = src.settings.to_json();
        let frame = self.frame;
        let fresh = self.gradients.get(&src.uuid).is_some_and(|g| g.key == key);
        if !fresh {
            let (w, h, nodes) = crate::gradient_source::render(&src.settings);
            let tex = match self.gradients.get(&src.uuid) {
                Some(g) => g.tex,
                None => {
                    self.next_id += 1;
                    self.next_id - 1
                }
            };
            if w > 0 && h > 0 {
                self.engine.render_to_texture(tex, w, h, false, &nodes);
            }
            self.gradients.insert(src.uuid.clone(), Gradient { key, tex, size: (w, h), seen: frame });
        }
        let Some(g) = self.gradients.get_mut(&src.uuid) else { return ((0, 0), Vec::new()) };
        g.seen = frame;
        let (w, h) = g.size;
        if w == 0 || h == 0 {
            return ((w, h), Vec::new());
        }
        let node = Node::Texture {
            xf: Affine2::IDENTITY,
            width: w as f32,
            height: h as f32,
            tex: g.tex,
            blend: obs_video::Blend::Straight,
            srgb: false,
            point: false,
        };
        ((w, h), vec![node])
    }

    fn stroke_glow_content(
        &mut self,
        l: &Loaded,
        src: &Source,
        kind: crate::stroke_glow::Kind,
        depth: usize,
    ) -> Content {
        use crate::stroke_glow as sg;
        let empty = ((0, 0), Vec::new());
        let mut s = src.settings.clone();
        sg::defaults(kind, &mut s);
        // `obs_get_source_by_name`
        let find = |name: &str| {
            if name.is_empty() {
                return None;
            }
            l.sources.iter().chain(l.scenes.iter().map(|(s, _)| s)).find(|s| s.name == name)
        };
        let Some(target) = find(sg::input_name(kind, &s)) else { return empty };
        let frame = self.frame;
        let st = self.stroke_glow.entry(src.uuid.clone()).or_default();
        // `rendering` : la source se dessine elle-même (scène qui la
        // contient) ; `rendered` : déjà rendue pour cette image.
        if st.rendering || depth >= 16 {
            return (self.sizes.get(&target.uuid).copied().unwrap_or_default(), Vec::new());
        }
        if st.seen == frame
            && let Some(c) = &st.done
        {
            return c.clone();
        }
        st.seen = frame;
        st.rendering = true;
        let image = self.content(l, target, depth + 1);
        let fill = sg::fill_name(kind, &s).and_then(find).and_then(|f| self.content(l, f, depth + 1));
        let layer = |((width, height), nodes): Content| {
            (width != 0 && height != 0).then_some(obs_video::FxTex::Nodes { width, height, nodes })
        };
        let fill = fill.and_then(layer);
        let size = image.as_ref().map(|c| c.0).unwrap_or_default();
        let image = image.and_then(layer);
        let Some(st) = self.stroke_glow.get_mut(&src.uuid) else { return empty };
        st.rendering = false;
        let Some(image) = image else {
            st.done = None;
            return empty;
        };
        let input = sg::Input { filter: false, image, size, fill };
        let kept = sg::Kept { ids: &mut st.ids, next: &mut self.next_id };
        let r = sg::render(kind, &s, &input, kept);
        for (id, size, nodes, depth) in &r.captures {
            self.engine.render_to_texture_depth(*id, size.0, size.1, *depth, nodes);
        }
        let c = (r.size, r.nodes);
        st.done = Some(c.clone());
        c
    }

    /// `source_clone_video_tick` de chaque « Source Clone » : réglages
    /// relus quand ils changent (`source_clone_update`), scène actuelle ou
    /// précédente suivie, taille du tampon. `program` : la scène au
    /// programme (`obs_frontend_get_current_scene`).
    pub fn tick_clones(&mut self, l: &Loaded, program: &str) {
        use crate::source_clone as sc;
        let mut freed = Vec::new();
        self.clones.retain(|u, st| {
            let keep = l.source(u).is_some_and(|s| s.id == sc::ID);
            if !keep {
                freed.extend(st.tex);
            }
            keep
        });
        let mut names: Option<sc::Names> = None;
        let (sizes, base) = (&self.sizes, &self.base_sizes);
        for src in l.sources.iter().filter(|s| s.id == sc::ID) {
            let st = self.clones.entry(src.uuid.clone()).or_insert_with(sc::CloneState::create);
            if st.stale(&src.settings) {
                st.update(names.get_or_insert_with(|| sc::Names::of(l)), &src.uuid, &src.settings);
            }
            let current = st.current_scene(l, program);
            if st.tick(current, |u, b| if b { base.get(u) } else { sizes.get(u) }.copied()) {
                freed.extend(st.tex.take());
                st.processed = false;
            }
        }
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
    }

    /// Cible de chaque « Source Clone » et son « Clone actif ».
    pub(crate) fn clone_targets(&self) -> HashMap<String, (String, bool)> {
        self.clones.iter().filter_map(|(u, st)| Some((u.clone(), (st.target.clone()?, st.active_clone)))).collect()
    }

    /// `scene_video_render`
    fn scene_nodes(&mut self, l: &Loaded, scene_uuid: &str, scene: &Scene, canvas: Canvas, depth: usize) -> Vec<Node> {
        self.scene_nodes_with(l, scene_uuid, scene, canvas, depth, None)
    }

    /// `over` : sources dupliquées d'une copie privée de scène.
    fn scene_nodes_with(
        &mut self,
        l: &Loaded,
        scene_uuid: &str,
        scene: &Scene,
        canvas: Canvas,
        depth: usize,
        over: Option<&HashMap<String, Source>>,
    ) -> Vec<Node> {
        let mut out = Vec::new();
        let now = std::time::Instant::now();
        for item in &scene.items {
            let key = (scene_uuid.to_owned(), item.id);
            // Transition d'affichage ou de masquage en cours ; finie, elle
            // s'arrête (`transitioning_video` retombe).
            let trans = match self.item_trans.get(&key) {
                Some((show, r)) if *show == item.visible => {
                    let t = r.time(now);
                    if t >= 1.0 {
                        None
                    } else {
                        Some((r.id.clone(), r.settings.clone(), t, r.stinger.clone(), r.start))
                    }
                }
                _ => None,
            };
            if trans.is_none()
                && let Some((_, r)) = self.item_trans.remove(&key)
            {
                self.end_running(&r);
            }
            // `user_visible || transition_active(hide_transition)`
            if !item.visible && trans.is_none() {
                continue;
            }
            if self.render_for.is_some() && crate::selective::of(item) != crate::selective::Only::Both {
                // Image propre à une sortie : pas de partage entre sorties.
                self.selective_seen = true;
            }
            if self.render_for.is_some_and(|o| !crate::selective::shown_in(item, o)) {
                continue;
            }
            let Some(src) = over.and_then(|m| m.get(&item.source_uuid)).or_else(|| l.source(&item.source_uuid)) else {
                continue;
            };
            let src = src.clone();
            let Some(((w, h), mut content)) = self.content(l, &src, depth) else { continue };
            if w == 0 || h == 0 {
                continue;
            }
            // La transition remplace la source, à sa taille, alignée au
            // centre (`obs_sceneitem_do_transition`) : de rien vers la
            // source à l'affichage, de la source vers rien au masquage.
            if let Some((id, settings, t, _, start)) = &trans
                && id == crate::move_transition::ID
            {
                let k = format!("{scene_uuid}\u{0}{}\u{0}{start:?}", item.id);
                let src = moves::MoveSrc::Source(Box::new(src.clone()));
                let (a, b) = if item.visible { (None, Some(src)) } else { (Some(src), None) };
                content = self.move_nodes(
                    l,
                    depth,
                    settings,
                    &k,
                    *t,
                    (w, h),
                    crate::move_transition::SCALE_MAX_ONLY,
                    a,
                    b,
                    (false, false),
                );
            } else if let Some((id, settings, t, sk, _)) = trans
                && (id == STINGER
                    || id == crate::shader_filter::TRANSITION_ID
                    || self.transition_fx(&id, &settings, t).is_some())
            {
                let (a, b) = if item.visible { (None, Some(content)) } else { (Some(content), None) };
                content = self.transition_nodes(l, depth, &id, &settings, sk.as_deref(), t, (w, h), a, b);
            }
            let t = item.transform(canvas, w, h);
            let nested = src.id == "scene";
            let bounds_crop = t.crop.left != item.crop.left
                || t.crop.top != item.crop.top
                || t.crop.right != item.crop.right
                || t.crop.bottom != item.crop.bottom;
            if needs_texture(item, bounds_crop, nested) {
                // `gs_texrender` de la taille rognée ; la source y est
                // décalée du rognage.
                let shift = Affine2 { tx: -(t.crop.left as f32), ty: -(t.crop.top as f32), ..Affine2::IDENTITY };
                out.push(Node::Layer(Box::new(Layer {
                    xf: t.draw,
                    width: t.size.0,
                    height: t.size.1,
                    children: transformed(content, &shift),
                    scale: item.scale_filter,
                    output_scale: (t.output_scale.x, t.output_scale.y),
                    blend: item.blend_type,
                    srgb: item.blend_method != BlendMethod::SrgbOff,
                })));
            } else {
                out.extend(transformed(content, &t.draw));
            }
        }
        out
    }

    /// Rend la scène `name` dans sa cible ; rend l'identifiant de texture
    /// d'egui à afficher sur le canevas.
    pub fn scene(&mut self, ctx: &egui::Context, l: &Loaded, name: &str) -> Option<egui::TextureId> {
        if let Some(id) = self.fresh(name) {
            return Some(id);
        }
        let (s, scene) = l.scene(name)?;
        let (uuid, scene) = (s.uuid.clone(), scene.clone());
        let canvas = scene.canvas(l.base);
        let nodes = self.scene_nodes(l, &uuid, &scene, canvas, 0);
        // Une scène d'un canevas de plus se voit à la taille de celui-ci.
        let size = scene.canvas_size.unwrap_or(l.base);
        self.draw(ctx, name, (size.width, size.height), &nodes)
    }

    /// Ce que sort un canevas de plus : sa scène en cours (coupure, sans
    /// transition), à sa taille.
    fn canvas_nodes(&mut self, l: &Loaded, canvas: &str) -> Option<(obs_scene::Canvas, Vec<Node>)> {
        let (info, names) = l.canvas(canvas)?;
        let size = info.size;
        let name =
            if names.contains(&info.current_scene) { info.current_scene.clone() } else { names.first()?.clone() };
        let (s, scene) = l.scene(&name)?;
        let (uuid, scene) = (s.uuid.clone(), scene.clone());
        Some((size, self.scene_nodes(l, &uuid, &scene, scene.canvas(l.base), 0)))
    }

    /// Sortie d'un canevas de plus, pour son dock.
    pub fn canvas_output(&mut self, ctx: &egui::Context, l: &Loaded, canvas: &str) -> Option<egui::TextureId> {
        let key = format!("\u{0}canevas {canvas}");
        if let Some(id) = self.fresh(&key) {
            return Some(id);
        }
        let (size, mut nodes) = self.canvas_nodes(l, canvas)?;
        nodes.extend(self.canvas_keyer_nodes(l, canvas, size));
        self.draw(ctx, &key, (size.width, size.height), &nodes)
    }

    /// Image d'un canevas de plus pour ses sorties (enregistrement et
    /// stream verticaux), avec l'enregistrement sélectif comme le principal.
    pub fn canvas_frame(
        &mut self,
        l: &Loaded,
        canvas: &str,
        out: (u32, u32),
        scale_type: i64,
        kind: crate::selective::Output,
        yuv: Option<&Yuv>,
    ) -> obs_video::Readback {
        self.render_for = Some(kind);
        let (size, mut nodes) =
            self.canvas_nodes(l, canvas).unwrap_or((obs_scene::Canvas::new(out.0, out.1), Vec::new()));
        nodes.extend(self.canvas_keyer_nodes(l, canvas, size));
        self.render_for = None;
        self.output_nodes_at(size, nodes, out, scale_type, OutTarget::Canvas, yuv)
    }

    /// Dessins d'une scène par uuid, au canevas de base.
    fn scene_by_uuid(&mut self, l: &Loaded, uuid: &str) -> Option<Vec<Node>> {
        let (_, scene) = l.scenes.iter().find(|(s, _)| s.uuid == uuid)?;
        let scene = scene.clone();
        Some(self.scene_nodes(l, uuid, &scene, scene.canvas(l.base), 0))
    }

    /// Dessins de ce que montre le programme.
    fn prog_nodes(&mut self, l: &Loaded, p: &Option<ProgSrc>) -> Option<Vec<Node>> {
        let p = p.as_ref()?;
        match &p.dup {
            // Copie privée : ses éléments à elle (clé à part pour leurs
            // transitions d'affichage).
            Some(d) => {
                let d = d.clone();
                let key = format!("{}\u{0}copie", p.uuid);
                Some(self.scene_nodes_with(l, &key, &d.scene, d.scene.canvas(l.base), 0, d.sources.as_ref()))
            }
            None => self.scene_by_uuid(l, &p.uuid),
        }
    }

    /// Chaque image (`obs_transition_tick`) : la transition manuelle avance
    /// vers sa cible avec son couple, une transition finie laisse B au
    /// programme (`obs_transition_stop`). Vrai quand une transition vient
    /// de finir (`transition_stop` : échange des scènes du mode studio).
    pub fn tick_program(&mut self) -> bool {
        let now = std::time::Instant::now();
        if let Some((_, r)) = self.program_next.as_mut()
            && let Some((val, target, last)) = r.manual.as_mut()
        {
            let dt = now.duration_since(*last).as_secs_f32();
            *val = calc_torquef(*val, *target, 8.0, 0.05, dt);
            *last = now;
        }
        if self.program_next.as_ref().is_some_and(|(_, r)| r.time(now) >= 1.0)
            && let Some((b, r)) = self.program_next.take()
        {
            self.program = Some(b);
            self.end_running(&r);
            return true;
        }
        false
    }

    /// Sortie du programme (`obs_render_main_texture` : la transition du
    /// canal 0) : ce qui est au programme, ou la transition en cours
    /// (`obs_transition_video_render2`).
    pub fn output(&mut self, ctx: &egui::Context, l: &Loaded) -> Option<egui::TextureId> {
        const KEY: &str = "\u{0}programme";
        if let Some(id) = self.fresh(KEY) {
            return Some(id);
        }
        let size = (l.base.width, l.base.height);
        let nodes = self.main_nodes(l);
        self.draw(ctx, KEY, size, &nodes)
    }

    /// `ScreenshotObj` de la sortie : le programme rendu à la taille du
    /// canevas sur un fond transparent, relu en RGBA (valeurs sRGB).
    pub fn program_image(&mut self, l: &Loaded) -> Vec<u8> {
        let nodes = self.main_nodes(l);
        let t = self.engine.create_target(l.base.width.max(1), l.base.height.max(1));
        self.engine.render(&t, &nodes);
        self.engine.read(&t)
    }

    /// Image du programme pour une sortie (`render_output_texture`), à sa
    /// taille, relue sans attendre le GPU : les éléments réservés à
    /// l'autre sortie n'y paraissent pas (enregistrement sélectif).
    pub fn output_frame(
        &mut self,
        l: &Loaded,
        out: (u32, u32),
        scale_type: i64,
        kind: crate::selective::Output,
        yuv: Option<&Yuv>,
    ) -> obs_video::Readback {
        if let Some((f, o, st, r, rb)) = &self.out_share
            && (*f, *o, *st, r.as_ref()) == (self.frame, out, scale_type, yuv)
        {
            return rb.clone();
        }
        self.render_for = Some(kind);
        self.selective_seen = false;
        let nodes = self.main_nodes(l);
        self.render_for = None;
        let rb = self.output_nodes(l, nodes, out, scale_type, false, yuv);
        self.out_share = (!self.selective_seen).then(|| (self.frame, out, scale_type, yuv.copied(), rb.clone()));
        rb
    }

    /// Images de la vidéo multipiste : chaque canevas est rendu une fois,
    /// puis mis à la taille de chaque qualité (`obs_encoder_set_gpu_scale_type`).
    /// `canvases` : uuid d'un canevas en plus, ou `None` pour le principal ;
    /// `wants` : canevas, taille et mise à l'échelle de chaque qualité due.
    pub fn track_frames(
        &mut self,
        l: &Loaded,
        canvases: &[Option<String>],
        wants: &[TrackWant],
        rows: &[Option<Yuv>],
    ) -> Vec<Option<obs_video::Readback>> {
        let used: Vec<usize> = (0..canvases.len()).filter(|c| wants.iter().flatten().any(|w| w.0 == *c)).collect();
        let mut bases = vec![(0, 0); canvases.len()];
        for c in used {
            self.render_for = Some(crate::selective::Output::Stream);
            let (size, nodes) = match &canvases[c] {
                None => ((l.base.width, l.base.height), self.main_nodes(l)),
                Some(uuid) => match self.canvas_nodes(l, uuid) {
                    Some((size, mut nodes)) => {
                        nodes.extend(self.canvas_keyer_nodes(l, uuid, size));
                        ((size.width, size.height), nodes)
                    }
                    None => ((l.base.width, l.base.height), Vec::new()),
                },
            };
            self.render_for = None;
            self.engine.render_into(TRACK_BASE + c as u64, size.0.max(1), size.1.max(1), &nodes);
            bases[c] = size;
        }
        self.track_targets.resize_with(wants.len(), || None);
        wants
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let (c, out, scale) = (*w)?;
                let base = bases[c];
                let tex = Node::Texture {
                    xf: Affine2::IDENTITY,
                    width: base.0 as f32,
                    height: base.1 as f32,
                    tex: TRACK_BASE + c as u64,
                    blend: obs_video::Blend::Premultiplied,
                    srgb: true,
                    point: false,
                };
                let nodes = if out == base {
                    vec![tex]
                } else {
                    vec![Node::Filter(Box::new(obs_video::Filter {
                        xf: Affine2::IDENTITY,
                        width: out.0,
                        height: out.1,
                        in_width: base.0,
                        in_height: base.1,
                        input: vec![tex],
                        fx: obs_video::FilterFx::Scale { kind: output_scale_kind(scale, base, out), undistort: None },
                        srgb: true,
                        premultiplied: true,
                        hdr_in: false,
                        tonemap: false,
                    }))]
                };
                let (w, h) = (out.0.max(1), out.1.max(1));
                let slot = &mut self.track_targets[i];
                if slot.as_ref().is_none_or(|t| t.width != w || t.height != h) {
                    *slot = Some(self.engine.create_target(w, h));
                }
                let t = slot.as_ref().expect("cible d'une qualité");
                self.engine.render(t, &nodes);
                let yuv = rows.get(i).copied().flatten();
                Some(Self::read_out(&mut self.engine, t, yuv.as_ref()))
            })
            .collect()
    }

    /// Image de la caméra virtuelle (`virtualCamView`) : le programme,
    /// une scène, ou une source seule placée au centre du canevas dans
    /// la scène privée « vcam_source » (cadre « ajuster à l'intérieur »
    /// à la taille du canevas) ; rien (noir) si elle n'existe plus.
    pub fn vcam_frame(
        &mut self,
        l: &Loaded,
        what: &ViewSrc,
        out: (u32, u32),
        scale_type: i64,
        yuv: Option<&Yuv>,
    ) -> obs_video::Readback {
        let base = (l.base.width, l.base.height);
        let nodes = match what {
            ViewSrc::Program => self.main_nodes(l),
            ViewSrc::Scene(uuid) => self.scene_by_uuid(l, uuid).unwrap_or_default(),
            ViewSrc::Source(uuid) => match l.source(uuid).cloned() {
                Some(src) => match self.content(l, &src, 0) {
                    Some(((sw, sh), nodes)) if sw > 0 && sh > 0 => {
                        let k = (base.0 as f32 / sw as f32).min(base.1 as f32 / sh as f32);
                        let (x, y) = ((base.0 as f32 - sw as f32 * k) / 2.0, (base.1 as f32 - sh as f32 * k) / 2.0);
                        transformed(nodes, &Affine2 { a: k, d: k, tx: x, ty: y, ..Affine2::IDENTITY })
                    }
                    _ => Vec::new(),
                },
                None => Vec::new(),
            },
            ViewSrc::Empty => Vec::new(),
        };
        self.output_nodes(l, nodes, out, scale_type, true, yuv)
    }

    /// Taille d'une source rendue avec ses filtres.
    pub fn record_size(&mut self, l: &Loaded, uuid: &str) -> Option<(u32, u32)> {
        let src = l.source(uuid).cloned()?;
        self.content(l, &src, 0).map(|(size, _)| size)
    }

    /// Image d'une source pour « Source Record » : elle et ses filtres sur
    /// `background` (`None` : transparent), dans un cadre de `base` mis à la
    /// taille `out`, rendue dans la cible `key` ; et la taille de la source
    /// en ce moment.
    #[allow(clippy::too_many_arguments)]
    pub fn source_frame(
        &mut self,
        l: &Loaded,
        key: &str,
        uuid: &str,
        background: Option<u32>,
        base: (u32, u32),
        out: (u32, u32),
        scale_type: i64,
    ) -> (obs_video::Readback, Option<(u32, u32)>) {
        let content = match l.source(uuid).cloned() {
            Some(src) => self.content(l, &src, 0),
            None => None,
        };
        let size = content.as_ref().map(|(s, _)| *s);
        let mut nodes = Vec::new();
        if let (Some(c), Some((w, h))) = (background, size) {
            nodes.push(Node::Solid {
                xf: Affine2::IDENTITY,
                width: w as f32,
                height: h as f32,
                color: obs_video::color_srgb(c),
                blend: Blend::Straight,
                srgb: true,
            });
        }
        nodes.extend(content.map(|(_, n)| n).unwrap_or_default());
        let nodes = scaled(nodes, base, out, scale_type);
        let (w, h) = (out.0.max(1), out.1.max(1));
        if self.record_targets.get(key).is_none_or(|t| t.width != w || t.height != h) {
            self.record_targets.insert(key.to_owned(), self.engine.create_target(w, h));
        }
        let t = &self.record_targets[key];
        self.engine.render(t, &nodes);
        (self.engine.read_start(t), size)
    }

    /// Sortie d'un « Source Record » fermée : sa cible est rendue.
    pub fn drop_record(&mut self, key: &str) {
        self.record_targets.remove(key);
    }

    /// `render_output_texture` : `nodes` au canevas, mis à la taille de
    /// sortie, rendus dans la cible des sorties (ou de la caméra
    /// virtuelle, qui a sa propre vue) et relus sans attendre.
    fn output_nodes(
        &mut self,
        l: &Loaded,
        nodes: Vec<Node>,
        out: (u32, u32),
        scale_type: i64,
        vcam: bool,
        yuv: Option<&Yuv>,
    ) -> obs_video::Readback {
        let which = if vcam { OutTarget::Vcam } else { OutTarget::Outputs };
        self.output_nodes_at(l.base, nodes, out, scale_type, which, yuv)
    }

    fn output_nodes_at(
        &mut self,
        canvas: obs_scene::Canvas,
        nodes: Vec<Node>,
        out: (u32, u32),
        scale_type: i64,
        which: OutTarget,
        yuv: Option<&Yuv>,
    ) -> obs_video::Readback {
        let nodes = scaled(nodes, (canvas.width, canvas.height), out, scale_type);
        let (w, h) = (out.0.max(1), out.1.max(1));
        let slot = match which {
            OutTarget::Outputs => &mut self.outputs_target,
            OutTarget::Vcam => &mut self.vcam_target,
            OutTarget::Canvas => &mut self.canvas_target,
        };
        if slot.as_ref().is_none_or(|t| t.width != w || t.height != h) {
            *slot = Some(self.engine.create_target(w, h));
        }
        let t = slot.as_ref().expect("cible des sorties");
        self.engine.render(t, &nodes);
        Self::read_out(&mut self.engine, t, yuv)
    }

    /// NV12 converti par le GPU pour un encodeur en 4:2:0 8 bits
    /// (`render_convert_texture`) : laissé sur le GPU pour un encodeur qui
    /// l'y prend (comme `OBS_ENCODER_CAP_PASS_TEXTURE`), sinon relu ; RGBA
    /// relu pour les autres. Une texture partagée indisponible (toutes chez
    /// l'encodeur) passe par la relecture.
    fn read_out(engine: &mut obs_video::Engine, t: &obs_video::Texture, yuv: Option<&Yuv>) -> obs_video::Readback {
        #[cfg(windows)]
        if let Some(r) = yuv.filter(|y| y.gpu).and_then(|y| engine.read_start_gpu(t, &y.rows)) {
            return r;
        }
        match yuv.and_then(|y| engine.read_start_nv12(t, &y.rows)) {
            Some(r) => r,
            None => engine.read_start(t),
        }
    }

    /// Image d'une sortie prête ? (`wait` : attendre le GPU) : relue, ou
    /// restée sur le GPU.
    pub fn output_read(&self, r: &obs_video::Readback, wait: bool) -> Option<crate::outputs::Img> {
        #[cfg(windows)]
        if let Some(f) = r.shared() {
            return Some(crate::outputs::Img::Gpu(crate::outputs::GpuImage(f.clone())));
        }
        self.engine.read_finish(r, wait).map(crate::outputs::Img::Cpu)
    }

    /// Image relue d'une sortie (caméra virtuelle, essais).
    pub fn output_bytes(&self, r: &obs_video::Readback, wait: bool) -> Option<std::sync::Arc<Vec<u8>>> {
        self.engine.read_finish(r, wait)
    }

    /// Les encodeurs NVENC ouverts ensuite prennent leurs images sur la
    /// carte de rendu, sans relecture (DX12 seulement).
    pub fn share_with_encoders(&mut self) {
        #[cfg(windows)]
        {
            let dev = self.engine.shared_device();
            if dev.is_some() {
                log::info!("NVENC: frames passed on the GPU (shared D3D11 device, no readback)");
            }
            obs_platform::encode::set_gpu_device(dev);
        }
    }

    /// `obs_render_main_texture` : la vue principale, canal 0 (le
    /// programme) puis les canaux des keyers.
    fn main_nodes(&mut self, l: &Loaded) -> Vec<Node> {
        let mut nodes = self.program_nodes(l);
        nodes.extend(self.keyer_nodes(l, crate::downstream_keyer::MAIN, (l.base.width, l.base.height)));
        nodes
    }

    /// Canaux des keyers d'un canevas de plus (par uuid).
    fn canvas_keyer_nodes(&mut self, l: &Loaded, canvas: &str, size: obs_scene::Canvas) -> Vec<Node> {
        let Some((info, _)) = l.canvas(canvas) else { return Vec::new() };
        let name = info.name.clone();
        self.keyer_nodes(l, &name, (size.width, size.height))
    }

    /// Canaux des keyers et stingers qu'ils ont choisis, pour cette image.
    pub(crate) fn set_keyers(
        &mut self,
        slots: Vec<((String, i64), crate::downstream_keyer::Slot)>,
        stingers: Vec<(String, String, Data)>,
    ) {
        self.keyers = slots;
        self.keyer_stingers = stingers;
    }

    /// `obs_transition_start` d'un stinger de keyer : sa durée fixe.
    pub(crate) fn keyer_stinger_start(&mut self, key: &str, name: &str, settings: &Data) -> u32 {
        self.stinger_begin(key, name, settings, true)
    }

    pub(crate) fn keyer_stinger_stop(&mut self, key: &str) {
        if let Some(st) = self.stingers.get_mut(key) {
            st.stop();
        }
    }

    /// `obs_view_render` des canaux des keyers d'une vue, dans l'ordre des
    /// canaux.
    fn keyer_nodes(&mut self, l: &Loaded, view: &str, size: (u32, u32)) -> Vec<Node> {
        let slots: Vec<((String, i64), crate::downstream_keyer::Slot)> =
            self.keyers.iter().filter(|((v, _), _)| v == view).cloned().collect();
        let mut out = Vec::new();
        for ((_, ch), s) in slots {
            out.extend(self.slot_nodes(l, view, ch, &s, size, 0));
        }
        out
    }

    /// Ce que montre un canal de keyer : sa scène, ou sa transition.
    fn slot_nodes(
        &mut self,
        l: &Loaded,
        view: &str,
        ch: i64,
        s: &crate::downstream_keyer::Slot,
        size: (u32, u32),
        depth: usize,
    ) -> Vec<Node> {
        let a = s.a.as_deref().and_then(|u| self.scene_by_uuid(l, u));
        let Some(n) = &s.next else { return a.unwrap_or_default() };
        let t = s.t(std::time::Instant::now()).min(1.0);
        if n.id == crate::move_transition::ID {
            let k = format!("\u{0}keyer\u{0}{view}\u{0}{ch}\u{0}{:?}", n.start);
            let side = |u: &Option<String>| u.as_deref().map(|u| moves::MoveSrc::Prog(ProgSrc::live(u)));
            return self.move_nodes(
                l,
                depth,
                &n.settings,
                &k,
                t,
                size,
                crate::move_transition::SCALE_MAX_ONLY,
                side(&s.a),
                side(&n.b),
                (false, false),
            );
        }
        let b = n.b.as_deref().and_then(|u| self.scene_by_uuid(l, u));
        self.transition_nodes(l, depth, &n.id, &n.settings, n.stinger.as_deref(), t, size, a, b)
    }

    /// `output_source_video_render` et sa taille : ce que montre le canal
    /// choisi de la vue (le programme pour le canal 0 du canevas
    /// principal), la couleur de secours quand le canal est vide (à la
    /// dernière taille connue), rien quand elle se montre elle-même.
    fn output_source_content(&mut self, l: &Loaded, src: &Source, depth: usize) -> Content {
        let s = &src.settings;
        let view = s.get_string("view").to_owned();
        let ch = s.get_int("channel");
        let c = s.get_int("color") as u32;
        // `vec4_from_rgba` : la couleur telle quelle.
        let color = [
            (c & 0xFF) as f32 / 255.0,
            ((c >> 8) & 0xFF) as f32 / 255.0,
            ((c >> 16) & 0xFF) as f32 / 255.0,
            ((c >> 24) & 0xFF) as f32 / 255.0,
        ];
        let canvas = if view.is_empty() {
            Some((l.base, None))
        } else {
            l.canvases.iter().find(|(i, _)| i.name == view).map(|(i, _)| (i.size, Some(i.uuid.clone())))
        };
        let occupied = |me: &Self| me.keyers.iter().any(|((v, c), slot)| *v == view && *c == ch && slot.occupied());
        // Taille de la source du canal, `None` : canal vide.
        let present: Option<(u32, u32)> = match (&canvas, ch) {
            (None, _) => None,
            (Some((size, _)), 0) => Some((size.width, size.height)),
            (Some((_, None)), 1..=6) => {
                l.globals.iter().any(|(k, _)| *k == crate::model::GLOBAL_AUDIO[ch as usize - 1]).then_some((0, 0))
            }
            (Some((size, _)), _) => occupied(self).then_some((size.width, size.height)),
        };
        let Some(size) = present else {
            let (w, h) = self.out_sizes.get(&src.uuid).copied().unwrap_or((0, 0));
            let solid = Node::Solid {
                xf: Affine2::IDENTITY,
                width: w as f32,
                height: h as f32,
                color,
                blend: Blend::Straight,
                srgb: false,
            };
            return ((w, h), vec![solid]);
        };
        self.out_sizes.insert(src.uuid.clone(), size);
        if self.out_rendering.contains(&src.uuid) || depth >= 16 || size.0 == 0 {
            return (size, Vec::new());
        }
        self.out_rendering.push(src.uuid.clone());
        let nodes = match (canvas.and_then(|(_, u)| u), ch) {
            (None, 0) => self.program_nodes(l),
            (Some(uuid), 0) => self.canvas_nodes(l, &uuid).map(|(_, n)| n).unwrap_or_default(),
            _ => {
                let slot = self.keyers.iter().find(|((v, c), _)| *v == view && *c == ch).map(|(_, s)| s.clone());
                slot.map(|s| self.slot_nodes(l, &view, ch, &s, size, depth + 1)).unwrap_or_default()
            }
        };
        self.out_rendering.retain(|u| *u != src.uuid);
        (size, nodes)
    }

    /// Ce que le programme dessine : la scène au programme ou la transition
    /// en cours, au format du canevas.
    fn program_nodes(&mut self, l: &Loaded) -> Vec<Node> {
        let size = (l.base.width, l.base.height);
        let now = std::time::Instant::now();
        let a_src = self.program.clone().flatten();
        let a = self.prog_nodes(l, &a_src);
        let next = self
            .program_next
            .as_ref()
            .map(|(b, r)| (b.clone(), r.id.clone(), r.settings.clone(), r.time(now), r.stinger.clone(), r.start));
        match next {
            Some((b_src, id, settings, t, _, start)) if id == crate::move_transition::ID => {
                let k = format!("\u{0}programme\u{0}{start:?}");
                self.move_nodes(
                    l,
                    0,
                    &settings,
                    &k,
                    t.min(1.0),
                    size,
                    crate::move_transition::SCALE_MAX_ONLY,
                    a_src.map(moves::MoveSrc::Prog),
                    b_src.map(moves::MoveSrc::Prog),
                    (false, false),
                )
            }
            Some((b_src, id, settings, t, sk, _)) => {
                let b = self.prog_nodes(l, &b_src);
                // Scènes à la taille du canevas : la matrice de la
                // transition est l'identité.
                self.transition_nodes(l, 0, &id, &settings, sk.as_deref(), t.min(1.0), size, a, b)
            }
            None => a.unwrap_or_default(),
        }
    }

    /// Rendu d'une transition en cours, à la taille `size` : son effet
    /// (`obs_transition_video_render`), ou la vidéo du stinger ; un type
    /// inconnu montre B.
    #[allow(clippy::too_many_arguments)]
    fn transition_nodes(
        &mut self,
        l: &Loaded,
        depth: usize,
        id: &str,
        settings: &Data,
        stinger: Option<&str>,
        t: f32,
        size: (u32, u32),
        a: Option<Vec<Node>>,
        b: Option<Vec<Node>>,
    ) -> Vec<Node> {
        if id == STINGER {
            return self.stinger_nodes(stinger, t, size, a, b);
        }
        if id == crate::shader_filter::TRANSITION_ID {
            return self.shader_transition_nodes(l, settings, t, size, a, b, depth);
        }
        match self.transition_fx(id, settings, t) {
            Some(fx) => vec![Node::Transition(Box::new(Transition {
                xf: Affine2::IDENTITY,
                width: size.0,
                height: size.1,
                a,
                b,
                matte: None,
                fx,
            }))],
            None => b.unwrap_or_default(),
        }
    }

    /// `stinger_video_render` : A jusqu'au point de transition puis B, ou A
    /// et B mêlés par le cache de piste ; la vidéo par-dessus, étirée à la
    /// taille de la transition (sa moitié stinger avec un cache côte à côte
    /// ou empilé), sauf en « Masque uniquement ».
    fn stinger_nodes(
        &mut self,
        key: Option<&str>,
        t: f32,
        size: (u32, u32),
        a: Option<Vec<Node>>,
        b: Option<Vec<Node>>,
    ) -> Vec<Node> {
        use crate::stinger::{
            MATTE_LAYOUT_HORIZONTAL, MATTE_LAYOUT_MASK, MATTE_LAYOUT_SEPARATE_FILE, MATTE_LAYOUT_VERTICAL,
        };
        let frame = self.frame;
        let Some(st) = key.and_then(|k| self.stingers.get_mut(k)) else { return b.unwrap_or_default() };
        st.seen = frame;
        let mut slot = self.stinger_tex.get(&st.uuid).copied();
        let media = media_texture(&mut self.engine, &mut self.next_id, "", &st.media, &mut slot);
        if let Some(sl) = slot {
            self.stinger_tex.insert(st.uuid.clone(), sl);
        }
        let (cx, cy) = (size.0 as f32, size.1 as f32);
        let (wf, hf) = (st.matte_width_factor, st.matte_height_factor);
        let (mcx, mcy) = media.map_or((0, 0), |m| m.0);
        let mut out;
        if st.track_matte_enabled {
            let ready = st.media.active && mcx > 0 && mcy > 0;
            if ready {
                st.matte_rendered = true;
                let matte_media = if st.matte_layout == MATTE_LAYOUT_SEPARATE_FILE {
                    match st.matte.as_ref() {
                        Some(m) => {
                            let k = format!("{}\u{0}cache", st.uuid);
                            let mut ms = self.stinger_tex.get(&k).copied();
                            let r = media_texture(&mut self.engine, &mut self.next_id, "", m, &mut ms);
                            if let Some(sl) = ms {
                                self.stinger_tex.insert(k, sl);
                            }
                            r
                        }
                        None => None,
                    }
                } else {
                    media
                };
                // `stinger_matte_render` : le cache (moitié droite ou basse
                // d'un fichier partagé) étiré à la taille de la transition.
                let mut matte = Vec::new();
                if let Some((msize, mtex)) = matte_media {
                    let (matte_cx, matte_cy) = (msize.0 as f32 / wf, msize.1 as f32 / hf);
                    if matte_cx > 0.0 && matte_cy > 0.0 {
                        let (sx, sy) = (cx / matte_cx, cy / matte_cy);
                        let wo = if st.matte_layout == MATTE_LAYOUT_HORIZONTAL { -matte_cx } else { 0.0 };
                        let ho = if st.matte_layout == MATTE_LAYOUT_VERTICAL { -matte_cy } else { 0.0 };
                        let xf = Affine2 { a: sx, d: sy, tx: wo * sx, ty: ho * sy, ..Affine2::IDENTITY };
                        matte.push(media_node(msize, mtex, xf, false));
                    }
                }
                out = vec![Node::Transition(Box::new(Transition {
                    xf: Affine2::IDENTITY,
                    width: size.0,
                    height: size.1,
                    a,
                    b,
                    matte: Some(matte),
                    fx: TransitionFx::StingerMatte { invert: st.invert_matte },
                }))];
            } else {
                out = if st.matte_rendered { b } else { a }.unwrap_or_default();
            }
            if st.matte_layout == MATTE_LAYOUT_MASK {
                return out;
            }
        } else {
            out = if t < st.transition_point { a } else { b }.unwrap_or_default();
        }
        let Some((msize, mtex)) = media.filter(|_| mcx > 0 && mcy > 0) else { return out };
        if st.do_texrender {
            // `stinger_texrender` : la moitié stinger de la vidéo, étirée.
            let k = Affine2 { a: cx / (mcx as f32 / wf), d: cy / (mcy as f32 / hf), ..Affine2::IDENTITY };
            out.push(Node::Layer(Box::new(Layer {
                xf: Affine2::IDENTITY,
                width: size.0,
                height: size.1,
                children: vec![media_node(msize, mtex, k, false)],
                scale: ScaleFilter::Disable,
                output_scale: (1.0, 1.0),
                blend: BlendType::Normal,
                srgb: true,
            })));
        } else {
            let k = Affine2 { a: cx / mcx as f32, d: cy / mcy as f32, ..Affine2::IDENTITY };
            out.push(media_node(msize, mtex, k, true));
        }
        out
    }

    /// Le stinger `key` existe avec ces réglages (créé, ou mis à jour quand
    /// ils changent) ; `audio` : son vers les pistes.
    fn ensure_stinger(&mut self, key: &str, name: &str, settings: &Data, audio: bool) {
        let frame = self.frame;
        if let Some(st) = self.stingers.get_mut(key) {
            if st.settings() != Some(settings) {
                st.update(settings);
            }
            st.seen = frame;
            return;
        }
        let uuid = format!("\u{0}stinger\u{0}{key}");
        let bin = crate::encoder_props::obs_bin_dir();
        let mut st = crate::stinger::Stinger::new(&uuid, name, bin, settings, audio.then_some(self.audio_channels));
        st.seen = frame;
        self.stingers.insert(key.to_owned(), st);
    }

    /// `obs_transition_start` d'un stinger : sa durée fixe.
    fn stinger_begin(&mut self, key: &str, name: &str, settings: &Data, audio: bool) -> u32 {
        self.ensure_stinger(key, name, settings, audio);
        match self.stingers.get_mut(key) {
            Some(st) => {
                st.start();
                st.fixed_ms
            }
            None => 0,
        }
    }

    /// Fin d'une transition (`transition_stop`) : celle d'un stinger
    /// arrête sa vidéo.
    fn end_running(&mut self, r: &Running) {
        if let Some(st) = r.stinger.as_ref().and_then(|k| self.stingers.get_mut(k)) {
            st.stop();
        }
    }

    /// Chaque image : un stinger par transition stinger de la collection et
    /// des éléments (créés au chargement comme dans OBS, image d'attente
    /// prête), ceux des aperçus fermés oubliés, puis leurs vidéos avancent.
    pub fn tick_stingers(&mut self, l: &Loaded, channels: usize) {
        self.audio_channels = channels;
        let mut wanted: Vec<(String, String, Data)> = Vec::new();
        for (name, id, settings) in &l.transition_defs {
            if id == STINGER {
                wanted.push((program_stinger_key(name), name.clone(), settings.clone()));
            }
        }
        for (src, scene) in &l.scenes {
            for item in &scene.items {
                for (show, tr) in [(true, &item.show_transition), (false, &item.hide_transition)] {
                    if let Some(r) = &tr.transition
                        && r.id == STINGER
                    {
                        wanted.push((item_stinger_key(&src.uuid, item.id, show), r.name.clone(), r.settings.clone()));
                    }
                }
            }
        }
        wanted.extend(self.keyer_stingers.iter().cloned());
        for (k, name, settings) in &wanted {
            self.ensure_stinger(k, name, settings, true);
        }
        // Un stinger de keyer qui joue encore reste.
        let playing: Vec<String> =
            self.keyers.iter().filter_map(|(_, s)| s.next.as_ref().and_then(|n| n.stinger.clone())).collect();
        wanted.extend(playing.into_iter().map(|k| (k, String::new(), Data::new())));
        let frame = self.frame;
        let gone: Vec<String> = self
            .stingers
            .iter()
            .filter(
                |(k, st)| {
                    if k.starts_with("p\u{0}") { st.seen + 2 < frame } else { !wanted.iter().any(|w| &w.0 == *k) }
                },
            )
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            if let Some(st) = self.stingers.remove(&k) {
                let ids: Vec<TexId> = [st.uuid.clone(), format!("{}\u{0}cache", st.uuid)]
                    .iter()
                    .filter_map(|u| self.stinger_tex.remove(u))
                    .map(|(id, _)| id)
                    .collect();
                if !ids.is_empty() {
                    self.engine.retain_textures(|t| !ids.contains(&t));
                }
            }
        }
        for st in self.stingers.values_mut() {
            st.tick();
        }
    }

    /// « Prévisualiser la transition » d'un stinger : sa durée fixe.
    pub fn preview_stinger_start(&mut self, key: &str, settings: &Data) -> u32 {
        self.stinger_begin(&preview_stinger_key(key), "Aperçu", settings, false)
    }

    /// Fin de l'aperçu d'un stinger.
    pub fn preview_stinger_stop(&mut self, key: &str) {
        if let Some(st) = self.stingers.get_mut(&preview_stinger_key(key)) {
            st.stop();
        }
    }

    /// Son des stingers vers les pistes : (uuid, écouté, en cours).
    pub fn stinger_audio(&self) -> Vec<(String, bool, bool)> {
        self.stingers
            .values()
            .filter(|s| s.has_audio())
            .map(|s| (s.uuid.clone(), s.monitoring, s.transitioning))
            .collect()
    }

    /// `obs_transition_audio_render` du programme : la scène A, et pendant
    /// une transition la scène B avec les coefficients de A et de B ;
    /// `None` tant que rien n'est au programme.
    pub fn program_audio(&self) -> Option<ProgramAudio> {
        let a = self.program.as_ref()?.as_ref().map(|p| p.uuid.clone());
        let b = self.program_next.as_ref().map(|(b, r)| {
            let t = r.time(std::time::Instant::now()).min(1.0);
            let mix = match r.stinger.as_ref().and_then(|k| self.stingers.get(k)) {
                Some(st) => (st.mix_a(t), st.mix_b(t)),
                None => audio_mix(&r.id, &r.settings, t),
            };
            (b.as_ref().map(|p| p.uuid.clone()), mix.0, mix.1)
        });
        // Canaux des keyers du canevas principal (`audio_callback` de
        // chaque canal de la vue).
        let now = std::time::Instant::now();
        let mut keyers = Vec::new();
        for ((v, _), s) in &self.keyers {
            if !v.is_empty() {
                continue;
            }
            match &s.next {
                None => keyers.push((s.a.clone(), 1.0)),
                Some(n) => {
                    let t = s.t(now).min(1.0);
                    let (ma, mb) = match n.stinger.as_ref().and_then(|k| self.stingers.get(k)) {
                        Some(st) => (st.mix_a(t), st.mix_b(t)),
                        None => audio_mix(&n.id, &n.settings, t),
                    };
                    keyers.push((s.a.clone(), ma));
                    keyers.push((n.b.clone(), mb));
                }
            }
        }
        Some(ProgramAudio { a, b, keyers })
    }

    /// Oublie ce qui est au programme, les transitions et les visibilités
    /// (collection ouverte) : la prochaine scène s'affiche sans transition.
    pub fn reset_program(&mut self) {
        self.program = None;
        if let Some((_, r)) = self.program_next.take() {
            self.end_running(&r);
        }
        self.item_vis.clear();
        for (_, (_, r)) in std::mem::take(&mut self.item_trans) {
            self.end_running(&r);
        }
    }

    /// Ce que vise le programme : B pendant une transition, sinon A ;
    /// `None` tant que rien n'y est passé, `Some(None)` : le noir.
    pub fn program_target(&self) -> Option<Option<&str>> {
        match &self.program_next {
            Some((b, _)) => Some(b.as_ref().map(|p| p.uuid.as_str())),
            None => self.program.as_ref().map(|a| a.as_ref().map(|p| p.uuid.as_str())),
        }
    }

    /// Scène au programme (A), hors transition en cours.
    pub fn program_shown(&self) -> Option<&str> {
        self.program.as_ref()?.as_ref().map(|p| p.uuid.as_str())
    }

    /// Transition de programme en cours (`0 < t < 1`).
    /// Type et durée de la transition du programme en cours.
    #[cfg(test)]
    pub(crate) fn program_transition(&self) -> Option<(String, std::time::Duration)> {
        self.program_next.as_ref().map(|(_, r)| (r.id.clone(), r.duration))
    }

    pub fn program_transitioning(&self) -> bool {
        self.program_next.as_ref().is_some_and(|(_, r)| {
            let t = r.time(std::time::Instant::now());
            t > 0.0 && t < 1.0
        })
    }

    /// `obs_transition_get_time` de la transition du programme : 1 quand
    /// aucune n'est en cours.
    pub fn program_cursor(&self) -> f32 {
        self.program_next.as_ref().map_or(1.0, |(_, r)| r.time(std::time::Instant::now()))
    }

    /// `obs_transition_start` (mode automatique) vers `to` avec la
    /// transition `how` (type, réglages, durée) ; sans `how`, avec une
    /// coupure, ou au premier passage, `obs_transition_set`. Une transition
    /// en cours finit d'abord sur B.
    pub fn set_program(&mut self, to: Option<ProgSrc>, how: Option<(&str, &Data, u32, &str)>) {
        let prev = self.program_next.take().map(|(b, r)| {
            self.program = Some(b);
            r
        });
        let Some(a) = &self.program else {
            self.program = Some(to);
            return;
        };
        let same_target = ProgSrc::same(a, &to);
        // Le même stinger relancé repart du début (`transitioning`) ;
        // remplacé par une autre transition, ou sans nouvelle transition,
        // il s'arrête.
        let restarts = match (&prev, how) {
            (Some(p), Some((id, _, _, name))) if id == STINGER && !same_target => {
                p.stinger.as_deref() == Some(program_stinger_key(name).as_str())
            }
            _ => false,
        };
        if let Some(p) = &prev
            && !restarts
        {
            self.end_running(p);
        }
        if same_target {
            return;
        }
        match how {
            Some((id, settings, _, name)) if id == STINGER => {
                let key = program_stinger_key(name);
                let ms = self.stinger_begin(&key, name, settings, true);
                let mut r = Running::new(id, settings, ms);
                r.stinger = Some(key);
                self.program_next = Some((to, r));
            }
            Some((id, settings, ms, _)) if !instant(id) => {
                self.program_next = Some((to, Running::new(id, settings, ms)));
            }
            _ => self.program = Some(to),
        }
    }

    /// `obs_transition_start` en mode manuel (barre en T) : la valeur part
    /// de 0, la cible suit la barre.
    pub fn start_manual(&mut self, to: Option<ProgSrc>, id: &str, settings: &Data) {
        if let Some((b, r)) = self.program_next.take() {
            self.program = Some(b);
            self.end_running(&r);
        }
        if self.program.as_ref().is_some_and(|a| ProgSrc::same(a, &to)) {
            return;
        }
        if self.program.is_none() {
            self.program = Some(None);
        }
        let mut r = Running::new(id, settings, 0);
        r.manual = Some((0.0, 0.0, std::time::Instant::now()));
        self.program_next = Some((to, r));
    }

    /// `obs_transition_set_manual_time` : 0 annule (A reste), 1 finit.
    pub fn set_manual_time(&mut self, t: f32) {
        let manual = self.program_next.as_ref().is_some_and(|(_, r)| r.manual.is_some());
        if !manual {
            return;
        }
        if t == 0.0 {
            self.program_next = None;
            return;
        }
        if let Some((_, r)) = self.program_next.as_mut()
            && let Some((_, target, _)) = r.manual.as_mut()
        {
            *target = t;
        }
    }

    /// Chaque image : un élément dont la visibilité a changé lance sa
    /// transition d'affichage ou de masquage (`obs_sceneitem_set_visible`
    /// → `obs_sceneitem_do_transition`), et celles des éléments visibles
    /// d'un groupe (`group_item_transition`).
    pub fn watch_items(&mut self, l: &Loaded) {
        let mut started: Vec<(String, i64, bool)> = Vec::new();
        for (src, scene) in &l.scenes {
            for item in &scene.items {
                let key = (src.uuid.clone(), item.id);
                let prev = self.item_vis.insert(key, item.visible);
                if prev != Some(!item.visible) {
                    continue;
                }
                started.push((src.uuid.clone(), item.id, item.visible));
                if item.is_group
                    && let Some(g) = l.source(&item.source_uuid)
                    && let Some((gs, group)) = l.scene_or_group(&g.name)
                {
                    for child in group.items.iter().filter(|c| c.visible) {
                        started.push((gs.uuid.clone(), child.id, item.visible));
                    }
                }
            }
        }
        for (scene_uuid, id, visible) in started {
            let key = (scene_uuid.clone(), id);
            // `obs_transition_force_stop` des deux transitions.
            if let Some((_, r)) = self.item_trans.remove(&key) {
                self.end_running(&r);
            }
            for show in [true, false] {
                if let Some(st) = self.stingers.get_mut(&item_stinger_key(&scene_uuid, id, show)) {
                    st.stop();
                }
            }
            let Some(item) = l
                .scenes
                .iter()
                .find(|(s, _)| s.uuid == scene_uuid)
                .and_then(|(_, sc)| sc.items.iter().find(|i| i.id == id))
            else {
                continue;
            };
            let tr = if visible { &item.show_transition } else { &item.hide_transition };
            let Some(r) = &tr.transition else { continue };
            if instant(&r.id) {
                continue;
            }
            let ms = if tr.duration == 0 { 300 } else { tr.duration };
            let (rid, rs, rname) = (r.id.clone(), r.settings.clone(), r.name.clone());
            let mut run = Running::new(&rid, &rs, ms);
            if rid == STINGER {
                let k = item_stinger_key(&scene_uuid, id, visible);
                let fixed = self.stinger_begin(&k, &rname, &rs, true);
                run.duration = std::time::Duration::from_millis(u64::from(fixed));
                run.stinger = Some(k);
            }
            self.item_trans.insert(key, (visible, run));
        }
    }

    /// Aperçu d'une transition (`OBSBasicProperties`) : scènes A et B
    /// (`CreateTransitionScene` : fond de couleur et lettre en Arial gras),
    /// `shown_b` la scène affichée, `t` le temps d'une transition en cours
    /// vers l'autre.
    #[allow(clippy::too_many_arguments)]
    pub fn transition_preview(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        base: Canvas,
        id: &str,
        settings: &Data,
        shown_b: bool,
        t: Option<f32>,
    ) -> Option<(egui::TextureId, (u32, u32))> {
        let pl = match self.preview.take() {
            Some(p) if p.base == base => p,
            _ => preview_scenes(base),
        };
        let size = (base.width, base.height);
        if id == crate::move_transition::ID {
            let (fa, fb) = if shown_b { (PREVIEW_B, PREVIEW_A) } else { (PREVIEW_A, PREVIEW_B) };
            let (fa, fb) = (moves::MoveSrc::Prog(ProgSrc::live(fa)), moves::MoveSrc::Prog(ProgSrc::live(fb)));
            let k = format!("\u{0}apercu\u{0}{key}\u{0}{shown_b}");
            let nodes = self.move_nodes(
                &pl,
                0,
                settings,
                &k,
                t.unwrap_or(-1.0),
                size,
                crate::move_transition::SCALE_MAX_ONLY,
                Some(fa),
                Some(fb),
                (false, false),
            );
            self.preview = Some(pl);
            return Some((self.draw(ctx, key, size, &nodes)?, size));
        }
        let a = self.scene_by_uuid(&pl, PREVIEW_A).unwrap_or_default();
        let b = self.scene_by_uuid(&pl, PREVIEW_B).unwrap_or_default();
        let (from, to) = if shown_b { (b, a) } else { (a, b) };
        let nodes = if id == STINGER {
            let pk = preview_stinger_key(key);
            self.ensure_stinger(&pk, "Aperçu", settings, false);
            match t {
                Some(t) => self.transition_nodes(&pl, 0, id, settings, Some(&pk), t, size, Some(from), Some(to)),
                None => from,
            }
        } else if id == crate::shader_filter::TRANSITION_ID {
            match t {
                Some(t) => self.shader_transition_nodes(&pl, settings, t, size, Some(from), Some(to), 0),
                None => from,
            }
        } else {
            match t.and_then(|t| self.transition_fx(id, settings, t)) {
                Some(fx) => vec![Node::Transition(Box::new(Transition {
                    xf: Affine2::IDENTITY,
                    width: size.0,
                    height: size.1,
                    a: Some(from),
                    b: Some(to),
                    matte: None,
                    fx,
                }))],
                None => from,
            }
        };
        self.preview = Some(pl);
        Some((self.draw(ctx, key, size, &nodes)?, size))
    }

    /// Image de luma `luma_wipes/<name>`, en `GS_IMAGE_ALPHA_STRAIGHT`.
    fn luma(&mut self, name: &str) -> Option<TexId> {
        if let Some(id) = self.lumas.get(name) {
            return Some(*id);
        }
        let (_, bytes) = LUMA_FILES.iter().find(|(f, _)| *f == name)?;
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();
        let id = self.next_id;
        self.next_id += 1;
        self.engine.upload(id, img.width(), img.height(), img.as_raw());
        self.lumas.insert(name.to_owned(), id);
        Some(id)
    }

    /// Effet de la transition `id` au temps `t`, réglages complétés de
    /// leurs valeurs par défaut (`*_update` d'obs-transitions).
    fn transition_fx(&mut self, id: &str, settings: &Data, t: f32) -> Option<TransitionFx> {
        let mut s = settings.clone();
        crate::props_transitions::defaults(id, &mut s);
        // `slide_update`, `swipe_update`
        let dir = match s.get_string("direction") {
            "right" => (-1.0, 0.0),
            "up" => (0.0, 1.0),
            "down" => (0.0, -1.0),
            _ => (1.0, 0.0),
        };
        Some(match id {
            "fade_transition" => TransitionFx::Fade { t },
            "slide_transition" => TransitionFx::Slide { dir, t },
            "swipe_transition" => TransitionFx::Swipe { dir, swipe_in: s.get_bool("swipe_in"), t },
            "fade_to_color_transition" => TransitionFx::FadeToColor {
                color: s.get_int("color") as u32,
                switch_point: s.get_int("switch_point") as f32 / 100.0,
                t,
            },
            "wipe_transition" => TransitionFx::LumaWipe {
                image: self.luma(s.get_string("luma_image"))?,
                invert: s.get_bool("luma_invert"),
                softness: s.get_double("luma_softness") as f32,
                t,
            },
            _ => return None,
        })
    }

    /// Une source seule, à sa taille (projecteur de source, aperçu des
    /// propriétés et des filtres).
    pub fn source(&mut self, ctx: &egui::Context, l: &Loaded, src: &Source) -> Option<(egui::TextureId, (u32, u32))> {
        let (size, nodes) = self.content(l, src, 0)?;
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let id = self.draw(ctx, &format!("source:{}", src.uuid), size, &nodes)?;
        Some((id, size))
    }

    /// Vignette d'une source (`ScreenshotObj` des vignettes d'OBS) : image
    /// ajustée et centrée dans 320 × 180 (`GetScaleAndCenterPos`), fond
    /// transparent. `refresh` : nouveau rendu ; sinon la dernière image
    /// rendue, si elle existe encore.
    pub fn thumbnail(
        &mut self,
        ctx: &egui::Context,
        l: &Loaded,
        src: &Source,
        refresh: bool,
    ) -> Option<egui::TextureId> {
        use crate::source_select::{THUMB_H, THUMB_W, scale_and_center};
        let key = format!("thumb:{}", src.uuid);
        if !refresh {
            let t = self.targets.get(&key)?;
            return t.egui.or(t.handle.as_ref().map(|h| h.id()));
        }
        let ((w, h), nodes) = self.content(l, src, 0)?;
        if w == 0 || h == 0 {
            return None;
        }
        let (x, y, scale) = scale_and_center((w, h), (THUMB_W, THUMB_H));
        // `gs_ortho(0, cx, 0, cy)` dans le cadre `scaledWidth` × `scaledHeight`.
        let (sw, sh) = ((scale * w as f32) as i32, (scale * h as f32) as i32);
        let m =
            Affine2 { a: sw as f32 / w as f32, b: 0.0, c: 0.0, d: sh as f32 / h as f32, tx: x as f32, ty: y as f32 };
        self.draw(ctx, &key, (THUMB_W, THUMB_H), &transformed(nodes, &m))
    }

    /// Rend `nodes` dans la cible `key` de taille `size`.
    fn draw(&mut self, ctx: &egui::Context, key: &str, size: (u32, u32), nodes: &[Node]) -> Option<egui::TextureId> {
        let (w, h) = (size.0.max(1), size.1.max(1));
        let resized = self.targets.get(key).is_none_or(|t| t.tex.width != w || t.tex.height != h);
        if resized {
            let tex = self.engine.create_target(w, h);
            let egui = self.render_state.as_ref().map(|rs| {
                rs.renderer.write().register_native_texture(&rs.device, &tex.raw_view, eframe::wgpu::FilterMode::Linear)
            });
            if let Some(old) = self.targets.insert(key.to_owned(), Target { tex, egui, handle: None, frame: 0 })
                && let (Some(id), Some(rs)) = (old.egui, &self.render_state)
            {
                rs.renderer.write().free_texture(&id);
            }
        }
        let t = self.targets.get_mut(key)?;
        t.frame = self.frame;
        self.engine.render(&t.tex, nodes);
        if let Some(id) = t.egui {
            return Some(id);
        }
        // Interface en OpenGL : l'image est relue et confiée à egui.
        let rgba = self.engine.read(&t.tex);
        let img = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &rgba);
        match &mut t.handle {
            Some(hd) => hd.set(img, egui::TextureOptions::LINEAR),
            None => t.handle = Some(ctx.load_texture(format!("video-{key}"), img, egui::TextureOptions::LINEAR)),
        }
        t.handle.as_ref().map(|h| h.id())
    }

    /// Dernière image où une cible a été rendue (essais).
    #[cfg(test)]
    pub(crate) fn last_render(&self) -> u64 {
        self.targets.values().map(|t| t.frame).max().unwrap_or(0)
    }

    /// Cible déjà rendue à cette image.
    fn fresh(&self, key: &str) -> Option<egui::TextureId> {
        let t = self.targets.get(key).filter(|t| t.frame == self.frame)?;
        t.egui.or(t.handle.as_ref().map(|h| h.id()))
    }

    /// Oublie les cibles des scènes qui n'existent plus.
    pub fn retain_scenes(&mut self, keep: impl Fn(&str) -> bool) {
        let gone: Vec<String> = self.targets.keys().filter(|k| !keep(k)).cloned().collect();
        for k in gone {
            if let Some(t) = self.targets.remove(&k)
                && let (Some(id), Some(rs)) = (t.egui, &self.render_state)
            {
                rs.renderer.write().free_texture(&id);
            }
        }
    }

    /// `ss_update` d'un diaporama, réglages complétés des valeurs par
    /// défaut d'OBS.
    fn update_slideshow(&mut self, l: &Loaded, src: &Source, now: std::time::Instant) {
        let mut s = src.settings.clone();
        crate::props::defaults("slideshow_v2", (l.base.width, l.base.height), &mut s);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_secs() as u32 ^ d.subsec_nanos());
        let ss = self.slides.entry(src.uuid.clone()).or_insert_with(|| crate::slideshow::SlideShow::new(seed));
        if ss.settings.as_ref() != Some(&s) {
            ss.update(&s, now);
        }
    }

    /// Sources actives (au programme, `obs_source_activate`) : celles des
    /// éléments visibles de la scène au programme et, pendant une
    /// transition, de celle qui arrive ; scènes imbriquées et groupes
    /// compris.
    fn active_sources(&self, l: &Loaded) -> std::collections::HashSet<String> {
        type Clones = HashMap<String, (String, bool)>;
        fn add(l: &Loaded, src: &Source, clones: &Clones, depth: usize, out: &mut std::collections::HashSet<String>) {
            if !out.insert(src.uuid.clone()) || depth >= 16 {
                return;
            }
            if src.is_scene()
                && let Some((_, sc)) = l.scene_or_group(&src.name)
            {
                walk(l, sc, None, clones, depth + 1, out);
            }
            // `source_clone_activate` : « Clone actif » active la cible.
            if let Some((t, true)) = clones.get(&src.uuid)
                && let Some(ts) = any_source(l, t)
            {
                add(l, ts, clones, depth + 1, out);
            }
        }
        fn walk(
            l: &Loaded,
            scene: &Scene,
            over: Option<&HashMap<String, Source>>,
            clones: &Clones,
            depth: usize,
            out: &mut std::collections::HashSet<String>,
        ) {
            for item in scene.items.iter().filter(|i| i.visible) {
                let Some(src) = over.and_then(|m| m.get(&item.source_uuid)).or_else(|| l.source(&item.source_uuid))
                else {
                    continue;
                };
                add(l, src, clones, depth, out);
            }
        }
        let clones = self.clone_targets();
        let mut out = std::collections::HashSet::new();
        let roots = self.program.iter().flatten().chain(self.program_next.iter().filter_map(|(b, _)| b.as_ref()));
        for p in roots {
            match &p.dup {
                Some(d) => walk(l, &d.scene, d.sources.as_ref(), &clones, 0, &mut out),
                None => {
                    if let Some((_, sc)) = l.scenes.iter().find(|(s, _)| s.uuid == p.uuid) {
                        out.insert(p.uuid.clone());
                        walk(l, sc, None, &clones, 0, &mut out);
                    }
                }
            }
        }
        // Canaux des keyers (`obs_set_output_source` active la source).
        for (_, s) in &self.keyers {
            for u in s.a.iter().chain(s.next.iter().filter_map(|n| n.b.as_ref())) {
                if let Some((_, sc)) = l.scenes.iter().find(|(x, _)| x.uuid == *u) {
                    out.insert(u.clone());
                    walk(l, sc, None, &clones, 0, &mut out);
                }
            }
        }
        // Canevas de plus qui activent leurs sources (`ACTIVATE`) : la scène
        // qu'ils sortent.
        for (info, names) in &l.canvases {
            if info.flags & obs_scene::canvas_flags::ACTIVATE == 0 {
                continue;
            }
            let name = if names.contains(&info.current_scene) { Some(&info.current_scene) } else { names.first() };
            if let Some((s, sc)) = name.and_then(|n| l.scene(n)) {
                out.insert(s.uuid.clone());
                walk(l, sc, None, &clones, 0, &mut out);
            }
        }
        out
    }

    /// Chaque image (`tick_sources`) : chaque diaporama suit ses réglages,
    /// son activation, avance (`ss_video_tick`), décode d'avance la
    /// diapositive suivante et libère celles qui sortent de ses tampons.
    pub fn tick_slideshows(&mut self, l: &Loaded) {
        let now = std::time::Instant::now();
        let shows: Vec<Source> = l.sources.iter().filter(|s| s.id == "slideshow").cloned().collect();
        let gone: Vec<String> = self.slides.keys().filter(|k| !shows.iter().any(|s| &s.uuid == *k)).cloned().collect();
        for k in gone {
            self.slides.remove(&k);
            let prefix = slide_prefix(&k);
            self.drop_images(|key| key.starts_with(&prefix));
        }
        if shows.is_empty() {
            return;
        }
        let active = self.active_sources(l);
        for src in &shows {
            self.update_slideshow(l, src, now);
            let Some(ss) = self.slides.get_mut(&src.uuid) else { continue };
            ss.set_active(active.contains(&src.uuid));
            ss.tick(now);
            let wanted: Vec<String> = ss.wanted().into_iter().map(str::to_owned).collect();
            let upcoming = ss.upcoming().map(str::to_owned);
            let prefix = slide_prefix(&src.uuid);
            self.drop_images(|key| key.starts_with(&prefix) && !wanted.iter().any(|w| key[prefix.len()..] == **w));
            if let Some(p) = upcoming {
                let _ = self.image(&slide_source(&src.uuid, &p));
            }
        }
    }

    /// Chaque image : chaque source média suit ses réglages (valeurs par
    /// défaut d'OBS comprises), son activation au programme
    /// (`ffmpeg_source_activate` / `_deactivate`) et sa fin de lecture
    /// (`ffmpeg_source_tick`).
    pub fn tick_media(&mut self, l: &Loaded) {
        let list: Vec<&Source> =
            l.sources.iter().filter(|s| matches!(s.id.as_str(), "ffmpeg_source" | "vlc_source")).collect();
        let gone: Vec<String> = self.media.keys().filter(|k| !list.iter().any(|s| &s.uuid == *k)).cloned().collect();
        for k in gone {
            if let Some(slot) = self.media.remove(&k)
                && let Some((id, _)) = slot.tex
            {
                self.engine.retain_textures(|t| t != id);
            }
            crate::media::forget(&k);
        }
        if list.is_empty() {
            return;
        }
        let active = self.active_sources(l);
        let frame = self.frame;
        let bin = crate::encoder_props::obs_bin_dir();
        for src in list {
            let mut s = src.settings.clone();
            let vlc = src.id == "vlc_source";
            if vlc {
                crate::vlc_source::defaults(&mut s);
            } else {
                crate::props::defaults("ffmpeg_source", (l.base.width, l.base.height), &mut s);
            }
            let slot = self.media.entry(src.uuid.clone()).or_insert_with(|| MediaSlot {
                src: crate::media::MediaSource::new(&src.uuid, &src.name, bin.clone()),
                playlist: vlc.then(Default::default),
                tex: None,
                seen: 0,
            });
            let is_active = active.contains(&src.uuid);
            slot.src.showing = is_active || slot.seen + 1 >= frame;
            slot.src.rename(&src.name);
            if let Some(pl) = &mut slot.playlist {
                pl.showing = slot.src.showing;
                if pl.settings() != Some(&s) {
                    pl.update(&mut slot.src, &s);
                }
                if is_active != pl.active {
                    pl.active = is_active;
                    if is_active {
                        pl.activate(&mut slot.src);
                    } else {
                        pl.deactivate(&mut slot.src);
                    }
                }
                slot.src.tick();
                pl.tick(&mut slot.src);
                continue;
            }
            if slot.src.settings() != Some(&s) {
                slot.src.update(&s);
            }
            if is_active != slot.src.active {
                slot.src.active = is_active;
                if is_active {
                    slot.src.activate();
                } else {
                    slot.src.deactivate();
                }
            }
            slot.src.tick();
        }
    }

    /// Chaque image : chaque capture d'écran suit ses réglages et
    /// `duplicator_capture_tick` (duplication ouverte tant qu'elle est
    /// affichée, réessayée toutes les 3 s, curseur).
    pub fn tick_screens(&mut self, l: &Loaded) {
        let list: Vec<&Source> = l.sources.iter().filter(|s| s.id == "monitor_capture").collect();
        let gone: Vec<String> = self.screens.keys().filter(|k| !list.iter().any(|s| &s.uuid == *k)).cloned().collect();
        for k in gone {
            if let Some(slot) = self.screens.remove(&k) {
                let ids: Vec<TexId> = [slot.tex, slot.cursor_tex].into_iter().flatten().map(|(id, _)| id).collect();
                self.engine.retain_textures(|t| !ids.contains(&t));
            }
        }
        if list.is_empty() {
            return;
        }
        let active = self.active_sources(l);
        let frame = self.frame;
        let now = std::time::Instant::now();
        for src in list {
            let mut s = src.settings.clone();
            crate::props::defaults("monitor_capture", (l.base.width, l.base.height), &mut s);
            let slot = self.screens.entry(src.uuid.clone()).or_default();
            slot.min_interval_hns = obs_platform::wgc::min_interval_hns(self.fps.0, self.fps.1);
            let seconds = slot.last_tick.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
            slot.last_tick = Some(now);
            if slot.settings.as_ref() != Some(&s) {
                slot.update(&s);
            }
            let showing = active.contains(&src.uuid) || slot.seen + 1 >= frame;
            slot.tick(showing, seconds);
        }
    }

    /// Chaque image : chaque capture de fenêtre suit ses réglages et
    /// `wc_tick` (fenêtre cherchée chaque seconde, taille vérifiée toutes
    /// les 0,2 s, curseur caché quand un autre processus a le premier
    /// plan).
    pub fn tick_windows(&mut self, l: &Loaded) {
        let list: Vec<&Source> = l.sources.iter().filter(|s| s.id == "window_capture").collect();
        let gone: Vec<String> = self.windows.keys().filter(|k| !list.iter().any(|s| &s.uuid == *k)).cloned().collect();
        for k in gone {
            if let Some(slot) = self.windows.remove(&k) {
                let ids: Vec<TexId> = [slot.tex, slot.wgc_tex].into_iter().flatten().map(|(id, _)| id).collect();
                self.engine.retain_textures(|t| !ids.contains(&t));
            }
        }
        if list.is_empty() {
            return;
        }
        let active = self.active_sources(l);
        let frame = self.frame;
        let now = std::time::Instant::now();
        for src in list {
            let mut s = src.settings.clone();
            crate::props::defaults("window_capture", (l.base.width, l.base.height), &mut s);
            let slot = self.windows.entry(src.uuid.clone()).or_default();
            slot.min_interval_hns = obs_platform::wgc::min_interval_hns(self.fps.0, self.fps.1);
            let seconds = slot.last_tick.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
            slot.last_tick = Some(now);
            if slot.settings.as_ref() != Some(&s) {
                slot.update(&s);
            }
            let showing = active.contains(&src.uuid) || slot.seen + 1 >= frame;
            slot.tick(showing, seconds);
        }
    }

    /// Chaque image : chaque capture de jeu suit ses réglages et
    /// `game_capture_tick` (accroche, copie de l'image, curseur).
    pub fn tick_games(&mut self, l: &Loaded) {
        let list: Vec<&Source> = l.sources.iter().filter(|s| s.id == "game_capture").collect();
        let gone: Vec<String> = self.games.keys().filter(|k| !list.iter().any(|s| &s.uuid == *k)).cloned().collect();
        for k in gone {
            if let Some(slot) = self.games.remove(&k) {
                crate::audio::game_audio_window(&k, None);
                let ids: Vec<TexId> = [slot.tex, slot.cursor_tex].into_iter().flatten().map(|(id, _)| id).collect();
                self.engine.retain_textures(|t| !ids.contains(&t));
            }
        }
        if list.is_empty() {
            return;
        }
        let active = self.active_sources(l);
        let frame = self.frame;
        let fps = self.fps;
        let now = std::time::Instant::now();
        for src in list {
            let mut s = src.settings.clone();
            crate::props::defaults("game_capture", (l.base.width, l.base.height), &mut s);
            let slot = self.games.entry(src.uuid.clone()).or_insert_with(|| GameSlot {
                cap: obs_platform::gamecap::GameCapture::new(&src.name, win_capture_files()),
                settings: None,
                last_tick: None,
                audio_window: None,
                tex: None,
                cursor_tex: None,
                seen: 0,
            });
            slot.cap.set_name(&src.name);
            if slot.settings.as_ref() != Some(&s) {
                slot.cap.update(game_config(&s));
                slot.settings = Some(s);
                // `setup_audio_source` : le son revient aux réglages.
                slot.audio_window = None;
                crate::audio::game_audio_window(&src.uuid, None);
            }
            let seconds = slot.last_tick.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
            slot.last_tick = Some(now);
            let showing = active.contains(&src.uuid) || slot.seen + 1 >= frame;
            slot.cap.tick(showing, seconds, fps);
            // Signaux `hooked` / `unhooked` : le son suit la fenêtre
            // accrochée (`reconfigure_audio_source`).
            let hooked = slot.cap.hooked().map(|h| h.window);
            if hooked != slot.audio_window && (hooked.is_some() || slot.audio_window.is_some()) {
                let encoded = match slot.cap.hooked() {
                    Some(h) => obs_platform::capture::WindowInfo {
                        title: h.title.clone(),
                        class: h.class.clone(),
                        exe: h.executable.clone(),
                    }
                    .encoded(),
                    None => obs_platform::capture::WindowInfo::default().encoded(),
                };
                crate::audio::game_audio_window(&src.uuid, Some(encoded));
                slot.audio_window = hooked;
            }
        }
    }

    /// Raccourcis « Capturer la fenêtre au premier plan » / « Arrêter la
    /// capture ».
    pub fn game_hotkey(&mut self, uuid: &str, start: bool, foreground: isize) {
        if let Some(slot) = self.games.get_mut(uuid) {
            if start {
                slot.cap.hotkey_start(foreground);
            } else {
                slot.cap.hotkey_stop();
            }
        }
    }

    /// Fenêtre accrochée d'une capture de jeu (`get_hooked`).
    pub(crate) fn game_hooked(&self, uuid: &str) -> Option<obs_platform::gamecap::Hooked> {
        self.games.get(uuid)?.cap.hooked().cloned()
    }

    /// `game_capture_render` : l'image du jeu (opaque sans « Permettre la
    /// transparence »), puis le curseur.
    fn game_content(&mut self, uuid: &str) -> Content {
        let frame = self.frame;
        let sdr_white = self.sdr_white;
        let Some(slot) = self.games.get_mut(uuid) else { return ((0, 0), Vec::new()) };
        slot.seen = frame;
        let size = slot.cap.size();
        let Some((serial, f)) = slot.cap.frame() else { return (size, Vec::new()) };
        let id = Self::screen_texture(&mut self.engine, &mut self.next_id, &mut slot.tex, serial, &f);
        let (multiplier, tonemap) = obs_platform::screen::render_params(slot.cap.color_space(), false, 80.0, sdr_white);
        let mut nodes = vec![Node::Opaque {
            xf: Affine2::IDENTITY,
            width: f.width as f32,
            height: f.height as f32,
            tex: id,
            multiplier,
            tonemap,
            opaque: !slot.cap.config().allow_transparency,
        }];
        if slot.cap.cursor_shown()
            && let Some((x, y)) = slot.cap.cursor_pos()
            && let Some((w, h, px)) = slot.cap.cursor.image.as_ref()
        {
            let serial = slot.cap.cursor.serial;
            let id = match slot.cursor_tex {
                Some((id, s)) if s == serial => id,
                other => {
                    let id = other.map_or_else(
                        || {
                            self.next_id += 1;
                            self.next_id - 1
                        },
                        |(id, _)| id,
                    );
                    self.engine.upload(id, *w, *h, px);
                    slot.cursor_tex = Some((id, serial));
                    id
                }
            };
            nodes.push(Node::Texture {
                xf: Affine2 { tx: x as f32, ty: y as f32, ..Affine2::IDENTITY },
                width: *w as f32,
                height: *h as f32,
                tex: id,
                blend: if slot.cap.cursor.monochrome { Blend::InvDstColor } else { Blend::Straight },
                srgb: true,
                point: false,
            });
        }
        (size, nodes)
    }

    /// Chaque image : chaque source navigateur suit ses réglages
    /// (`Update`), son affichage et son activité (`show` / `hide`,
    /// `activate` / `deactivate`), puis `Tick`. Le moteur démarre avec la
    /// première source (`obs_browser_initialize`).
    pub fn tick_browsers(&mut self, l: &Loaded, init: &obs_platform::cef::InitConfig) {
        let list: Vec<&Source> = l.sources.iter().filter(|s| s.id == "browser_source").collect();
        let gone: Vec<String> = self.browsers.keys().filter(|k| !list.iter().any(|s| &s.uuid == *k)).cloned().collect();
        for k in gone {
            if let Some(slot) = self.browsers.remove(&k)
                && let Some((id, _)) = slot.tex
            {
                self.engine.retain_textures(|t| t != id);
            }
        }
        if list.is_empty() || !obs_platform::cef::initialize(init) {
            return;
        }
        let active = self.active_sources(l);
        let frame = self.frame;
        let fps = f64::from(self.fps.0) / f64::from(self.fps.1.max(1));
        for src in list {
            let mut s = src.settings.clone();
            crate::props::defaults("browser_source", (l.base.width, l.base.height), &mut s);
            let slot = self.browsers.entry(src.uuid.clone()).or_insert_with(|| {
                let b = obs_platform::cef::BrowserSource::new(&src.name);
                let uuid = src.uuid.clone();
                b.set_audio_sink(Some(Box::new(move |planes, rate| {
                    if let Some(feed) = crate::audio::feed(&uuid) {
                        feed.push(planes, rate);
                    }
                })));
                BrowserSlot { src: b, settings: None, tex: None, seen: 0 }
            });
            slot.src.set_name(&src.name);
            let showing = active.contains(&src.uuid) || slot.seen + 1 >= frame;
            if slot.settings.as_ref() != Some(&s) {
                slot.src.update(browser_config(&s), showing);
                slot.settings = Some(s);
            }
            slot.src.tick(showing, active.contains(&src.uuid), fps);
        }
    }

    /// `BrowserSource::Render` : la page, alpha prémultiplié
    /// (`GS_BLEND_ONE, GS_BLEND_INVSRCALPHA`), texture sRGB.
    fn browser_content(&mut self, uuid: &str) -> Content {
        let frame = self.frame;
        let Some(slot) = self.browsers.get_mut(uuid) else { return ((0, 0), Vec::new()) };
        slot.seen = frame;
        let size = slot.src.size();
        let Some((serial, f)) = slot.src.frame() else { return (size, Vec::new()) };
        let id = Self::screen_texture(&mut self.engine, &mut self.next_id, &mut slot.tex, serial, &f);
        let node = Node::Texture {
            xf: Affine2::IDENTITY,
            width: f.width as f32,
            height: f.height as f32,
            tex: id,
            blend: Blend::Premultiplied,
            srgb: true,
            point: false,
        };
        (size, vec![node])
    }

    /// Appels de `window.obsstudio` reçus des pages : nom de la source et
    /// demande.
    pub(crate) fn take_browser_requests(&self) -> Vec<(String, obs_platform::cef::Request)> {
        let mut v = Vec::new();
        for slot in self.browsers.values() {
            for r in slot.src.take_requests() {
                v.push((slot.src.name(), r));
            }
        }
        v
    }

    /// `DispatchJSEvent` vers toutes les pages.
    pub(crate) fn browser_dispatch_all(&self, name: &str, json: &str) {
        for slot in self.browsers.values() {
            slot.src.dispatch_js_event(name, json);
        }
    }

    /// `DispatchJSEvent` vers une page (`javascript_event`).
    pub(crate) fn browser_dispatch(&self, uuid: &str, name: &str, json: &str) {
        if let Some(slot) = self.browsers.get(uuid) {
            slot.src.dispatch_js_event(name, json);
        }
    }

    /// `Refresh` : « Rafraîchir le cache de cette page ».
    pub(crate) fn browser_refresh(&self, uuid: &str) {
        if let Some(slot) = self.browsers.get(uuid) {
            slot.src.refresh();
        }
    }

    pub(crate) fn has_browsers(&self) -> bool {
        !self.browsers.is_empty()
    }

    /// `obs_source_send_mouse_click` (fenêtre Interagir).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn browser_mouse_click(
        &self,
        uuid: &str,
        x: i32,
        y: i32,
        modifiers: u32,
        button: i32,
        up: bool,
        count: u32,
    ) {
        if let Some(slot) = self.browsers.get(uuid) {
            slot.src.mouse_click(x, y, modifiers, button, up, count);
        }
    }

    /// `obs_source_send_mouse_move`
    pub(crate) fn browser_mouse_move(&self, uuid: &str, x: i32, y: i32, modifiers: u32, leave: bool) {
        if let Some(slot) = self.browsers.get(uuid) {
            slot.src.mouse_move(x, y, modifiers, leave);
        }
    }

    /// `obs_source_send_mouse_wheel`
    pub(crate) fn browser_mouse_wheel(&self, uuid: &str, x: i32, y: i32, modifiers: u32, dx: i32, dy: i32) {
        if let Some(slot) = self.browsers.get(uuid) {
            slot.src.mouse_wheel(x, y, modifiers, dx, dy);
        }
    }

    /// `obs_source_send_focus`
    pub(crate) fn browser_focus(&self, uuid: &str, focus: bool) {
        if let Some(slot) = self.browsers.get(uuid) {
            slot.src.focus(focus);
        }
    }

    /// `obs_source_send_key_click`
    pub(crate) fn browser_key(&self, uuid: &str, vkey: u32, modifiers: u32, text: &str, up: bool) {
        if let Some(slot) = self.browsers.get(uuid) {
            slot.src.key_click(vkey, modifiers, text, up);
        }
    }

    /// Ferme toutes les pages (fermeture du programme).
    pub(crate) fn close_browsers(&mut self) {
        self.browsers.clear();
    }

    /// Image d'une source navigateur (tests).
    #[cfg(test)]
    pub(crate) fn browser_frame(&self, uuid: &str) -> Option<std::sync::Arc<obs_platform::screen::Frame>> {
        Some(self.browsers.get(uuid)?.src.frame()?.1)
    }

    /// Image d'une capture de jeu et la taille de la source (tests).
    #[cfg(test)]
    pub(crate) fn game_frame(&self, uuid: &str) -> Option<(std::sync::Arc<obs_platform::screen::Frame>, (u32, u32))> {
        let s = self.games.get(uuid)?;
        Some((s.cap.frame()?.1, s.cap.size()))
    }

    /// Chaque image : chaque périphérique de capture vidéo suit ses
    /// réglages (`UpdateDShowInput`, `SetActive`) et son affichage
    /// (`ShowDShowInput` / `HideDShowInput`).
    pub fn tick_dshow(&mut self, l: &Loaded) {
        let list: Vec<&Source> = l.sources.iter().filter(|s| s.id == "dshow_input").collect();
        let gone: Vec<String> = self.dshow.keys().filter(|k| !list.iter().any(|s| &s.uuid == *k)).cloned().collect();
        for k in gone {
            crate::dshow_source::forget_audio(&k);
            if let Some(slot) = self.dshow.remove(&k)
                && let Some((id, _)) = slot.tex
            {
                self.engine.retain_textures(|t| t != id);
            }
        }
        if list.is_empty() {
            return;
        }
        let active = self.active_sources(l);
        let frame = self.frame;
        let bin = crate::encoder_props::obs_bin_dir();
        // `obs->video.video_time` : heure de ce rendu.
        let sys_time = crate::audio::now_ns();
        for src in list {
            let mut s = src.settings.clone();
            crate::props::defaults("dshow_input", (l.base.width, l.base.height), &mut s);
            let slot = self
                .dshow
                .entry(src.uuid.clone())
                .or_insert_with(|| crate::dshow_source::Slot::new(&src.uuid, bin.clone()));
            let showing = active.contains(&src.uuid) || slot.seen + 1 >= frame;
            if slot.settings.as_ref() != Some(&s) {
                slot.update(&s, showing);
            } else {
                slot.set_showing(showing);
            }
            slot.follow_audio(&src.uuid);
            slot.tick(sys_time);
        }
    }

    /// `obs_source_render_async_video` d'un périphérique : la dernière
    /// image, tournée (`async_rotation`) ; rien sans image. Une image
    /// étendue est d'abord convertie sur le GPU (`update_async_texrender`).
    fn dshow_content(&mut self, uuid: &str) -> Content {
        let frame = self.frame;
        let (sdr_white, hdr_peak) = (self.sdr_white, self.hdr_peak);
        let Some(slot) = self.dshow.get_mut(uuid) else { return ((0, 0), Vec::new()) };
        slot.seen = frame;
        let Some((serial, f)) = slot.frame() else { return ((0, 0), Vec::new()) };
        let id = match slot.tex {
            Some((id, s)) if s == serial => id,
            other => {
                let id = other.map_or_else(
                    || {
                        self.next_id += 1;
                        self.next_id - 1
                    },
                    |(id, _)| id,
                );
                upload_dshow_frame(&mut self.engine, id, &f, sdr_white, hdr_peak);
                // `filter_async_video` : « Replay Filter Async » prend l'image
                // affichée.
                crate::replay_source::tap_dshow(uuid, crate::audio::now_ns(), &f, false);
                slot.tex = Some((id, serial));
                id
            }
        };
        let rot = slot.rotation();
        let size = if rot % 180 == 0 { (f.width, f.height) } else { (f.height, f.width) };
        let xf = crate::dshow_source::async_rotation(rot, f.width as f32, f.height as f32);
        let node = match &f.extended {
            // `DrawTonemap` (PQ, HLG) ou `Draw` d'une texture étendue sur la
            // sortie sRGB.
            Some(x) => Node::Opaque {
                xf,
                width: f.width as f32,
                height: f.height as f32,
                tex: id,
                multiplier: 1.0,
                tonemap: x.tonemap(),
                opaque: true,
            },
            None => media_node((f.width, f.height), id, xf, true),
        };
        (size, vec![node])
    }

    /// « Replay Source » (`obs_source_output_video`, source sans tampon) :
    /// l'image montrée par la lecture, envoyée au moteur quand elle change.
    fn replay_content(&mut self, uuid: &str) -> Content {
        use crate::replay_source::Img;
        let (sdr_white, hdr_peak) = (self.sdr_white, self.hdr_peak);
        let Some(img) = self.replays.get(uuid).and_then(|p| p.shown.as_ref()).map(|f| f.img.clone()) else {
            return ((0, 0), Vec::new());
        };
        let (w, h) = img.size();
        if w == 0 || h == 0 {
            return ((0, 0), Vec::new());
        }
        let id = match self.replay_tex.get(uuid) {
            Some((id, cur)) if cur.same(&img) => *id,
            other => {
                let id = other.map_or_else(
                    || {
                        self.next_id += 1;
                        self.next_id - 1
                    },
                    |(id, _)| *id,
                );
                match &img {
                    Img::Rgba { data, .. } => self.engine.upload(id, w, h, data),
                    Img::Media { frame, linear_alpha } => {
                        upload_media_frame(&mut self.engine, id, frame, *linear_alpha);
                    }
                    Img::Dshow(f) => upload_dshow_frame(&mut self.engine, id, f, sdr_white, hdr_peak),
                }
                self.replay_tex.insert(uuid.to_owned(), (id, img.clone()));
                id
            }
        };
        let node = match &img {
            // Octets relus de la cible : dessinés tels quels.
            Img::Rgba { .. } => Node::Texture {
                xf: Affine2::IDENTITY,
                width: w as f32,
                height: h as f32,
                tex: id,
                blend: Blend::Premultiplied,
                srgb: false,
                point: false,
            },
            Img::Media { .. } => media_node((w, h), id, Affine2::IDENTITY, true),
            Img::Dshow(f) => match &f.extended {
                Some(x) => Node::Opaque {
                    xf: Affine2::IDENTITY,
                    width: w as f32,
                    height: h as f32,
                    tex: id,
                    multiplier: 1.0,
                    tonemap: x.tonemap(),
                    opaque: true,
                },
                None => media_node((w, h), id, Affine2::IDENTITY, true),
            },
        };
        ((w, h), vec![node])
    }

    /// Image 10 bits d'un périphérique convertie sur le GPU et relue en
    /// RGBA (enregistrement d'une relecture).
    pub(crate) fn replay_hdr_rgba(&mut self, f: &crate::dshow_source::Frame) -> Vec<u8> {
        let Some(x) = &f.extended else { return f.rgba.clone() };
        let id = self.next_id;
        self.next_id += 1;
        upload_dshow_frame(&mut self.engine, id, f, self.sdr_white, self.hdr_peak);
        let node = Node::Opaque {
            xf: Affine2::IDENTITY,
            width: f.width as f32,
            height: f.height as f32,
            tex: id,
            multiplier: 1.0,
            tonemap: x.tonemap(),
            opaque: true,
        };
        let t = self.engine.create_target(f.width, f.height);
        self.engine.render(&t, &[node]);
        let px = self.engine.read(&t);
        self.engine.retain_textures(|t| t != id);
        px
    }

    /// Lectures des « Replay Source » qui n'existent plus libérées.
    pub(crate) fn replay_retain(&mut self, keep: &std::collections::HashSet<String>) {
        self.replays.retain(|k, _| keep.contains(k));
        let gone: Vec<TexId> =
            self.replay_tex.iter().filter(|(k, _)| !keep.contains(*k)).map(|(_, (id, _))| *id).collect();
        if !gone.is_empty() {
            self.replay_tex.retain(|k, _| keep.contains(k));
            self.engine.retain_textures(|id| !gone.contains(&id));
        }
    }

    /// Rend les sources dont un « Replay Filter » attend son image (le
    /// module rend la cible à chaque image, affichée ou non).
    pub(crate) fn replay_force(&mut self, l: &Loaded, sources: &[String]) {
        for uuid in sources {
            if let Some(src) = l.source(uuid).cloned() {
                let _ = self.content(l, &src, 0);
            }
        }
    }

    /// Pages de réglage du pilote d'un périphérique (`OpenDialog`).
    pub fn dshow_dialog(&self, uuid: &str, dialog: obs_platform::dshowcap::Dialog) {
        if let Some(slot) = self.dshow.get(uuid) {
            slot.open_dialog(dialog);
        }
    }

    /// Image d'un périphérique de capture (tests).
    #[cfg(test)]
    pub(crate) fn dshow_slot(&self, uuid: &str) -> Option<&crate::dshow_source::Slot> {
        self.dshow.get(uuid)
    }

    /// `wc_render` : rien pour une fenêtre réduite ; WGC avec l'alpha de
    /// la fenêtre (`default.effect`), BitBlt opaque (`opaque.effect`,
    /// `Draw` sur une sortie sRGB).
    fn window_content(&mut self, uuid: &str) -> Content {
        let frame = self.frame;
        let sdr_white = self.sdr_white;
        let slot = self.windows.entry(uuid.to_owned()).or_default();
        slot.seen = frame;
        let size = slot.size();
        if !slot.window_normal() {
            return (size, Vec::new());
        }
        if slot.method == obs_platform::wincap::Method::Wgc {
            let Some(w) = slot.wgc.clone() else { return (size, Vec::new()) };
            if !w.active() {
                slot.free_wgc();
                return (size, Vec::new());
            }
            let Some((serial, f)) = slot.wgc_frame.clone() else { return (size, Vec::new()) };
            let id = Self::screen_texture(&mut self.engine, &mut self.next_id, &mut slot.wgc_tex, serial, &f);
            let (multiplier, tonemap) =
                obs_platform::screen::render_params(w.color_space(), slot.force_sdr, 80.0, sdr_white);
            return (
                size,
                vec![Node::Opaque {
                    xf: Affine2::IDENTITY,
                    width: f.width as f32,
                    height: f.height as f32,
                    tex: id,
                    multiplier,
                    tonemap,
                    opaque: false,
                }],
            );
        }
        // `dc_capture_render` : capture valide et déjà écrite.
        let valid = slot.capture.as_ref().is_some_and(|c| c.valid);
        let Some((serial, f)) = slot.dc_frame.clone().filter(|_| valid) else { return (size, Vec::new()) };
        let id = Self::screen_texture(&mut self.engine, &mut self.next_id, &mut slot.tex, serial, &f);
        (
            size,
            vec![Node::Opaque {
                xf: Affine2::IDENTITY,
                width: f.width as f32,
                height: f.height as f32,
                tex: id,
                multiplier: 1.0,
                tonemap: false,
                opaque: true,
            }],
        )
    }

    /// Image d'une capture de fenêtre, la taille de la source et la
    /// méthode retenue (tests).
    #[cfg(test)]
    pub(crate) fn window_frame(
        &self,
        uuid: &str,
    ) -> Option<(std::sync::Arc<obs_platform::screen::Frame>, (u32, u32), obs_platform::wincap::Method)> {
        let s = self.windows.get(uuid)?;
        let f = match s.method {
            obs_platform::wincap::Method::Wgc => s.wgc_frame.as_ref(),
            _ => s.dc_frame.as_ref(),
        };
        Some((f?.1.clone(), s.size(), s.method))
    }

    /// Texture d'une image de capture, envoyée quand elle change.
    fn screen_texture(
        engine: &mut Engine,
        next_id: &mut TexId,
        slot: &mut Option<(TexId, u64)>,
        serial: u64,
        f: &obs_platform::screen::Frame,
    ) -> TexId {
        match *slot {
            Some((id, s)) if s == serial => id,
            other => {
                let id = other.map_or_else(
                    || {
                        *next_id += 1;
                        *next_id - 1
                    },
                    |(id, _)| id,
                );
                match &f.pixels {
                    obs_platform::screen::Pixels::Rgba8(px) => engine.upload(id, f.width, f.height, px),
                    obs_platform::screen::Pixels::Rgba16F(px) => engine.upload_f16(id, f.width, f.height, px),
                }
                *slot = Some((id, serial));
                id
            }
        }
    }

    /// `duplicator_capture_render` : l'image de l'écran
    /// opaque, puis le curseur.
    fn screen_content(&mut self, uuid: &str) -> Content {
        let frame = self.frame;
        let sdr_white = self.sdr_white;
        let slot = self.screens.entry(uuid.to_owned()).or_default();
        slot.seen = frame;
        // `winrt_capture_render`, ou la capture libérée si elle n'est plus
        // active.
        if let Some(w) = slot.wgc.clone() {
            if !w.active() {
                slot.wgc = None;
                slot.current = None;
                return (slot.size(), Vec::new());
            }
            let size = slot.size();
            let Some((serial, f)) = slot.current.clone() else { return (size, Vec::new()) };
            let id = Self::screen_texture(&mut self.engine, &mut self.next_id, &mut slot.tex, serial, &f);
            let (multiplier, tonemap) =
                obs_platform::screen::render_params(w.color_space(), slot.force_sdr, 80.0, sdr_white);
            return (
                size,
                vec![Node::Opaque {
                    xf: Affine2::IDENTITY,
                    width: f.width as f32,
                    height: f.height as f32,
                    tex: id,
                    multiplier,
                    tonemap,
                    opaque: false,
                }],
            );
        }
        let size = slot.size();
        let Some(dup) = slot.dup.clone() else { return (size, Vec::new()) };
        let mut nodes = Vec::new();
        if let Some((serial, f)) = slot.current.clone() {
            let id = Self::screen_texture(&mut self.engine, &mut self.next_id, &mut slot.tex, serial, &f);
            let (multiplier, tonemap) = obs_platform::screen::render_params(
                dup.color_space(),
                slot.force_sdr,
                dup.sdr_white_level(),
                sdr_white,
            );
            nodes.push(Node::Opaque {
                xf: screen_rotation(slot.rot, slot.width as f32, slot.height as f32),
                width: f.width as f32,
                height: f.height as f32,
                tex: id,
                multiplier,
                tonemap,
                opaque: true,
            });
        }
        if slot.capture_cursor
            && let Some((x, y)) = slot.cursor.draw_pos(-slot.x, -slot.y, size.0 as i32, size.1 as i32)
            && let Some((w, h, px)) = slot.cursor.image.as_ref()
        {
            let serial = slot.cursor.serial;
            let id = match slot.cursor_tex {
                Some((id, s)) if s == serial => id,
                other => {
                    let id = other.map_or_else(
                        || {
                            self.next_id += 1;
                            self.next_id - 1
                        },
                        |(id, _)| id,
                    );
                    self.engine.upload(id, *w, *h, px);
                    slot.cursor_tex = Some((id, serial));
                    id
                }
            };
            // `cursor_draw` : SRCALPHA (ou INVDSTCOLOR pour un curseur
            // monochrome), INVSRCALPHA / ONE, INVSRCALPHA.
            nodes.push(Node::Texture {
                xf: Affine2 { tx: x as f32, ty: y as f32, ..Affine2::IDENTITY },
                width: *w as f32,
                height: *h as f32,
                tex: id,
                blend: if slot.cursor.monochrome { Blend::InvDstColor } else { Blend::Straight },
                srgb: true,
                point: false,
            });
        }
        (size, nodes)
    }

    /// Image de l'écran dessinée par une capture d'écran, et la taille de
    /// la source (tests).
    #[cfg(test)]
    pub(crate) fn screen_frame(&self, uuid: &str) -> Option<(std::sync::Arc<obs_platform::screen::Frame>, (u32, u32))> {
        let s = self.screens.get(uuid)?;
        Some((s.current.as_ref()?.1.clone(), s.size()))
    }

    /// Déclencheurs des filtres de Move émis par les transitions Move.
    pub(crate) fn take_move_events(&mut self) -> Vec<crate::move_filter::Event> {
        std::mem::take(&mut self.move_events)
    }

    /// Signaux média émis depuis la dernière image, par source.
    pub(crate) fn media_events(&mut self) -> Vec<(String, crate::media::MediaEvent)> {
        let mut v = std::mem::take(&mut self.slide_events);
        for (uuid, p) in &mut self.replays {
            v.extend(p.events.drain(..).map(|e| (uuid.clone(), e)));
        }
        for (uuid, slot) in &mut self.media {
            v.extend(slot.src.take_events().into_iter().map(|e| (uuid.clone(), e)));
            if let Some(pl) = &mut slot.playlist {
                v.extend(pl.take_events().into_iter().map(|e| (uuid.clone(), e)));
            }
        }
        v
    }

    /// `obs_source_media_get_state` d'une source média ou d'un diaporama.
    pub(crate) fn media_state(&self, uuid: &str) -> Option<crate::media::MediaState> {
        use crate::media::MediaState as M;
        use crate::slideshow::MediaState as S;
        if let Some(m) = self.media.get(uuid) {
            return Some(m.src.state());
        }
        if let Some(p) = self.replays.get(uuid) {
            return Some(p.media_state());
        }
        self.slides.get(uuid).map(|ss| match ss.state {
            S::None => M::None,
            S::Playing => M::Playing,
            S::Paused => M::Paused,
            S::Stopped => M::Stopped,
            S::Ended => M::Ended,
        })
    }

    /// `obs_source_media_get_time` / `_get_duration`, en millisecondes (0
    /// pour un diaporama, qui n'en donne pas).
    pub(crate) fn media_times(&self, uuid: &str) -> (i64, i64) {
        if let Some(p) = self.replays.get(uuid) {
            return (p.media_time(crate::audio::now_ns()), p.media_duration());
        }
        self.media.get(uuid).map_or((0, 0), |m| (m.src.time(), m.src.duration()))
    }

    /// `obs_source_media_set_time`.
    pub(crate) fn media_set_time(&mut self, uuid: &str, ms: i64) {
        if let Some(p) = self.replays.get_mut(uuid) {
            p.media_set_time(ms, crate::audio::now_ns());
            return;
        }
        if let Some(m) = self.media.get(uuid) {
            m.src.set_time(ms);
        }
    }

    /// `get_metadata` d'une source VLC (procédure).
    pub(crate) fn vlc_metadata(&self, uuid: &str, tag_id: &str) -> Option<String> {
        let m = self.media.get(uuid).filter(|m| m.playlist.is_some())?;
        crate::vlc_source::metadata(&m.src, tag_id)
    }

    /// Diapositive affichée et nombre de fichiers (`current_index`,
    /// `total_files`).
    pub(crate) fn slide_counter(&self, uuid: &str) -> Option<(usize, usize)> {
        self.slides.get(uuid).map(|ss| (ss.cur, ss.files.len()))
    }

    /// `obs_source_media_play_pause` / `_restart` / `_stop` / `_next` /
    /// `_previous`, avec le signal qui suit (`process_media_actions`) ;
    /// rien sur un type qui n'a pas l'action.
    pub(crate) fn media_action(&mut self, uuid: &str, act: crate::media::MediaAction) {
        use crate::media::{MediaAction as A, MediaEvent as E};
        if let Some(p) = self.replays.get_mut(uuid) {
            let now = crate::audio::now_ns();
            match act {
                A::PlayPause(pause) => p.media_play_pause(pause, now),
                A::Restart => p.media_restart(),
                A::Stop => p.media_stop(),
                A::Next => p.media_next(now),
                A::Previous => p.media_previous(now),
            }
            return;
        }
        if let Some(m) = self.media.get_mut(uuid) {
            if let Some(pl) = &mut m.playlist {
                pl.action(&mut m.src, act);
                return;
            }
            match act {
                A::PlayPause(p) => m.src.media_play_pause(p),
                A::Restart => m.src.media_restart(),
                A::Stop => m.src.media_stop(),
                A::Next | A::Previous => {}
            }
            return;
        }
        let Some(ss) = self.slides.get_mut(uuid) else { return };
        let now = std::time::Instant::now();
        let e = match act {
            A::PlayPause(p) => {
                ss.play_pause(p, now);
                if p { E::Pause } else { E::Play }
            }
            A::Restart => {
                ss.restart(now);
                E::Restart
            }
            A::Stop => {
                ss.stop(now);
                E::Stopped
            }
            A::Next => {
                ss.next_slide(now);
                E::Next
            }
            A::Previous => {
                ss.previous_slide(now);
                E::Previous
            }
        };
        self.slide_events.push((uuid.to_owned(), e));
    }

    /// Libère les images dont la clé répond à `f`.
    fn drop_images(&mut self, f: impl Fn(&str) -> bool) {
        let keys: Vec<String> = self.images.keys().filter(|k| f(k)).cloned().collect();
        let mut freed = Vec::new();
        for k in keys {
            if let Some(Some(img)) = self.images.remove(&k) {
                freed.push(img.id);
            }
        }
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
    }

    /// Raccourci média d'un diaporama (`play_pause_hotkey`…) : seulement
    /// s'il est affiché ; suivante et précédente en mode manuel.
    pub(crate) fn media_hotkey(&mut self, uuid: &str, op: crate::scene_hotkeys::MediaOp) {
        use crate::scene_hotkeys::MediaOp;
        if let Some(m) = self.media.get_mut(uuid) {
            match &mut m.playlist {
                Some(pl) => pl.hotkey(&mut m.src, op),
                None => m.src.hotkey(op),
            }
            return;
        }
        let frame = self.frame;
        let Some(ss) = self.slides.get(uuid) else { return };
        if ss.seen + 1 < frame {
            return;
        }
        use crate::media::MediaAction as A;
        let act = match op {
            MediaOp::PlayPause => A::PlayPause(!ss.paused),
            MediaOp::Restart => A::Restart,
            MediaOp::Stop => A::Stop,
            MediaOp::Next if ss.manual => A::Next,
            MediaOp::Previous if ss.manual => A::Previous,
            MediaOp::Next | MediaOp::Previous | MediaOp::Play | MediaOp::Pause => return,
        };
        self.media_action(uuid, act);
    }

    /// Avance les transitions en cours de `by` (tests).
    #[cfg(test)]
    pub fn rewind(&mut self, by: std::time::Duration) {
        for ss in self.slides.values_mut() {
            ss.rewind(by);
        }
        if let Some((_, r)) = self.program_next.as_mut() {
            r.start -= by;
            if let Some((_, _, last)) = r.manual.as_mut() {
                *last -= by;
            }
        }
        for (_, r) in self.item_trans.values_mut() {
            r.start -= by;
        }
    }

    #[cfg(test)]
    pub const OUTPUT: &str = "\u{0}programme";

    /// Relit le rendu d'une scène (tests).
    #[cfg(test)]
    pub fn read(&self, name: &str) -> Option<(u32, u32, Vec<u8>)> {
        let t = self.targets.get(name)?;
        Some((t.tex.width, t.tex.height, self.engine.read(&t.tex)))
    }
}

/// `get_scale_effect` : bilinéaire si la sortie est à 16 pixels près du
/// canevas, bilinéaire basse résolution sous la moitié des deux côtés,
/// sinon l'effet choisi (`enum obs_scale_type` : 3 bilinéaire, 4 Lanczos,
/// 5 zone, bicubique sinon).
pub fn output_scale_kind(scale_type: i64, base: (u32, u32), out: (u32, u32)) -> obs_video::ScaleKind {
    use obs_video::ScaleKind;
    let close =
        (i64::from(base.0) - i64::from(out.0)).abs() <= 16 && (i64::from(base.1) - i64::from(out.1)).abs() <= 16;
    if close {
        return ScaleKind::Bilinear;
    }
    if out.0 < base.0 / 2 && out.1 < base.1 / 2 {
        return ScaleKind::Lowres;
    }
    match scale_type {
        3 => ScaleKind::Bilinear,
        4 => ScaleKind::Lanczos,
        5 => ScaleKind::Area,
        _ => ScaleKind::Bicubic,
    }
}

/// Dessine une texture de taille `size` ajustée et centrée dans `rect`.
pub fn paint_fit(painter: &egui::Painter, tex: egui::TextureId, size: (u32, u32), rect: egui::Rect) {
    let k = (rect.width() / size.0 as f32).min(rect.height() / size.1 as f32);
    let r = egui::Rect::from_center_size(rect.center(), egui::vec2(size.0 as f32 * k, size.1 as f32 * k));
    painter.image(tex, r, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, RgbaImage};

    /// GIF de `n` images 4×2 de couleurs différentes.
    fn gif(n: u8, delay_ms: u32, repeat: Option<Repeat>) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            if let Some(r) = repeat {
                enc.set_repeat(r).unwrap();
            }
            for i in 0..n {
                let img = RgbaImage::from_pixel(4, 2, image::Rgba([i * 60, 255 - i * 60, 0, 255]));
                enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(delay_ms, 1))).unwrap();
            }
        }
        out
    }

    /// Image P010 d'un périphérique : file asynchrone, conversion PQ sur le
    /// GPU (`update_async_texrender`), puis `DrawTonemap` sur la sortie
    /// sRGB : un gris PQ 10 bits à mi-course (≈ 92 nits).
    #[test]
    fn peripherique_p010_vers_la_sortie() {
        let Some(mut v) = Video::new(None) else {
            eprintln!("pas de GPU : test sauté");
            return;
        };
        let uuid = "p010-essai";
        let slot = crate::dshow_source::Slot::new(uuid, None);
        let le = |v: u16, n: usize| -> Vec<u8> { std::iter::repeat_n(v.to_le_bytes(), n).flatten().collect() };
        // Y 502 (64 + 876 / 2), Cb et Cr neutres (512), décalés de 6 bits.
        let data = [le(502 << 6, 8), le(512 << 6, 4)].concat();
        let p010 = obs_platform::dshow::format::P010;
        slot.feed(&obs_platform::dshowcap::VideoSample {
            data: &data,
            cx: 4,
            cy_abs: 2,
            cy_flip: false,
            format: p010,
            activated_format: p010,
            start_time: 0,
            rotation: 0,
        });
        v.dshow.insert(uuid.into(), slot);
        v.dshow.get_mut(uuid).unwrap().tick(1);
        let (size, nodes) = v.dshow_content(uuid);
        assert_eq!(size, (4, 2));
        assert!(matches!(nodes[..], [Node::Opaque { tonemap: true, .. }]), "{nodes:?}");
        let t = v.engine.create_target(4, 2);
        v.engine.render(&t, &nodes);
        let img = v.engine.read(&t);
        // st2084(0,5) × 10 000 / 300, Reinhard, puis écrit en sRGB.
        let c = 0.5f64.powf(1.0 / 78.84375);
        let nits = ((c - 0.8359375) / (18.8515625 - 18.6875 * c)).powf(1.0 / 0.1593017578);
        let x = nits * 10000.0 / 300.0;
        let want = ((x / (1.0 + x)).powf(1.0 / 2.4) * 255.0).round() as i32;
        for p in img.as_chunks::<4>().0 {
            assert!(
                (i32::from(p[0]) - want).abs() <= 2 && p[0] == p[1] && p[1] == p[2] && p[3] == 255,
                "{p:?} / {want}"
            );
        }
    }

    #[test]
    fn boucles_netscape() {
        // Sans extension : une seule lecture.
        assert_eq!(gif_loop_max(&gif(2, 50, None)), 1);
        // Sans fin : 0.
        assert_eq!(gif_loop_max(&gif(2, 50, Some(Repeat::Infinite))), 0);
        // N répétitions après la première lecture : N + 1.
        assert_eq!(gif_loop_max(&gif(2, 50, Some(Repeat::Finite(2)))), 3);
    }

    #[test]
    fn gif_anime_decode_et_avance() {
        let dir = std::env::temp_dir().join(format!("obs-rs-gif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.gif");
        std::fs::write(&path, gif(3, 50, Some(Repeat::Finite(1)))).unwrap();
        let (size, first, anim) = decode_image(path.to_str().unwrap(), Alpha::Premultiply).unwrap();
        let mut a = anim.expect("animé");
        assert_eq!(size, (4, 2));
        assert_eq!(a.frames.len(), 3);
        assert_eq!(&first[..4], &[0, 255, 0, 255]);
        assert_eq!(a.delays, vec![50_000_000; 3]);
        assert_eq!(a.loop_max, 2);
        // 50 ms pile : on reste sur l'image 0 (`cur_time <= t`).
        assert!(!a.tick(50_000_000));
        assert!(a.tick(1));
        assert_eq!(a.cur_frame, 1);
        // Fin de la première lecture : retour à 0, deuxième boucle.
        assert!(a.tick(100_000_000));
        assert_eq!((a.cur_frame, a.cur_loop), (0, 1));
        // Fin de la deuxième : arrêt sur la dernière image.
        assert!(a.tick(1_000_000_000));
        assert_eq!((a.cur_frame, a.cur_loop), (2, 2));
        assert!(!a.tick(1_000_000_000));
        a.restart();
        assert_eq!((a.cur_frame, a.cur_loop, a.cur_time), (0, 0, 0));
        // Un GIF d'une image est une image fixe.
        std::fs::write(&path, gif(1, 50, None)).unwrap();
        assert!(decode_image(path.to_str().unwrap(), Alpha::Premultiply).unwrap().2.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn alpha_premultiplie_comme_libobs() {
        // `gs_premultiply_xyza` : 200 × 128/255 = 100,39 → 100.
        let mut px = [200u8, 100, 0, 128];
        premultiply(&mut px, Alpha::Premultiply);
        assert_eq!(px, [100, 50, 0, 128]);
        // `gs_premultiply_xyza_srgb` : en linéaire, plus sombre.
        let mut px = [200u8, 100, 0, 128];
        premultiply(&mut px, Alpha::PremultiplySrgb);
        assert_eq!(px[3], 128);
        assert!(px[0] > 100 && px[0] < 160, "{px:?}");
    }
}
