//! `obs-rs-studio` : la fenêtre du moteur Rust d'OBS.
//!
//! Elle ouvre tes fichiers d'OBS (collections de scènes, profil) avec le
//! moteur Rust, affiche les scènes, leurs sources et leurs filtres, place
//! les éléments dans l'aperçu avec la transformation d'OBS, et mesure les
//! entrées et sorties audio avec le fader et le vumètre portés au bit près.
//! Rien n'est enregistré : c'est un aperçu en lecture seule.
//!
//! Disposition : un grand aperçu, puis trois blocs (scènes, sources,
//! mixeur) et un pied de page avec les mesures et les commandes de sortie.
//!
//! `OBS_RS_CONFIG` : autre dossier de configuration ; `OBS_RS_SCREENSHOT` :
//! enregistre une capture de la fenêtre dans ce fichier PNG puis la ferme
//! (`OBS_RS_SELECT` : numéro de la source à sélectionner avant).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod model;
mod preview;

use audio::{Capture, ERROR_LEVEL, MINIMUM_LEVEL, Strip, WARNING_LEVEL};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Layout, Margin, Pos2,
    Rect, RichText, Sense, Stroke, Vec2,
};
use egui_phosphor::regular as icon;
use model::{Loaded, Profile};
use obs_scene::Affine2;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// Thème sombre : fonds bleu nuit, blocs plus sombres, accent turquoise.
const WRAPPER: Color32 = Color32::from_rgb(0x05, 0x0d, 0x12);
const SECTION: Color32 = Color32::from_rgb(0x09, 0x16, 0x1d);
const BACKGROUND: Color32 = Color32::from_rgb(0x17, 0x24, 0x2d);
const BORDER: Color32 = Color32::from_rgb(0x2b, 0x38, 0x3f);
const BUTTON: Color32 = Color32::from_rgb(0x4f, 0x5e, 0x65);
const HOVER: Color32 = Color32::from_rgb(0x12, 0x21, 0x2a);
const TITLE: Color32 = Color32::WHITE;
const PARAGRAPH: Color32 = Color32::from_rgb(0xbd, 0xc2, 0xc4);
const ICON: Color32 = Color32::from_rgb(0x91, 0x97, 0x9a);
const TEAL: Color32 = Color32::from_rgb(0x80, 0xf5, 0xd2);
const WARNING: Color32 = Color32::from_rgb(0xf8, 0x56, 0x40);
const INFO: Color32 = Color32::from_rgb(0xe3, 0x97, 0x3e);
const METER_GREEN: Color32 = Color32::from_rgb(49, 195, 162);
const METER_YELLOW: Color32 = Color32::from_rgb(255, 205, 71);
const METER_RED: Color32 = Color32::from_rgb(252, 62, 63);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OBS Studio — moteur Rust")
            .with_inner_size([1500.0, 920.0])
            .with_min_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native("obs-rs-studio", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let windows = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:/Windows"));
    let read = |name: &str| std::fs::read(windows.join("Fonts").join(name)).ok();
    if let Some(bytes) = read("segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
    }
    let mut medium = Vec::new();
    if let Some(bytes) = read("seguisb.ttf") {
        fonts.font_data.insert("segoe-sb".into(), Arc::new(FontData::from_owned(bytes)));
        medium.push("segoe-sb".to_owned());
    }
    medium.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Name("medium".into()), medium);
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    if let Some(f) = fonts.families.get_mut(&FontFamily::Name("medium".into())) {
        f.push("phosphor".into());
    }
    ctx.set_fonts(fonts);
}

fn setup_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BACKGROUND;
    v.window_fill = SECTION;
    v.extreme_bg_color = SECTION;
    v.faint_bg_color = SECTION;
    v.override_text_color = Some(PARAGRAPH);
    v.selection.bg_fill = BORDER;
    v.selection.stroke = Stroke::new(1.0, TEAL);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, PARAGRAPH);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(4);
    }
    v.widgets.inactive.bg_fill = BORDER;
    v.widgets.inactive.weak_bg_fill = BORDER;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = BUTTON;
    v.widgets.hovered.weak_bg_fill = BUTTON;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = BUTTON;
    v.widgets.active.weak_bg_fill = BUTTON;
    v.widgets.open.weak_bg_fill = BORDER;
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = CornerRadius::same(4);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
    });
}

fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

struct Shot {
    path: PathBuf,
    select: Option<usize>,
    requested: bool,
    done: Arc<AtomicBool>,
}

/// Mesures du pied de page : processeur du programme, images par seconde
/// de l'interface.
struct Metrics {
    system: sysinfo::System,
    pid: Option<sysinfo::Pid>,
    cpu: Option<f32>,
    last: Instant,
    frames: u32,
    fps: f32,
}

impl Metrics {
    fn new() -> Self {
        // Le calcul par processus a besoin de la liste des cœurs.
        let mut system = sysinfo::System::new();
        system.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
        Self { system, pid: sysinfo::get_current_pid().ok(), cpu: None, last: Instant::now(), frames: 0, fps: 0.0 }
    }

    fn frame(&mut self) {
        self.frames += 1;
        let dt = self.last.elapsed().as_secs_f32();
        if dt >= 1.0 {
            self.fps = self.frames as f32 / dt;
            self.frames = 0;
            self.last = Instant::now();
            if let Some(pid) = self.pid {
                self.system.refresh_processes_specifics(
                    sysinfo::ProcessesToUpdate::Some(&[pid]),
                    false,
                    sysinfo::ProcessRefreshKind::nothing().with_cpu(),
                );
                let cores = self.system.cpus().len().max(1) as f32;
                self.cpu = self.system.process(pid).map(|p| p.cpu_usage() / cores);
            }
        }
    }
}

struct App {
    dir: Option<PathBuf>,
    collections: Vec<(String, PathBuf)>,
    collection: Option<PathBuf>,
    profile: Option<Profile>,
    loaded: Result<Loaded, String>,
    load_time: Duration,
    scene: String,
    selected: Option<String>,
    strips: Vec<Strip>,
    textures: preview::Textures,
    output_channels: usize,
    last_frame: Instant,
    started: Instant,
    metrics: Metrics,
    shot: Option<Shot>,
}

fn channels_of(setup: &str) -> usize {
    match setup {
        "Mono" => 1,
        "2.1" => 3,
        "4.0" => 4,
        "4.1" => 5,
        "5.1" => 6,
        "7.1" => 8,
        _ => 2,
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        setup_style(&cc.egui_ctx);
        let dir = model::config_dir();
        let (collections, current, profile) = match &dir {
            Some(d) => {
                let cur = model::current(d);
                let profile = cur.profile_dir.as_deref().and_then(|p| model::profile(d, p));
                (model::collections(d), cur, profile)
            }
            None => (Vec::new(), model::Current { collection_file: None, profile_dir: None }, None),
        };
        let collection = current
            .collection_file
            .as_deref()
            .and_then(|f| collections.iter().find(|(n, _)| n == f))
            .or(collections.first())
            .map(|(_, p)| p.clone());
        let output_channels = profile.as_ref().map_or(2, |p| channels_of(&p.channels));
        let shot = std::env::var_os("OBS_RS_SCREENSHOT").map(|p| Shot {
            path: PathBuf::from(p),
            select: std::env::var("OBS_RS_SELECT").ok().and_then(|v| v.parse().ok()),
            requested: false,
            done: Arc::new(AtomicBool::new(false)),
        });
        let mut app = App {
            dir,
            collections,
            collection: None,
            profile,
            loaded: Err("aucune collection".into()),
            load_time: Duration::ZERO,
            scene: String::new(),
            selected: None,
            strips: Vec::new(),
            textures: preview::Textures::default(),
            output_channels,
            last_frame: Instant::now(),
            started: Instant::now(),
            metrics: Metrics::new(),
            shot,
        };
        if let Some(p) = collection {
            app.open(p);
        }
        app
    }

    fn open(&mut self, path: PathBuf) {
        let t = Instant::now();
        self.loaded = Loaded::load(&path);
        self.load_time = t.elapsed();
        self.collection = Some(path);
        self.textures.clear();
        self.selected = None;
        self.strips.clear();
        self.scene = match &self.loaded {
            Ok(l) if l.scene(&l.current_scene).is_some() => l.current_scene.clone(),
            Ok(l) => l.order.first().cloned().unwrap_or_default(),
            Err(_) => String::new(),
        };
        self.rebuild_strips();
    }

    /// Les tranches du mixeur : périphériques globaux, puis les sources
    /// audio de la scène (une tranche déjà ouverte est gardée).
    fn rebuild_strips(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let mut wanted: Vec<(&obs_scene::Source, bool)> = l.globals.iter().map(|(_, s)| (s, true)).collect();
        wanted.extend(l.sources_in_scene(&self.scene).into_iter().filter(|s| model::has_audio(s)).map(|s| (s, false)));
        let mut old = std::mem::take(&mut self.strips);
        for (src, global) in wanted {
            if self.strips.iter().any(|s| s.uuid == src.uuid) {
                continue;
            }
            match old.iter().position(|s| s.uuid == src.uuid) {
                Some(i) => self.strips.push(old.swap_remove(i)),
                None => self.strips.push(Strip::new(src, global, self.output_channels)),
            }
        }
    }
}

// ------------------------------------------------------------------ widgets

/// Une ligne de liste : icône, texte, indicateurs à droite.
fn row(
    ui: &mut egui::Ui,
    selected: bool,
    indent: f32,
    glyph: &str,
    text: &str,
    right: &[(&str, Color32, &str)],
    dim: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 4.0, BORDER);
    } else if resp.hovered() {
        p.rect_filled(rect, 4.0, HOVER);
    }
    let text_color = if dim {
        ICON
    } else if selected {
        TITLE
    } else {
        PARAGRAPH
    };
    let left = rect.left() + 12.0 + indent;
    p.text(
        Pos2::new(left, rect.center().y),
        Align2::LEFT_CENTER,
        glyph,
        FontId::proportional(15.0),
        if selected { TEAL } else { ICON },
    );
    let mut x = rect.right() - 10.0;
    let mut hover_tip = None;
    for (g, c, tip) in right.iter().rev() {
        let r = Rect::from_center_size(Pos2::new(x - 7.0, rect.center().y), egui::vec2(18.0, 18.0));
        p.text(r.center(), Align2::CENTER_CENTER, *g, FontId::proportional(14.0), *c);
        if ui.rect_contains_pointer(r) && !tip.is_empty() {
            hover_tip = Some(*tip);
        }
        x -= 22.0;
    }
    let galley = p.layout_no_wrap(text.to_owned(), FontId::proportional(14.0), text_color);
    let start = left + 24.0;
    let clip = Rect::from_min_max(Pos2::new(start, rect.top()), Pos2::new(x - 4.0, rect.bottom()));
    p.with_clip_rect(clip).galley(Pos2::new(start, rect.center().y - galley.size().y / 2.0), galley, text_color);
    match hover_tip {
        Some(t) => resp.on_hover_text(t),
        None => resp,
    }
}

/// En-tête d'un bloc : titre de 16 px, contenu à droite.
fn header(ui: &mut egui::Ui, title: &str, right: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_height(32.0);
        ui.label(RichText::new(title).font(medium(16.0)).color(TITLE));
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(4.0);
}

/// Le cadre sombre d'un bloc, sur toute la hauteur restante.
fn section_box<R>(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 4.0, SECTION);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect.shrink2(egui::vec2(4.0, 4.0))));
    let r = egui::ScrollArea::vertical().id_salt(id).auto_shrink(false).show(&mut child, add).inner;
    ui.allocate_rect(rect, Sense::hover());
    r
}

fn source_icon(id: &str) -> &'static str {
    match id {
        "scene" => icon::FILM_SLATE,
        "group" => icon::FOLDER,
        "game_capture" => icon::GAME_CONTROLLER,
        "window_capture" => icon::APP_WINDOW,
        "monitor_capture" => icon::MONITOR,
        "browser_source" => icon::GLOBE,
        "image_source" | "slideshow" => icon::IMAGE,
        "dshow_input" => icon::VIDEO_CAMERA,
        "wasapi_input_capture" => icon::MICROPHONE,
        "wasapi_output_capture" | "wasapi_process_output_capture" => icon::SPEAKER_HIGH,
        "ffmpeg_source" | "vlc_source" => icon::FILM_STRIP,
        "color_source" => icon::PALETTE,
        "text_gdiplus" | "text_ft2_source" => icon::TEXT_T,
        _ => icon::SQUARE,
    }
}

fn filter_label(id: &str) -> &str {
    match id {
        "noise_suppress_filter" | "noise_suppress_filter_v2" => "Suppression du bruit",
        "noise_gate_filter" => "Noise gate",
        "gain_filter" => "Gain",
        "compressor_filter" => "Compresseur",
        "limiter_filter" => "Limiteur",
        "expander_filter" => "Expandeur",
        "upward_compressor_filter" => "Compresseur ascendant",
        "invert_polarity_filter" => "Inverser la polarité",
        "basic_eq_filter" => "Égaliseur 3 bandes",
        "vst_filter" => "Plugin VST 2",
        "color_filter" | "color_filter_v2" => "Correction des couleurs",
        "chroma_key_filter" | "chroma_key_filter_v2" => "Incrustation (chroma key)",
        "color_key_filter" | "color_key_filter_v2" => "Incrustation par couleur",
        "luma_key_filter" | "luma_key_filter_v2" => "Incrustation par luminance",
        "crop_filter" => "Rogner / remplir",
        "mask_filter" | "mask_filter_v2" => "Masque d'image",
        "sharpness_filter" | "sharpness_filter_v2" => "Netteté",
        "scroll_filter" => "Défilement",
        "scale_filter" => "Mise à l'échelle",
        "async_delay_filter" => "Délai vidéo",
        "gpu_delay" => "Délai de rendu",
        "hdr_tonemap_filter" => "Mappage HDR",
        "nv_greenscreen_filter" | "nvidia_greenscreen_filter" => "Suppression d'arrière-plan",
        other => other,
    }
}

fn db_text(db: f32) -> String {
    if db == f32::NEG_INFINITY { "-∞ dB".into() } else { format!("{db:.1} dB").replace('.', ",") }
}

/// Position d'un niveau sur l'échelle de -60 à 0 dB.
fn level_x(rect: Rect, db: f32) -> f32 {
    let f = if db.is_finite() { (1.0 - db / MINIMUM_LEVEL).clamp(0.0, 1.0) } else { 0.0 };
    rect.left() + (rect.width() * f).round()
}

/// Une barre de vumètre (un canal) : zones vert, jaune, rouge en fond, la
/// crête par-dessus, puis le repère de crête maintenue.
fn meter_bar(p: &egui::Painter, rect: Rect, peak: f32, hold: f32, muted: bool) {
    let dim = if muted { 0.5 } else { 1.0 };
    let zones = [
        (MINIMUM_LEVEL, WARNING_LEVEL, METER_GREEN),
        (WARNING_LEVEL, ERROR_LEVEL, METER_YELLOW),
        (ERROR_LEVEL, 0.0, METER_RED),
    ];
    for (lo, hi, c) in zones {
        let bg = Rect::from_x_y_ranges(level_x(rect, lo)..=level_x(rect, hi), rect.y_range());
        p.rect_filled(bg, 0.0, c.linear_multiply(0.18));
        let top = peak.min(hi);
        if top > lo {
            let r = Rect::from_x_y_ranges(level_x(rect, lo)..=level_x(rect, top), rect.y_range());
            p.rect_filled(r, 0.0, c.linear_multiply(dim));
        }
    }
    if hold.is_finite() && hold > MINIMUM_LEVEL {
        let c = if hold > ERROR_LEVEL {
            METER_RED
        } else if hold > WARNING_LEVEL {
            METER_YELLOW
        } else {
            METER_GREEN
        };
        let x = level_x(rect, hold).min(rect.right() - 4.0);
        p.rect_filled(
            Rect::from_min_size(Pos2::new(x, rect.top()), egui::vec2(4.0, rect.height())),
            0.0,
            c.linear_multiply(dim),
        );
    }
}

/// Curseur de volume ; renvoie la nouvelle déflexion si elle a changé.
fn fader(ui: &mut egui::Ui, def: f32, width: f32, muted: bool) -> Option<f32> {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 24.0), Sense::click_and_drag());
    let p = ui.painter();
    let a = if muted { 0.4 } else { 1.0 };
    let track = Rect::from_center_size(rect.center(), egui::vec2(rect.width() - 12.0, 4.0));
    p.rect_filled(track, 2.0, BUTTON.linear_multiply(a));
    let x = track.left() + track.width() * def.clamp(0.0, 1.0);
    p.rect_filled(Rect::from_x_y_ranges(track.left()..=x, track.y_range()), 2.0, TEAL.linear_multiply(a));
    let r = if resp.hovered() || resp.dragged() { 7.0 } else { 6.0 };
    p.circle(
        Pos2::new(x, rect.center().y),
        r,
        Color32::WHITE.linear_multiply(a),
        Stroke::new(2.0, TEAL.linear_multiply(a)),
    );
    let out = match resp.interact_pointer_pos() {
        Some(pos) if resp.dragged() || resp.clicked() => Some(((pos.x - track.left()) / track.width()).clamp(0.0, 1.0)),
        _ => None,
    };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    out
}

/// Bouton-icône carré, comme ceux des en-têtes et du mixeur.
fn icon_button(ui: &mut egui::Ui, glyph: &str, color: Color32, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, BORDER);
    }
    let c = if resp.hovered() { TITLE } else { color };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(17.0), c);
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

// --------------------------------------------------------------------- vue

impl App {
    /// Barre de navigation verticale : l'éditeur, puis ce qui ouvre
    /// vraiment quelque chose (dossier d'OBS, code source).
    fn nav(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(10.0);
            ui.label(RichText::new(icon::BROADCAST).font(FontId::proportional(26.0)).color(TEAL));
            ui.add_space(14.0);
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(48.0, 44.0), Sense::hover());
            ui.painter().rect_filled(Rect::from_min_size(rect.left_top(), egui::vec2(3.0, rect.height())), 1.5, TEAL);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon::SQUARES_FOUR,
                FontId::proportional(22.0),
                TEAL,
            );
            resp.on_hover_text("Éditeur");
        });
        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            ui.add_space(10.0);
            let link = "https://github.com/K1siloff/obs-studio/tree/rust/rust";
            if icon_button(ui, icon::GITHUB_LOGO, ICON, "Code source du moteur Rust (GitHub)").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(link));
            }
            ui.add_space(6.0);
            if let Some(dir) = self.dir.clone()
                && icon_button(ui, icon::FOLDER_OPEN, ICON, "Ouvrir le dossier de configuration d'OBS").clicked()
            {
                let _ = std::process::Command::new("explorer").arg(&dir).spawn();
            }
        });
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_rect_before_wrap();
        let painter = ui.painter_at(avail);
        painter.rect_filled(avail, 0.0, WRAPPER);
        let Ok(l) = &self.loaded else {
            let msg = match (&self.dir, &self.loaded) {
                (None, _) => "Dossier de configuration d'OBS introuvable (%APPDATA%\\obs-studio).".to_owned(),
                (_, Err(e)) => format!("Collection illisible : {e}"),
                _ => String::new(),
            };
            painter.text(avail.center(), Align2::CENTER_CENTER, msg, FontId::proportional(15.0), ICON);
            return;
        };
        let base = l.base;
        let area = avail.shrink(12.0);
        let aspect = base.width as f32 / base.height.max(1) as f32;
        let mut size = Vec2::new(area.width(), area.width() / aspect);
        if size.y > area.height() {
            size = Vec2::new(area.height() * aspect, area.height());
        }
        let canvas = Rect::from_center_size(area.center(), size);
        painter.rect_filled(canvas, 0.0, Color32::BLACK);
        let screen = Affine2 {
            a: canvas.width() / base.width as f32,
            b: 0.0,
            c: 0.0,
            d: canvas.height() / base.height as f32,
            tx: canvas.left(),
            ty: canvas.top(),
        };
        if let Some((_, scene)) = l.scene(&self.scene) {
            let scene = scene.clone();
            let clipped = painter.with_clip_rect(canvas);
            let mut p = preview::Painter {
                ctx: ui.ctx(),
                painter: &clipped,
                loaded: l,
                textures: &mut self.textures,
                screen,
                selected: self.selected.as_deref(),
                accent: TEAL,
                labels: Vec::new(),
            };
            let c = scene.canvas(base);
            p.scene(&scene, c, Affine2::IDENTITY, 0);
        }
        // Indication discrète : le rendu vidéo n'est pas encore porté.
        let text = format!("{}  Aperçu sans rendu vidéo (phase 4)", icon::INFO);
        let g = painter.layout_no_wrap(text, FontId::proportional(12.0), PARAGRAPH);
        let r = Rect::from_min_size(
            Pos2::new(canvas.right() - g.size().x - 22.0, canvas.top() + 10.0),
            g.size() + egui::vec2(14.0, 8.0),
        );
        painter.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(9, 22, 29, 210));
        painter.galley(r.min + egui::vec2(7.0, 4.0), g, PARAGRAPH);
        let resp = ui.interact(r, ui.scope_id().with("info-apercu"), Sense::hover());
        resp.on_hover_text(
            "Les images, les couleurs et les scènes imbriquées sont placées par le moteur Rust avec le calcul \
             de transformation d'OBS. Les captures (jeu, fenêtre, caméra, navigateur) montrent leur cadre ou \
             leur point d'ancrage en attendant le moteur vidéo.",
        );
    }

    fn scenes_dock(&mut self, ui: &mut egui::Ui) {
        let current = self.collection.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned());
        let mut choice: Option<PathBuf> = None;
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            // Le titre est la collection active, comme un menu déroulant.
            let title = current.clone().unwrap_or_else(|| "Scènes".into());
            let resp = ui.add(
                egui::Button::new(
                    RichText::new(format!("{title}  {}", icon::CARET_DOWN)).font(medium(16.0)).color(TITLE),
                )
                .frame(false),
            );
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(220.0);
                ui.label(RichText::new("Collections de scènes").small().color(ICON));
                for (name, path) in &self.collections {
                    let sel = current.as_deref() == Some(name.as_str());
                    let label = if sel { format!("{}  {name}", icon::CHECK) } else { format!("      {name}") };
                    if ui.add(egui::Button::new(label).frame(false)).clicked() {
                        choice = Some(path.clone());
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Ok(l) = &self.loaded {
                    ui.label(RichText::new(format!("{} scènes", l.order.len())).small().color(ICON));
                }
            });
        });
        ui.add_space(4.0);
        if let Some(p) = choice
            && Some(&p) != self.collection.as_ref()
        {
            self.open(p);
        }
        let Ok(l) = &self.loaded else { return };
        let mut new_scene = None;
        let order = l.order.clone();
        let program = l.current_scene.clone();
        section_box(ui, "scenes", |ui| {
            for name in &order {
                let right: Vec<(&str, Color32, &str)> = if *name == program {
                    vec![(icon::BROADCAST, WARNING, "Scène au programme dans OBS")]
                } else {
                    vec![]
                };
                if row(ui, *name == self.scene, 0.0, icon::FILM_SLATE, name, &right, false).clicked() {
                    new_scene = Some(name.clone());
                }
            }
        });
        if let Some(s) = new_scene {
            self.scene = s;
            self.selected = None;
            self.rebuild_strips();
        }
    }

    fn sources_dock(&mut self, ui: &mut egui::Ui) {
        let Ok(l) = &self.loaded else { return };
        let items = l.scene(&self.scene).map(|(_, s)| s.items.clone()).unwrap_or_default();
        header(ui, "Sources", |ui| {
            ui.label(RichText::new(format!("{} éléments", items.len())).small().color(ICON));
        });
        let mut new_sel: Option<Option<String>> = None;
        let auto = self.shot.as_ref().and_then(|s| s.select);
        let selected = self.selected.clone();
        section_box(ui, "sources", |ui| {
            if items.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("   Cette scène est vide.").color(ICON));
            }
            for (i, item) in items.iter().rev().enumerate() {
                let src = l.source(&item.source_uuid);
                let id = src.map_or("", |s| s.id.as_str());
                let mut right: Vec<(&str, Color32, &str)> = Vec::new();
                if src.is_some_and(|s| !s.filters.is_empty()) {
                    right.push((icon::FUNNEL, ICON, "A des filtres"));
                }
                if item.locked {
                    right.push((icon::LOCK_SIMPLE, ICON, "Verrouillé"));
                }
                right.push(if item.visible {
                    (icon::EYE, ICON, "Visible")
                } else {
                    (icon::EYE_SLASH, ICON, "Masqué")
                });
                let sel = src.is_some_and(|s| selected.as_deref() == Some(s.uuid.as_str()));
                let r = row(ui, sel, 0.0, source_icon(id), &item.name, &right, !item.visible);
                let r = r.on_hover_text(model::type_label(id));
                let pick = auto == Some(i) && selected.is_none() && new_sel.is_none();
                if (r.clicked() || pick)
                    && let Some(s) = src
                {
                    new_sel = Some(if sel { None } else { Some(s.uuid.clone()) });
                }
                // Les filtres de la source choisie, en retrait dessous.
                if sel && let Some(s) = src {
                    for f in &s.filters {
                        let right: Vec<(&str, Color32, &str)> =
                            if f.enabled { vec![] } else { vec![(icon::PROHIBIT, ICON, "Désactivé")] };
                        row(ui, false, 22.0, icon::SLIDERS_HORIZONTAL, &f.name, &right, !f.enabled)
                            .on_hover_text(filter_label(&f.id));
                    }
                }
            }
        });
        if let Some(s) = new_sel {
            self.selected = s;
        }
    }

    fn mixer_dock(&mut self, ui: &mut egui::Ui) {
        header(ui, "Mixeur audio", |ui| {
            let live = self.strips.iter().filter(|s| s.is_live()).count();
            ui.label(RichText::new(format!("{live} en direct")).small().color(ICON));
        });
        let strips = &mut self.strips;
        section_box(ui, "mixeur", |ui| {
            if strips.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("   Aucune source audio dans cette scène.").color(ICON));
            }
            for (i, strip) in strips.iter_mut().enumerate() {
                if i > 0 {
                    let y = ui.cursor().top();
                    let x = ui.max_rect().x_range();
                    ui.painter()
                        .line_segment([Pos2::new(x.min + 8.0, y), Pos2::new(x.max - 8.0, y)], Stroke::new(1.0, BORDER));
                }
                egui::Frame::new().inner_margin(Margin { left: 12, right: 18, top: 10, bottom: 6 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let status = match &strip.capture {
                            Capture::Live { rate, channels } => format!(
                                "Mesuré en direct : {} kHz, {channels} canal{}",
                                rate / 1000,
                                if *channels > 1 { "aux" } else { "" }
                            ),
                            Capture::NotPorted(what) => format!("Pas encore de moteur pour : {what}"),
                            Capture::Failed(e) => format!("Périphérique : {e}"),
                        };
                        let dot = match strip.capture {
                            Capture::Live { .. } => METER_GREEN,
                            Capture::NotPorted(_) => BUTTON,
                            Capture::Failed(_) => INFO,
                        };
                        let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.5, dot);
                        let name = ui.label(RichText::new(&strip.name).color(if strip.muted { ICON } else { TITLE }));
                        let tip = if strip.global {
                            format!("{status}\nPériphérique global : présent dans toutes les scènes")
                        } else {
                            status
                        };
                        name.on_hover_text(tip);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let def = strip.fader.deflection();
                            if def != 0.0 {
                                ui.label(RichText::new(db_text(strip.fader.db())).color(PARAGRAPH));
                            }
                        });
                    });
                    ui.add_space(4.0);
                    // Vumètre : 3 px par canal, 2 px entre deux.
                    let n = strip.channels.max(1);
                    let h = (3.0 + 2.0) * n as f32 - 2.0;
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width() - 4.0, h), Sense::hover());
                    for ch in 0..n {
                        let r = Rect::from_min_size(
                            rect.min + egui::vec2(0.0, ch as f32 * 5.0),
                            egui::vec2(rect.width(), 3.0),
                        );
                        meter_bar(ui.painter(), r, strip.display.peak[ch], strip.display.peak_hold[ch], strip.muted);
                    }
                    ui.horizontal(|ui| {
                        let w = ui.available_width() - 40.0;
                        if let Some(def) = fader(ui, strip.fader.deflection(), w, strip.muted) {
                            strip.set_deflection(def);
                        }
                        let (g, c, tip) = if strip.muted {
                            (icon::SPEAKER_SIMPLE_SLASH, WARNING, "Rétablir le son")
                        } else {
                            (icon::SPEAKER_SIMPLE_HIGH, ICON, "Couper le son")
                        };
                        if icon_button(ui, g, c, tip).clicked() {
                            strip.muted = !strip.muted;
                        }
                    });
                });
            }
        });
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(8.0);
            let metric = |ui: &mut egui::Ui, glyph: &str, text: String, tip: &str| {
                ui.label(RichText::new(glyph).font(FontId::proportional(15.0)).color(ICON)).on_hover_text(tip);
                ui.label(RichText::new(text).color(PARAGRAPH)).on_hover_text(tip);
                ui.add_space(14.0);
            };
            let cpu = self.metrics.cpu.map_or("…".into(), |c| format!("{c:.1} %").replace('.', ","));
            metric(ui, icon::CPU, format!("Processeur {cpu}"), "Processeur utilisé par ce programme (tous les cœurs)");
            metric(ui, icon::MONITOR, format!("{:.0} i/s", self.metrics.fps), "Images par seconde de l'interface");
            if let Ok(l) = &self.loaded {
                let ms = format!("{:.1}", self.load_time.as_secs_f64() * 1000.0).replace('.', ",");
                metric(
                    ui,
                    icon::LIGHTNING,
                    format!("Collection lue en {ms} ms"),
                    &format!("« {} » lue par le moteur Rust", l.name),
                );
            }
            if let Some(p) = &self.profile {
                let rate = format!("{} kHz", p.sample_rate as f32 / 1000.0).replace('.', ",");
                metric(
                    ui,
                    icon::FRAME_CORNERS,
                    format!("{}×{} · {} · {rate}", p.base.0, p.base.1, p.fps),
                    &format!(
                        "Profil « {} » : canevas {}×{}, sortie {}×{}",
                        p.name, p.base.0, p.base.1, p.output.0, p.output.1
                    ),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                // Les sorties (enregistrement, diffusion) arrivent en phase 5 :
                // les commandes sont visibles mais désactivées.
                let tip = "Les sorties (encodeurs, enregistrement, diffusion) arrivent en phase 5";
                let golive = egui::Button::new(RichText::new("Passer en direct").font(medium(14.0)).color(SECTION))
                    .fill(TEAL)
                    .corner_radius(4.0)
                    .min_size(egui::vec2(150.0, 34.0));
                ui.add_enabled(false, golive).on_disabled_hover_text(tip);
                ui.add_space(10.0);
                let (r, resp) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 17.0, BUTTON.linear_multiply(0.6));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, "REC", medium(10.0), WARNING.linear_multiply(0.6));
                resp.on_hover_text(tip);
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.25);
        self.last_frame = now;
        self.metrics.frame();
        for s in &mut self.strips {
            s.tick(now, dt);
        }
        // Les vumètres et les mesures se rafraîchissent en continu.
        ctx.request_repaint_after(Duration::from_millis(16));

        egui::Panel::left("navigation")
            .exact_size(60.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SECTION).stroke(Stroke::new(1.0, WRAPPER)))
            .show(ui, |ui| self.nav(ui));
        egui::Panel::bottom("pied")
            .exact_size(54.0)
            .resizable(false)
            .frame(
                egui::Frame::new().fill(SECTION).stroke(Stroke::new(1.0, BORDER)).inner_margin(Margin::symmetric(8, 0)),
            )
            .show(ui, |ui| self.footer(ui));
        egui::Panel::bottom("blocs")
            .default_size(330.0)
            .min_size(220.0)
            .resizable(true)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(Margin::same(8)))
            .show(ui, |ui| {
                ui.columns(3, |cols| {
                    for (i, col) in cols.iter_mut().enumerate() {
                        egui::Frame::new().inner_margin(Margin { left: 8, right: 8, top: 0, bottom: 8 }).show(
                            col,
                            |ui| {
                                ui.set_min_height(ui.available_height());
                                match i {
                                    0 => self.scenes_dock(ui),
                                    1 => self.sources_dock(ui),
                                    _ => self.mixer_dock(ui),
                                }
                            },
                        );
                    }
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(Margin { left: 16, right: 16, top: 16, bottom: 0 }))
            .show(ui, |ui| self.preview(ui));

        // Capture de vérification (OBS_RS_SCREENSHOT).
        if let Some(shot) = &mut self.shot {
            if shot.done.load(Ordering::Acquire) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if !shot.requested && self.started.elapsed() > Duration::from_millis(4500) {
                shot.requested = true;
                let (path, done, c2) = (shot.path.clone(), shot.done.clone(), ctx.clone());
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.resolution();
                    let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                    if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                        let _ = buf.save(&path);
                    }
                    done.store(true, Ordering::Release);
                    c2.request_repaint();
                });
            }
        }
    }
}
