//! Première ouverture : un parcours en pages entières, à la place de
//! l'assistant d'OBS. On dit ce qu'on veut faire, on se connecte, on donne
//! sa plateforme, on choisit son micro et sa caméra en les voyant, on prend
//! des scènes toutes faites, le logiciel mesure l'ordinateur, puis une
//! courte visite montre où sont les choses.
//!
//! Chaque page écrit aussitôt ce qu'elle règle, dans les fichiers d'OBS :
//! quitter en route ne perd rien. Les essais de la page « Optimisation »
//! sont ceux d'[`crate::autoconfig`]. `%APPDATA%\obs-rs-studio\accueil.json`
//! retient que le parcours est fini, ou sa page en cours ; le menu
//! Outils le rouvre.

use crate::App;
use crate::account::State;
use crate::autoconfig::{Kind, Status};
use crate::layout::Dock;
use crate::overlay_themes::THEMES;
use crate::theme::*;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, vec2,
};
use egui_phosphor::regular as icon;
use obs_chat::Platform;
use obs_config::{Config, OpenType};
use obs_scene::{Alignment, BoundsType};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Largeur du contenu d'une page (points).
const WIDTH: f32 = 880.0;
/// Écart entre deux cartes.
const GAP: f32 = 14.0;

/// Une page du parcours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Step {
    Welcome,
    Account,
    Stream,
    Devices,
    Scenes,
    Optimize,
    Done,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Welcome => "Bienvenue",
            Step::Account => "Connexion",
            Step::Stream => "Plateforme",
            Step::Devices => "Micro et caméra",
            Step::Scenes => "Scènes",
            Step::Optimize => "Optimisation",
            Step::Done => "C'est prêt",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Step::Welcome => "Que voulez-vous faire ?",
            Step::Account => "Connectez votre compte",
            Step::Stream => "Où diffusez-vous ?",
            Step::Devices => "Votre micro et votre caméra",
            Step::Scenes => "Vos scènes",
            Step::Optimize => "Les meilleurs réglages pour votre ordinateur",
            Step::Done => "Tout est prêt",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Step::Welcome => "Quelques pages suffisent pour tout préparer. Chaque choix pourra être changé plus tard.",
            Step::Account => {
                "Titre, catégorie, chat et modération de vos chaînes au même endroit. La connexion se fait dans \
                 votre navigateur : le logiciel ne voit jamais votre mot de passe."
            }
            Step::Stream => "La clé de stream relie le logiciel à votre chaîne. Elle reste sur cet ordinateur.",
            Step::Devices => "Essayez-les tout de suite : le son bouge et l'image s'affiche ici.",
            Step::Scenes => {
                "Un thème ajoute quatre scènes habillées : démarrage, en direct, pause et fin. Un seul « Annuler » \
                 retire tout."
            }
            Step::Optimize => "Le logiciel essaie votre ordinateur et votre connexion, puis règle la qualité.",
            Step::Done => "Voici ce qui est réglé. Vous pouvez revenir sur une page avant d'ouvrir le logiciel.",
        }
    }
}

/// Plateforme choisie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Twitch,
    YouTube,
    Kick,
    TikTok,
    Other,
}

impl Place {
    const ALL: [Place; 5] = [Place::Twitch, Place::YouTube, Place::Kick, Place::TikTok, Place::Other];

    fn name(self) -> &'static str {
        match self {
            Place::Twitch => "Twitch",
            Place::YouTube => "YouTube",
            Place::Kick => "Kick",
            Place::TikTok => "TikTok",
            Place::Other => "Autre",
        }
    }

    /// Service d'OBS ; `None` : adresse à donner.
    fn service(self) -> Option<&'static str> {
        match self {
            Place::Twitch => Some("Twitch"),
            Place::YouTube => Some("YouTube - RTMPS"),
            _ => None,
        }
    }

    fn help(self) -> &'static str {
        match self {
            Place::Kick => {
                "Dans votre tableau de bord Kick, ouvrez les paramètres du stream : copiez l'adresse du serveur et \
                 la clé."
            }
            Place::TikTok => {
                "TikTok donne une adresse et une clé aux comptes qui ont accès au direct depuis un ordinateur. \
                 Elles changent à chaque direct."
            }
            _ => "",
        }
    }

    /// Nom de la plateforme dans l'API du site.
    fn key(self) -> Option<&'static str> {
        match self {
            Place::Twitch => Some("twitch"),
            Place::YouTube => Some("youtube"),
            Place::Kick => Some("kick"),
            Place::TikTok => Some("tiktok"),
            Place::Other => None,
        }
    }

    /// Chaîne lisible dans le chat.
    fn chat(self) -> Option<(Platform, &'static str)> {
        match self {
            Place::Twitch => Some((Platform::Twitch, "nom de votre chaîne Twitch")),
            Place::YouTube => Some((Platform::YouTube, "@votrechaine")),
            Place::TikTok => Some((Platform::TikTok, "@votrepseudo")),
            _ => None,
        }
    }
}

/// Ce que montre la scène « En direct ».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Capture {
    Game,
    Screen,
    Nothing,
}

/// Périphériques trouvés : (nom, identifiant).
#[derive(Clone, Debug, Default)]
struct Devices {
    inputs: Vec<(String, String)>,
    outputs: Vec<(String, String)>,
    cameras: Vec<(String, String)>,
}

fn find_devices() -> Devices {
    if cfg!(test) {
        // Les essais n'ouvrent aucun vrai périphérique.
        return Devices {
            inputs: vec![("Micro d'essai".into(), "essai-micro".into())],
            outputs: vec![("Casque d'essai".into(), "essai-casque".into())],
            cameras: vec![("Caméra d'essai".into(), "Caméra d'essai:essai".into())],
        };
    }
    let cameras = obs_platform::dshow::video_devices()
        .into_iter()
        .map(|d| (d.name.clone(), crate::props::dshow::device_id(&d.name, &d.path)))
        .collect();
    Devices { inputs: crate::props::audio_devices(true), outputs: crate::props::audio_devices(false), cameras }
}

/// `accueil.json`.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    fini: bool,
    #[serde(default)]
    etape: Option<Step>,
}

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("obs-rs-studio").join("accueil.json"))
}

fn read() -> Saved {
    path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Le parcours s'ouvre-t-il à ce lancement ? Non s'il est fini, ni quand un
/// direct ou un enregistrement est demandé en ligne de commande.
pub(crate) fn wanted() -> bool {
    let quiet = std::env::args().any(|a| a.starts_with("--start") || a == "--minimize-to-tray");
    !quiet && !read().fini
}

/// Page où le parcours s'était arrêté.
pub(crate) fn resume() -> Option<Step> {
    read().etape
}

/// Le parcours ouvert.
pub(crate) struct Accueil {
    pub step: Step,
    /// Page la plus avancée déjà vue.
    reached: usize,
    at: Instant,
    /// La page arrive de la droite (`Continuer`) ou de la gauche (`Retour`).
    forward: bool,
    place: Option<Place>,
    /// Service enregistré à l'ouverture : rien n'est réécrit s'il n'a pas
    /// changé.
    before: (bool, String, String, String),
    channel: String,
    devices: Option<Devices>,
    rx: Option<Receiver<Devices>>,
    /// Caméra ajoutée par le parcours : uuid et identifiant.
    camera: Option<(String, String)>,
    /// Seule scène, vide, d'une installation neuve.
    fresh: Option<String>,
    /// Le micro a déjà donné du son.
    heard: bool,
    /// Thème choisi ; `None` : scènes gardées.
    theme: Option<usize>,
    capture: Capture,
    /// Scènes créées.
    made: Vec<String>,
    /// Réglages calculés, appliqués.
    tuned: bool,
    error: Option<String>,
    /// Rien n'est écrit dans `%APPDATA%\obs-rs-studio` (essais).
    ephemeral: bool,
    closed: bool,
}

impl Accueil {
    fn save(&self) {
        if self.ephemeral {
            return;
        }
        let Some(p) = path() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let s = Saved { fini: self.closed, etape: (!self.closed).then_some(self.step) };
        if let Ok(t) = serde_json::to_string_pretty(&s) {
            let _ = std::fs::write(p, t);
        }
    }
}

// ------------------------------------------------------------------ dessin

/// Bouton du bas de page.
fn big(text: &str, primary: bool) -> egui::Button<'static> {
    let color = if primary { TITLE() } else { PARAGRAPH() };
    let b = egui::Button::new(RichText::new(text).font(FontId::proportional(text_size(15.0))).color(color))
        .min_size(vec2(150.0, 40.0))
        .corner_radius(6.0);
    if primary { b.fill(PRIMARY()) } else { b }
}

/// Cadre d'une carte.
fn panel<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(SECTION())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(8.0)
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Fond d'une carte à choisir ; rend sa réponse et son cadre.
fn choice_box(ui: &mut egui::Ui, size: Vec2, on: bool, enabled: bool, label: &str) -> (egui::Response, Rect) {
    let (rect, r) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, label));
    let h = fade(ui.ctx(), r.id, r.hovered() || r.has_focus(), HOVER_TIME);
    let edge = if on { ACCENT() } else { mix(BORDER(), BUTTON_BORDER_HOVER(), h) };
    let fill = mix(SECTION(), TITLE_BAR(), if on { 0.6 } else { h * 0.6 });
    let width = if on { 2.0 } else { 1.0 };
    ui.painter().rect(rect, 8.0, fill, Stroke::new(width, edge), StrokeKind::Inside);
    if on {
        let c = rect.right_top() + vec2(-20.0, 20.0);
        ui.painter().circle_filled(c, 10.0, ACCENT());
        ui.painter().text(c, Align2::CENTER_CENTER, icon::CHECK, FontId::proportional(12.0), TITLE());
    }
    let r = if enabled { r.on_hover_cursor(egui::CursorIcon::PointingHand) } else { r };
    (r, rect)
}

/// Texte peint dans `rect`, à la ligne au besoin ; rend le bas du texte.
/// Le nom de la carte suffit aux lecteurs d'écran.
fn lines(ui: &egui::Ui, rect: Rect, text: &str, font: FontId, color: Color32) -> f32 {
    let g = ui.painter().layout(crate::langue::tr(text), font, color, rect.width());
    let bottom = rect.top() + g.size().y;
    let x = if g.job.halign == Align::RIGHT { rect.right() } else { rect.left() };
    ui.painter().galley(Pos2::new(x, rect.top()), g, color);
    bottom
}

/// Carte à choisir : icône, titre et texte.
fn choice(ui: &mut egui::Ui, size: Vec2, on: bool, glyph: &str, title: &str, text: &str) -> bool {
    let (r, rect) = choice_box(ui, size, on, true, title);
    let inner = rect.shrink(18.0);
    let tint = if on { ACCENT() } else { PARAGRAPH() };
    ui.painter().text(inner.min, Align2::LEFT_TOP, glyph, FontId::proportional(28.0), tint);
    let y = lines(ui, inner.with_min_y(inner.top() + 42.0), title, medium(16.0), TITLE());
    lines(ui, inner.with_min_y(y + 4.0), text, text_font(13.0), PARAGRAPH());
    r.clicked()
}

/// Petite carte : icône au-dessus d'un nom.
fn tile(ui: &mut egui::Ui, size: Vec2, on: bool, glyph: &str, tint: Color32, name: &str) -> bool {
    let (r, rect) = choice_box(ui, size, on, true, name);
    let p = ui.painter();
    p.text(rect.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, glyph, FontId::proportional(30.0), tint);
    p.text(rect.center() + vec2(0.0, 24.0), Align2::CENTER_CENTER, crate::langue::tr(name), medium(14.0), TITLE());
    r.clicked()
}

/// Liste déroulante ; rend l'identifiant choisi.
fn combo(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    items: &[(String, String)],
    current: &str,
    width: f32,
) -> Option<String> {
    let mut pick = None;
    let text = items.iter().find(|(_, v)| v == current).map(|(n, _)| n.clone()).unwrap_or_default();
    let r = egui::ComboBox::from_id_salt(id).width(width).selected_text(text).truncate().show_ui(ui, |ui| {
        for (n, v) in items {
            if ui.selectable_label(v == current, n).clicked() && v != current {
                pick = Some(v.clone());
            }
        }
    });
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    pick
}

/// Champ de texte nommé.
fn field(ui: &mut egui::Ui, text: &mut String, label: &str, hint: &str, width: f32, hidden: bool) -> egui::Response {
    ui.label(RichText::new(label).color(PARAGRAPH()));
    ui.add_space(2.0);
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .password(hidden)
            .hint_text(hint)
            .desired_width(width)
            .margin(Margin::symmetric(10, 8)),
    );
    let role = if hidden { egui::Role::PasswordInput } else { egui::Role::TextInput };
    r.widget_info(|| egui::WidgetInfo::labeled(role, true, label));
    r
}

/// Barre de niveau d'une source : crête en dBFS, de −60 à 0.
fn level_bar(ui: &mut egui::Ui, id: &str, db: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    let t = if db.is_finite() { ((db + 60.0) / 60.0).clamp(0.0, 1.0) } else { 0.0 };
    let t = ui.ctx().animate_value_with_time(egui::Id::unique(("accueil-niveau", id)), t, 0.08);
    let p = ui.painter();
    p.rect_filled(rect, 5.0, WRAPPER());
    let color = match t {
        t if t > 0.95 => METER_RED(),
        t if t > 0.8 => WARNING(),
        _ => METER_GREEN(),
    };
    if t > 0.01 {
        p.rect_filled(rect.with_max_x(rect.left() + rect.width() * t), 5.0, color);
    }
}

/// Image d'un thème : sa scène « En direct », en petit.
fn theme_preview(p: &egui::Painter, rect: Rect, t: &crate::overlay_themes::Theme) {
    use crate::overlay_themes::color;
    let k = rect.width() / 1920.0;
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(rect.min + vec2(x * k, y * k), vec2(w * k, h * k));
    p.rect_filled(rect, 4.0, color(t.bg));
    // Le jeu, derrière l'habillage.
    p.rect_filled(rect.shrink(1.0), 4.0, mix(color(t.bg), color(t.c1), 0.10));
    p.text(
        rect.center() + vec2(60.0 * k, 0.0),
        Align2::CENTER_CENTER,
        icon::GAME_CONTROLLER,
        FontId::proportional(260.0 * k),
        mix(color(t.bg), color(t.c1), 0.35),
    );
    // La caméra dans son cadre, et la plaque du pseudo.
    let cam = at(40.0, 690.0, 560.0, 315.0);
    p.rect(cam, 3.0, mix(color(t.bg), Color32::BLACK, 0.35), Stroke::new(1.5, color(t.c1)), StrokeKind::Inside);
    p.text(cam.center(), Align2::CENTER_CENTER, icon::USER_CIRCLE, FontId::proportional(150.0 * k), color(t.c2));
    p.rect_filled(at(80.0, 975.0, 300.0, 62.0), 2.0, color(t.c1));
    // « En direct », l'objectif et une alerte.
    p.rect_filled(at(40.0, 40.0, 230.0, 62.0), 2.0, Color32::from_black_alpha(160));
    p.circle_filled(at(40.0, 40.0, 62.0, 62.0).center(), 12.0 * k, Color32::from_rgb(0xef, 0x44, 0x44));
    p.rect_filled(at(1240.0, 60.0, 640.0, 40.0), 2.0, Color32::from_black_alpha(160));
    p.rect_filled(at(1240.0, 60.0, 400.0, 40.0), 2.0, color(t.c2));
}

/// Logo d'OBS.
fn logo(ui: &mut egui::Ui, size: f32) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique("accueil-logo");
    let tex = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let png = include_bytes!("../../../../frontend/forms/images/obs.png");
        let d = eframe::icon_data::from_png_bytes(png).unwrap_or_default();
        let img = egui::ColorImage::from_rgba_unmultiplied([d.width as usize, d.height as usize], &d.rgba);
        let t = ctx.load_texture("accueil-logo", img, egui::TextureOptions::LINEAR);
        ctx.data_mut(|m| m.insert_temp(id, t.clone()));
        t
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
}

/// Cartes d'une même largeur, côte à côte.
fn cells(n: usize, width: f32) -> f32 {
    (width - GAP * (n as f32 - 1.0)) / n as f32
}

// ---------------------------------------------------------------- parcours

/// Ce qu'un bouton du bas demande.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Go {
    Stay,
    Back,
    /// Page suivante sans rien régler.
    Skip,
    Next,
    To(Step),
    Quit,
}

impl App {
    /// Outils > Revoir l'accueil, et première ouverture.
    pub(crate) fn open_accueil(&mut self, at: Option<Step>) {
        if self.accueil.is_some() {
            return;
        }
        self.open_autoconfig();
        let before = self.autoconfig.as_ref().map(|w| w.stream_choice()).unwrap_or_default();
        let place = match &before {
            (true, ..) => Some(Place::Other),
            (false, s, _, k) if !k.is_empty() => Some(match s.as_str() {
                "Twitch" => Place::Twitch,
                s if s.starts_with("YouTube") => Place::YouTube,
                _ => Place::Other,
            }),
            _ => None,
        };
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("accueil-peripheriques".into()).spawn(move || {
            let _ = tx.send(find_devices());
        });
        let fresh = (!self.has_own_scenes()).then(|| self.scene.clone());
        let theme = fresh.as_ref().and_then(|_| THEMES.iter().position(|t| t.id == "sobre"));
        let mut a = Accueil {
            step: Step::Welcome,
            reached: 0,
            at: Instant::now(),
            forward: true,
            place,
            before,
            channel: String::new(),
            devices: None,
            rx: Some(rx),
            camera: None,
            fresh,
            heard: false,
            theme,
            capture: Capture::Game,
            made: Vec::new(),
            tuned: false,
            error: None,
            ephemeral: self.test,
            closed: false,
        };
        // Reprise à la page quittée (« C'est prêt » n'a de sens qu'à la fin).
        if let Some(s) = at.filter(|s| *s != Step::Done)
            && let Some(i) = self.accueil_steps().iter().position(|x| *x == s)
        {
            a.step = s;
            a.reached = i;
        }
        self.accueil = Some(a);
    }

    /// La collection contient-elle déjà de quoi montrer une image ?
    fn has_own_scenes(&self) -> bool {
        self.loaded.as_ref().is_ok_and(|l| l.scenes.len() > 1 || l.scenes.iter().any(|(_, s)| !s.items.is_empty()))
    }

    /// Les pages, selon ce qu'on veut faire.
    fn accueil_steps(&self) -> Vec<Step> {
        let Some(wz) = &self.autoconfig else {
            // Aucun profil : rien à régler au-delà des scènes.
            return vec![Step::Welcome, Step::Account, Step::Devices, Step::Scenes, Step::Done];
        };
        match wz.w.kind {
            Kind::Streaming => vec![
                Step::Welcome,
                Step::Account,
                Step::Stream,
                Step::Devices,
                Step::Scenes,
                Step::Optimize,
                Step::Done,
            ],
            Kind::Recording => {
                vec![Step::Welcome, Step::Devices, Step::Scenes, Step::Optimize, Step::Done]
            }
            Kind::VirtualCam => vec![Step::Welcome, Step::Devices, Step::Scenes, Step::Done],
        }
    }

    /// Le parcours, à la place de toute la fenêtre.
    pub(crate) fn accueil_ui(&mut self, ui: &mut egui::Ui) {
        let Some(mut a) = self.accueil.take() else { return };
        if let Some(rx) = &a.rx {
            if let Ok(d) = rx.try_recv() {
                a.devices = Some(d);
                a.rx = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
        if self.autoconfig.as_mut().is_some_and(|w| w.tick()) {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let steps = self.accueil_steps();
        let i = steps.iter().position(|s| *s == a.step).unwrap_or(0);
        a.step = steps[i];
        let mut go = Go::Stay;
        egui::Panel::left("accueil-pages")
            .exact_size(250.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(SECTION()).inner_margin(Margin::same(22)))
            .show(ui, |ui| {
                if let Some(g) = rail(ui, &a, &steps, i) {
                    go = g;
                }
            });
        egui::Panel::bottom("accueil-boutons")
            .exact_size(76.0)
            .resizable(false)
            .show_separator_line(true)
            .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::symmetric(32, 0)))
            .show(ui, |ui| {
                if let Some(g) = self.accueil_buttons(ui, &a, i) {
                    go = g;
                }
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BACKGROUND())).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(("accueil", i)).auto_shrink(false).show(ui, |ui| {
                let w = (ui.available_width() - 64.0).min(WIDTH);
                let side = ((ui.available_width() - w) / 2.0).max(0.0);
                // La page arrive en glissant dans le sens de la marche.
                let t = appear(a.at.elapsed().as_secs_f32());
                if t < 1.0 {
                    ui.ctx().request_repaint();
                }
                let dx = if a.forward { 28.0 } else { -28.0 } * (1.0 - t);
                crate::motion::shifted(ui, vec2(dx, 0.0), t, |ui| {
                    ui.add_space(52.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(side);
                        ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(w);
                            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                            if let Some(g) = self.accueil_page(ui, &mut a, w) {
                                go = g;
                            }
                            ui.add_space(32.0);
                        });
                    });
                });
            });
        });
        self.accueil_go(&mut a, go);
        if a.closed {
            // Les réglages non appliqués s'arrêtent là.
            self.autoconfig = None;
            self.page = crate::Page::Editor;
            self.tour = Some(0);
        } else {
            self.accueil = Some(a);
        }
    }

    /// Change de page, en enregistrant celle qu'on quitte.
    fn accueil_go(&mut self, a: &mut Accueil, go: Go) {
        if go == Go::Stay {
            return;
        }
        a.error = None;
        if go == Go::Next
            && let Err(e) = self.accueil_leave(a)
        {
            a.error = Some(e);
            return;
        }
        // Les essais ne continuent pas derrière une autre page.
        if a.step == Step::Optimize
            && let Some(wz) = self.autoconfig.as_mut()
        {
            wz.stop();
        }
        let steps = self.accueil_steps();
        let i = steps.iter().position(|s| *s == a.step).unwrap_or(0);
        let to = match go {
            Go::Stay => return,
            Go::Quit => {
                a.closed = true;
                a.save();
                return;
            }
            Go::To(s) => steps.iter().position(|x| *x == s).unwrap_or(i),
            Go::Back => i.saturating_sub(1),
            Go::Skip | Go::Next if i + 1 == steps.len() => {
                a.closed = true;
                a.save();
                return;
            }
            Go::Skip | Go::Next => i + 1,
        };
        a.forward = to >= i;
        a.step = steps[to];
        a.reached = a.reached.max(to);
        a.at = Instant::now();
        a.save();
    }

    /// Écrit ce que la page règle.
    fn accueil_leave(&mut self, a: &mut Accueil) -> Result<(), String> {
        match a.step {
            Step::Stream => {
                let now = self.autoconfig.as_ref().map(|w| w.stream_choice()).unwrap_or_default();
                if now != a.before {
                    self.save_stream_choice()?;
                    a.before = now;
                }
                if let Some((p, _)) = a.place.and_then(Place::chat)
                    && !a.channel.trim().is_empty()
                    && !self.chat.follow(p, a.channel.trim())
                {
                    return Err("Ce nom de chaîne n'est pas valable pour cette plateforme.".into());
                }
                Ok(())
            }
            Step::Scenes => {
                if let Some(t) = a.theme
                    && a.made.is_empty()
                {
                    a.made = self.accueil_scenes(t, a);
                    if a.made.is_empty() {
                        return Err("Les scènes n'ont pas pu être créées.".into());
                    }
                }
                Ok(())
            }
            Step::Optimize => {
                self.apply_autoconfig()?;
                a.tuned = true;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Scènes d'un thème, avec la capture et la caméra sous l'habillage.
    fn accueil_scenes(&mut self, theme: usize, a: &Accueil) -> Vec<String> {
        let capture = a.capture;
        let camera = a.camera.as_ref().map(|c| c.0.as_str());
        let empty = a.fresh.clone();
        // La scène où la caméra a été essayée.
        let scene_before = self.scene.clone();
        let made = self.apply_theme(theme);
        // L'ordre de `overlay_themes::SCENES`.
        let Some(live) = made.get(1).cloned() else { return made };
        let monitor = crate::props::cached_monitors().into_iter().find(|m| m.primary).map(|m| m.id);
        let Some(doc) = self.doc.as_mut() else { return made };
        let canvas = doc.base();
        let (cw, ch) = canvas.size_f32();
        let k = cw / 1920.0;
        // Au fond de la scène, ajusté dans ce cadre.
        let place = |doc: &mut crate::doc::Doc, id: i64, at: (f32, f32), size: (f32, f32), fill: bool| {
            doc.edit_item_quiet(&live, id, |it| {
                it.align = Alignment::TOP_LEFT;
                it.pos = obs_scene::item::pos_from_absolute(obs_data::Vec2::new(at.0, at.1), canvas);
                it.bounds_type = if fill { BoundsType::ScaleOuter } else { BoundsType::ScaleInner };
                it.bounds_align = Alignment::CENTER;
                it.crop_to_bounds = fill;
                it.bounds = obs_scene::item::size_from_absolute(obs_data::Vec2::new(size.0, size.1), canvas);
            });
            doc.move_item(&live, id, crate::doc::Move::Bottom);
        };
        doc.batch("Accueil", |doc| {
            // La caméra passe dans son cadre, retirée de la scène où elle
            // était essayée.
            if let Some(uuid) = camera {
                let old = doc.coll.scenes().into_iter().find(|(s, _)| s.name == scene_before);
                if let Some(id) = doc.add_existing(&live, uuid, true) {
                    place(doc, id, (40.0 * k, 690.0 * k), (560.0 * k, 315.0 * k), true);
                }
                if let Some((s, scene)) = old
                    && s.name != live
                    && let Some(it) = scene.items.iter().find(|i| i.source_uuid == uuid)
                {
                    doc.remove_item(&s.name, it.id);
                }
            }
            let source = match capture {
                Capture::Game => doc.add_new_source(&live, "game_capture", "Jeu", true),
                Capture::Screen => doc.add_new_source(&live, "monitor_capture", "Écran", true),
                Capture::Nothing => None,
            };
            if let Some((uuid, id)) = source {
                if capture == Capture::Screen
                    && let Some(m) = &monitor
                {
                    doc.edit_source_quiet(&uuid, |s| s.settings.set_string("monitor_id", m));
                }
                place(doc, id, (0.0, 0.0), (cw, ch), false);
            }
            // La scène vide d'une installation neuve ne sert plus.
            if let Some(e) = &empty
                && doc.coll.scenes().iter().any(|(s, sc)| s.name == *e && sc.items.is_empty())
            {
                doc.remove_scene(e);
            }
        });
        self.refresh();
        self.pick_scene(live);
        made
    }

    /// Les boutons du bas.
    fn accueil_buttons(&mut self, ui: &mut egui::Ui, a: &Accueil, i: usize) -> Option<Go> {
        let mut go = None;
        let status = self.autoconfig.as_ref().map_or(Status::Idle, |w| w.status());
        let signed = self.account.profile().is_some();
        let stream = self.autoconfig.as_ref().is_some_and(|w| w.stream_ready());
        // Libellé du bouton principal, s'il agit, et « Plus tard ».
        let (text, ok, later) = match a.step {
            Step::Account if !signed => ("Continuer sans compte", true, false),
            Step::Stream => ("Continuer", a.place.is_some() && stream, true),
            Step::Optimize => match status {
                Status::Idle => ("Lancer l'analyse", true, true),
                Status::Running { .. } => ("Analyse en cours…", false, true),
                Status::Failed(_) => ("Recommencer", true, true),
                Status::Done(_) => ("Appliquer et continuer", true, true),
            },
            Step::Done => ("Ouvrir le logiciel", true, false),
            _ => ("Continuer", true, false),
        };
        // OBS ouvert réécrirait ces fichiers en se fermant.
        let blocked = self.obs_open && !matches!(a.step, Step::Account | Step::Done);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            if i > 0 && ui.add(big("Retour", false)).clicked() {
                go = Some(Go::Back);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let primary = !(a.step == Step::Account && !signed);
                if ui.add_enabled(ok && !blocked, big(text, primary)).clicked() {
                    go = match (a.step, text) {
                        (Step::Optimize, "Lancer l'analyse" | "Recommencer") => {
                            if let Some(w) = self.autoconfig.as_mut() {
                                w.optimize();
                            }
                            None
                        }
                        _ => Some(Go::Next),
                    };
                }
                if (later || blocked) && ui.add(big("Plus tard", false)).clicked() {
                    go = Some(Go::Skip);
                }
                let note = if blocked {
                    Some("OBS est ouvert : fermez-le pour que vos choix soient gardés.".to_owned())
                } else {
                    a.error.clone()
                };
                if let Some(n) = note {
                    ui.add_space(12.0);
                    ui.add(egui::Label::new(RichText::new(n).color(WARNING())).wrap());
                }
            });
        });
        go
    }

    fn accueil_page(&mut self, ui: &mut egui::Ui, a: &mut Accueil, w: f32) -> Option<Go> {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                let lang = a.step == Step::Welcome;
                ui.set_max_width(w - if lang { 220.0 } else { 0.0 });
                ui.label(RichText::new(a.step.title()).font(medium(30.0)).color(TITLE()));
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(a.step.subtitle()).font(FontId::proportional(text_size(15.0))).color(PARAGRAPH()),
                    )
                    .wrap(),
                );
            });
            if a.step == Step::Welcome {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| self.accueil_language(ui));
            }
        });
        ui.add_space(26.0);
        match a.step {
            Step::Welcome => self.accueil_welcome(ui, w),
            Step::Account => self.accueil_account(ui, w),
            Step::Stream => self.accueil_stream(ui, a, w),
            Step::Devices => self.accueil_devices(ui, a, w),
            Step::Scenes => self.accueil_themes(ui, a, w),
            Step::Optimize => self.accueil_optimize(ui),
            Step::Done => return self.accueil_done(ui, a),
        }
        None
    }

    /// Langue de l'interface, gardée dans `user.ini`.
    fn accueil_language(&mut self, ui: &mut egui::Ui) {
        let Some(file) = self.dir.as_ref().map(|d| d.join("user.ini")) else { return };
        let mut names: Vec<(String, String)> = crate::langue::names().into_iter().map(|(t, n)| (n, t)).collect();
        names.sort();
        let current = Config::open(&file, OpenType::Always).map(|c| crate::langue::chosen(&c)).unwrap_or_default();
        if let Some(tag) = combo(ui, "accueil-langue", "Langue", &names, &current, 180.0)
            && let Ok(mut c) = Config::open(&file, OpenType::Always)
        {
            c.set_string("General", "Language", &tag);
            if c.save_safe("tmp", None).is_ok() {
                self.settings = None;
                if !cfg!(test) {
                    crate::langue::set(&tag);
                }
            }
        }
        ui.label(RichText::new(icon::GLOBE).font(FontId::proportional(18.0)).color(ICON()));
    }

    fn accueil_welcome(&mut self, ui: &mut egui::Ui, w: f32) {
        let kind = self.autoconfig.as_ref().map(|w| w.w.kind);
        let mut pick = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let size = vec2(cells(3, w), 178.0);
            for (k, glyph, title, text) in [
                (
                    Kind::Streaming,
                    icon::BROADCAST,
                    "Diffuser en direct",
                    "Sur Twitch, YouTube, Kick, TikTok ou ailleurs.",
                ),
                (
                    Kind::Recording,
                    icon::RECORD,
                    "Enregistrer des vidéos",
                    "Parties, tutoriels, réunions : sans diffuser.",
                ),
                (
                    Kind::VirtualCam,
                    icon::VIDEO_CAMERA,
                    "Caméra virtuelle",
                    "Vos scènes à la place de votre webcam dans Discord, Teams ou Zoom.",
                ),
            ] {
                if choice(ui, size, kind == Some(k), glyph, title, text) {
                    pick = Some(k);
                }
            }
        });
        if let Some(k) = pick
            && let Some(wz) = self.autoconfig.as_mut()
        {
            wz.w.kind = k;
        }
        ui.add_space(18.0);
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::FOLDER_OPEN).font(FontId::proportional(24.0)).color(ICON()));
                ui.vertical(|ui| {
                    let own = self.has_own_scenes();
                    let title = if own {
                        "Vos scènes d'OBS sont déjà là"
                    } else {
                        "Vous utilisez déjà un autre logiciel ?"
                    };
                    let text = if own {
                        "Le logiciel reprend les scènes et les réglages d'OBS : rien n'est perdu, rien n'est copié."
                    } else {
                        "Reprenez vos scènes de Streamlabs, XSplit ou d'un autre ordinateur."
                    };
                    ui.label(RichText::new(title).font(medium(15.0)).color(TITLE()));
                    ui.label(RichText::new(text).color(PARAGRAPH()));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(self.can_manage(), egui::Button::new("Importer des scènes…")).clicked() {
                        self.import(crate::manage::Kind::Collection);
                    }
                });
            });
        });
    }

    fn accueil_account(&mut self, ui: &mut egui::Ui, w: f32) {
        match self.account.state.clone() {
            State::SignedOut | State::Error(_) => {
                if let State::Error(e) = &self.account.state {
                    ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(WARNING()));
                    ui.add_space(8.0);
                }
                if crate::account::DEFAULT_SITE.is_empty() {
                    field(ui, &mut self.account.site_edit, "Adresse de votre site", "https://…", 420.0, false);
                    ui.add_space(14.0);
                }
                let ready = self.account.has_site();
                let mut pick = None;
                for row in [["twitch", "youtube"], ["kick", "tiktok"]] {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        for id in row {
                            let label = format!("Continuer avec {}", crate::account::platform_label(id));
                            let (r, rect) = choice_box(ui, vec2(cells(2, w), 64.0), false, ready, &label);
                            let dim = |c: Color32| if ready { c } else { c.gamma_multiply(0.4) };
                            let p = ui.painter();
                            p.text(
                                rect.left_center() + vec2(34.0, 0.0),
                                Align2::CENTER_CENTER,
                                glyph(id),
                                FontId::proportional(26.0),
                                dim(crate::chat::color_of(id)),
                            );
                            p.text(
                                rect.left_center() + vec2(66.0, 0.0),
                                Align2::LEFT_CENTER,
                                crate::langue::tr(&label),
                                medium(15.0),
                                dim(TITLE()),
                            );
                            if r.clicked() {
                                pick = Some(id);
                            }
                        }
                    });
                    ui.add_space(GAP - 6.0);
                }
                if let Some(id) = pick {
                    self.account.sign_in_browser(Some(id));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::LOCK_SIMPLE).color(ICON()));
                    ui.label(RichText::new("Vos identifiants restent entre vous et la plateforme.").color(ICON()));
                    if ui.add_enabled(ready, egui::Button::new("Utiliser un code").frame(false)).clicked() {
                        self.account.sign_in();
                    }
                });
            }
            State::Starting | State::Loading => panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Connexion au site…").color(PARAGRAPH()));
                });
            }),
            State::Browser { url } => panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("Terminez la connexion dans votre navigateur").font(medium(16.0)).color(TITLE()),
                    );
                });
                ui.label(RichText::new("Le logiciel reprend tout seul dès que c'est fait.").color(PARAGRAPH()));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button(format!("{}  Rouvrir la page", icon::ARROW_SQUARE_OUT)).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(&url));
                    }
                    if ui.button("Annuler").clicked() {
                        self.account.cancel();
                    }
                });
            }),
            State::Code { user_code, uri, uri_complete, .. } => panel(ui, |ui| {
                ui.label(RichText::new("Entrez ce code sur la page du site :").color(PARAGRAPH()));
                ui.add_space(4.0);
                ui.label(RichText::new(&user_code).font(FontId::monospace(34.0)).color(TITLE()));
                ui.label(RichText::new(&uri).color(ICON()));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button(format!("{}  Ouvrir la page", icon::ARROW_SQUARE_OUT)).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(uri_complete.as_ref().unwrap_or(&uri)));
                    }
                    if ui.button("Copier le code").clicked() {
                        ui.ctx().copy_text(user_code.clone());
                    }
                    if ui.button("Annuler").clicked() {
                        self.account.cancel();
                    }
                });
            }),
            State::SignedIn(p) => panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::CHECK_CIRCLE).font(FontId::proportional(30.0)).color(METER_GREEN()));
                    ui.vertical(|ui| {
                        egui::translate::untranslated(|| {
                            ui.label(RichText::new(&p.name).font(medium(18.0)).color(TITLE()));
                        });
                        ui.label(RichText::new("Compte connecté").color(PARAGRAPH()));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Se déconnecter").clicked() {
                            self.account.sign_out();
                        }
                    });
                });
                ui.add_space(12.0);
                for id in ["twitch", "youtube", "kick", "tiktok"] {
                    let linked = p.platforms.iter().find(|l| l.platform == id);
                    ui.horizontal(|ui| {
                        ui.set_height(30.0);
                        ui.label(
                            RichText::new(glyph(id)).font(FontId::proportional(20.0)).color(crate::chat::color_of(id)),
                        );
                        ui.label(RichText::new(crate::account::platform_label(id)).color(TITLE()));
                        match linked {
                            Some(l) => {
                                let n = if l.display_name.is_empty() { &l.login } else { &l.display_name };
                                egui::translate::untranslated(|| ui.label(RichText::new(n).color(PARAGRAPH())));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(icon::CHECK).color(METER_GREEN()));
                                });
                            }
                            None => {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("Lier sur le site").clicked() {
                                        ui.ctx().open_url(egui::OpenUrl::new_tab(&self.account.site));
                                    }
                                });
                            }
                        }
                    });
                }
            }),
        }
    }

    fn accueil_stream(&mut self, ui: &mut egui::Ui, a: &mut Accueil, w: f32) {
        let Some(wz) = self.autoconfig.as_mut() else { return };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for p in Place::ALL {
                let (g, tint) = match p {
                    Place::Twitch => ("twitch", crate::chat::color_of("twitch")),
                    Place::YouTube => ("youtube", crate::chat::color_of("youtube")),
                    Place::Kick => ("kick", crate::chat::color_of("kick")),
                    Place::TikTok => ("tiktok", crate::chat::color_of("tiktok")),
                    Place::Other => ("", PARAGRAPH()),
                };
                let g = if g.is_empty() { icon::GLOBE } else { glyph(g) };
                if tile(ui, vec2(cells(5, w), 104.0), a.place == Some(p), g, tint, p.name()) && a.place != Some(p) {
                    a.place = Some(p);
                    wz.pick_service(p.service());
                    if p == Place::Other {
                        wz.pick_service(Some("Twitch"));
                    }
                }
            }
        });
        let Some(place) = a.place else { return };
        ui.add_space(18.0);
        panel(ui, |ui| {
            if !place.help().is_empty() {
                ui.add(egui::Label::new(RichText::new(place.help()).color(PARAGRAPH())).wrap());
                ui.add_space(10.0);
            }
            if place == Place::Other {
                let custom = "Personnalisé...".to_owned();
                let mut items = vec![(custom.clone(), String::new())];
                items.extend(wz.services().into_iter().map(|n| (n.clone(), n)));
                let cur = if wz.st.custom { String::new() } else { wz.st.service.clone() };
                ui.label(RichText::new("Service").color(PARAGRAPH()));
                ui.add_space(2.0);
                if let Some(v) = combo(ui, "accueil-service", "Service", &items, &cur, 420.0) {
                    wz.pick_service((!v.is_empty()).then_some(v.as_str()));
                }
                ui.add_space(12.0);
            }
            if wz.st.custom {
                field(ui, &mut wz.st.custom_server, "Adresse du serveur", "rtmps://…", 420.0, false);
                ui.add_space(12.0);
            }
            if wz.st.auth.is_some() {
                ui.label(
                    RichText::new(format!("{}  Compte relié dans OBS, repris ici", icon::CHECK_CIRCLE))
                        .color(METER_GREEN()),
                );
            } else {
                let link = match place {
                    Place::Kick => Some("https://dashboard.kick.com".to_owned()),
                    Place::TikTok => Some("https://livecenter.tiktok.com/producer".to_owned()),
                    _ => wz.key_link(),
                };
                let hidden = !wz.st.show_key;
                field(ui, &mut wz.st.key, "Clé de stream", "", 420.0, hidden);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let eye = if hidden { icon::EYE } else { icon::EYE_SLASH };
                    let text = if hidden { "Afficher" } else { "Masquer" };
                    if ui.button(format!("{eye}  {text}")).clicked() {
                        wz.st.show_key = hidden;
                    }
                    if let Some(url) = link
                        && ui.button(format!("{}  Récupérer ma clé", icon::ARROW_SQUARE_OUT)).clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                    if let Some(i) = wz.st.site.button(ui, place.key()) {
                        wz.st.key = i.key;
                        if wz.st.custom && !i.server.is_empty() {
                            wz.st.custom_server = i.server;
                        }
                    }
                });
            }
            if let Some((_, hint)) = place.chat() {
                ui.add_space(16.0);
                field(ui, &mut a.channel, "Votre chaîne (facultatif)", hint, 420.0, false);
                ui.label(RichText::new("Son chat et ses alertes s'affichent dans le logiciel.").small().color(ICON()));
            }
        });
    }

    /// Périphérique d'une piste globale : `disabled`, `default` ou le sien.
    fn global_device(&self, key: &str) -> (String, Option<String>) {
        let s = self.loaded.as_ref().ok().and_then(|l| l.globals.iter().find(|(k, _)| k == key));
        match s {
            None => ("disabled".into(), None),
            Some((_, s)) => {
                let id = match s.settings.get_string("device_id") {
                    "" => "default",
                    v => v,
                };
                (id.to_owned(), Some(s.uuid.clone()))
            }
        }
    }

    fn accueil_devices(&mut self, ui: &mut egui::Ui, a: &mut Accueil, w: f32) {
        let Some(devices) = a.devices.clone() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Recherche de vos périphériques…").color(PARAGRAPH()));
            });
            return;
        };
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        let half = cells(2, w);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(half);
                // Pistes globales d'OBS : Micro/Aux et Audio du bureau.
                for (n, glyph, title, list) in [
                    (2, icon::MICROPHONE, "Micro", &devices.inputs),
                    (0, icon::SPEAKER_HIGH, "Son de l'ordinateur", &devices.outputs),
                ] {
                    self.accueil_audio(ui, a, n, glyph, title, list);
                    ui.add_space(GAP - 6.0);
                }
            });
            ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(half);
                self.accueil_camera(ui, a, &devices.cameras);
            });
        });
    }

    fn accueil_audio(
        &mut self,
        ui: &mut egui::Ui,
        a: &mut Accueil,
        n: usize,
        glyph: &str,
        title: &str,
        list: &[(String, String)],
    ) {
        let (key, input, _, name) = crate::settings_audio::GLOBALS[n];
        let (current, uuid) = self.global_device(key);
        let mut items = vec![("Désactivé".to_owned(), "disabled".to_owned()), ("Par défaut".into(), "default".into())];
        items.extend(list.iter().cloned());
        if !items.iter().any(|(_, v)| *v == current) {
            items.push(("Périphérique débranché".into(), current.clone()));
        }
        let peak = uuid
            .as_deref()
            .and_then(crate::audio::latest_levels)
            .map_or(f32::NEG_INFINITY, |l| l.peak.iter().copied().fold(f32::NEG_INFINITY, f32::max));
        let mut pick = None;
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).font(FontId::proportional(20.0)).color(ACCENT()));
                ui.label(RichText::new(title).font(medium(16.0)).color(TITLE()));
            });
            ui.add_space(6.0);
            pick = combo(ui, key, title, &items, &current, ui.available_width());
            ui.add_space(10.0);
            level_bar(ui, key, peak);
            ui.add_space(4.0);
            if input {
                a.heard |= peak > -45.0;
                let (text, color) = if current == "disabled" {
                    ("Sans micro, vos spectateurs ne vous entendront pas.", ICON())
                } else if a.heard {
                    ("Le micro vous entend.", METER_GREEN())
                } else {
                    ("Parlez : la barre doit bouger.", PARAGRAPH())
                };
                ui.label(RichText::new(text).color(color));
            } else {
                ui.label(RichText::new("Le jeu, la musique et les notifications.").color(PARAGRAPH()));
            }
        });
        if let Some(id) = pick {
            let kind = if input { "wasapi_input_capture" } else { "wasapi_output_capture" };
            if input {
                a.heard = false;
            }
            if let Some(doc) = self.doc.as_mut() {
                doc.reset_audio_device(key, kind, &id, name);
            }
            self.refresh();
        }
    }

    fn accueil_camera(&mut self, ui: &mut egui::Ui, a: &mut Accueil, list: &[(String, String)]) {
        let ours = a.camera.as_ref().map(|c| c.0.clone());
        // Une caméra déjà dans la collection : elle reste telle quelle.
        let existing = self
            .loaded
            .as_ref()
            .ok()
            .and_then(|l| l.sources.iter().find(|s| s.id == "dshow_input" && Some(&s.uuid) != ours.as_ref()))
            .cloned();
        let mut items = vec![match &existing {
            Some(s) => (format!("Garder « {} »", s.name), String::new()),
            None => ("Aucune caméra".to_owned(), String::new()),
        }];
        items.extend(list.iter().cloned());
        let current = a.camera.as_ref().map(|c| c.1.clone()).unwrap_or_default();
        let mut pick = None;
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::VIDEO_CAMERA).font(FontId::proportional(20.0)).color(ACCENT()));
                ui.label(RichText::new("Caméra").font(medium(16.0)).color(TITLE()));
            });
            ui.add_space(6.0);
            pick = combo(ui, "accueil-camera", "Caméra", &items, &current, ui.available_width());
            ui.add_space(10.0);
            let size = vec2(ui.available_width(), ui.available_width() * 9.0 / 16.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter().rect_filled(rect, 6.0, WRAPPER());
            let src = ours.as_ref().and_then(|u| self.loaded.as_ref().ok()?.source(u).cloned()).or(existing);
            let shown = src.as_ref().and_then(|s| {
                let l = self.loaded.as_ref().ok()?;
                self.video.as_mut()?.source(ui.ctx(), l, s)
            });
            match shown {
                Some((tex, size)) => {
                    crate::video::paint_fit(&ui.painter().with_clip_rect(rect), tex, size, rect.shrink(2.0));
                }
                None => {
                    let (g, text) = match src {
                        Some(_) => (icon::HOURGLASS_MEDIUM, "En attente de l'image…"),
                        None => (icon::VIDEO_CAMERA, "Choisissez une caméra pour la voir ici"),
                    };
                    let p = ui.painter();
                    let c = rect.center();
                    p.text(c - vec2(0.0, 14.0), Align2::CENTER_CENTER, g, FontId::proportional(34.0), ICON());
                    p.text(
                        c + vec2(0.0, 22.0),
                        Align2::CENTER_CENTER,
                        crate::langue::tr(text),
                        text_font(13.0),
                        ICON(),
                    );
                }
            }
        });
        if let Some(id) = pick {
            self.accueil_pick_camera(a, &id);
        }
    }

    /// La caméra choisie entre dans la scène affichée ; « Aucune » la retire.
    fn accueil_pick_camera(&mut self, a: &mut Accueil, id: &str) {
        let scene = self.scene.clone();
        let Some(doc) = self.doc.as_mut() else { return };
        match (a.camera.take(), id.is_empty()) {
            (Some((uuid, _)), true) => {
                doc.remove_source(&uuid);
            }
            (Some((uuid, _)), false) => {
                doc.edit_source_quiet(&uuid, |s| s.settings.set_string("video_device_id", id));
                a.camera = Some((uuid, id.to_owned()));
            }
            (None, true) => {}
            (None, false) => {
                let canvas = doc.base();
                let (cw, ch) = canvas.size_f32();
                if let Some((uuid, item)) = doc.add_new_source(&scene, "dshow_input", "Caméra", true) {
                    doc.edit_source_quiet(&uuid, |s| s.settings.set_string("video_device_id", id));
                    // En bas à gauche, un peu moins d'un tiers de l'image.
                    let size = (cw * 0.29, cw * 0.29 * 9.0 / 16.0);
                    doc.edit_item_quiet(&scene, item, |it| {
                        it.align = Alignment::TOP_LEFT;
                        it.bounds_type = BoundsType::ScaleInner;
                        it.bounds_align = Alignment::CENTER;
                        let at = obs_data::Vec2::new(cw * 0.02, ch - cw * 0.02 - size.1);
                        it.pos = obs_scene::item::pos_from_absolute(at, canvas);
                        it.bounds = obs_scene::item::size_from_absolute(obs_data::Vec2::new(size.0, size.1), canvas);
                    });
                    a.camera = Some((uuid, id.to_owned()));
                }
            }
        }
        self.refresh();
    }

    fn accueil_themes(&mut self, ui: &mut egui::Ui, a: &mut Accueil, w: f32) {
        let running = self.alerts_ui.server.is_some();
        let done = !a.made.is_empty();
        if done {
            ui.label(RichText::new(format!("{}  Les scènes sont créées.", icon::CHECK_CIRCLE)).color(METER_GREEN()));
            ui.add_space(8.0);
        } else if !running {
            ui.label(
                RichText::new(format!(
                    "{}  Les thèmes sont indisponibles : le serveur local des overlays n'a pas démarré.",
                    icon::WARNING
                ))
                .color(WARNING()),
            );
            ui.add_space(8.0);
        }
        // « Sobre » d'abord, puis garder ses scènes, puis les autres.
        let sober = THEMES.iter().position(|t| t.id == "sobre").unwrap_or(0);
        let mut list = vec![Some(sober), None];
        list.extend((0..THEMES.len()).filter(|i| *i != sober).map(Some));
        let width = cells(3, w);
        let ph = (width - 20.0) * 9.0 / 16.0;
        for row in list.chunks(3) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for c in row {
                    let (title, text) = match c {
                        Some(i) => (THEMES[*i].name, THEMES[*i].desc),
                        None if a.fresh.is_none() => ("Garder mes scènes", "Rien n'est ajouté."),
                        None => ("Commencer à vide", "Une seule scène, à remplir vous-même."),
                    };
                    let enabled = !done && (c.is_none() || running);
                    let (r, rect) = choice_box(ui, vec2(width, ph + 84.0), a.theme == *c, enabled, title);
                    let pic = Rect::from_min_size(rect.min + Vec2::splat(10.0), vec2(width - 20.0, ph));
                    let p = ui.painter().with_clip_rect(rect);
                    match c {
                        Some(i) => theme_preview(&p.with_clip_rect(pic), pic, &THEMES[*i]),
                        None => {
                            p.rect(pic, 4.0, WRAPPER(), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
                            p.text(
                                pic.center(),
                                Align2::CENTER_CENTER,
                                icon::STACK,
                                FontId::proportional(38.0),
                                ICON(),
                            );
                        }
                    }
                    // Coche par-dessus l'image.
                    if a.theme == *c {
                        let c = rect.right_top() + vec2(-20.0, 20.0);
                        p.circle_filled(c, 10.0, ACCENT());
                        p.text(c, Align2::CENTER_CENTER, icon::CHECK, FontId::proportional(12.0), TITLE());
                    }
                    let t = Rect::from_min_max(
                        Pos2::new(rect.left() + 12.0, pic.bottom() + 8.0),
                        rect.max - vec2(12.0, 6.0),
                    );
                    let y = lines(ui, t, title, medium(15.0), TITLE());
                    lines(ui, t.with_min_y(y + 2.0), text, text_font(12.0), PARAGRAPH());
                    if r.clicked() {
                        a.theme = *c;
                    }
                }
            });
            ui.add_space(GAP - 6.0);
        }
        if a.theme.is_none() || done {
            return;
        }
        ui.add_space(6.0);
        panel(ui, |ui| {
            ui.label(RichText::new("À l'écran pendant le direct").font(medium(15.0)).color(TITLE()));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (c, text) in [
                    (Capture::Game, "Mon jeu, trouvé tout seul"),
                    (Capture::Screen, "Tout mon écran"),
                    (Capture::Nothing, "Je choisirai plus tard"),
                ] {
                    if ui.radio(a.capture == c, text).clicked() {
                        a.capture = c;
                    }
                    ui.add_space(10.0);
                }
            });
            ui.add_space(10.0);
            field(ui, &mut self.alerts_ui.theme.name, "Pseudo affiché", "votre pseudo", 320.0, false);
        });
    }

    fn accueil_optimize(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(wz) = self.autoconfig.as_mut() else { return };
        match wz.status() {
            Status::Idle => panel(ui, |ui| {
                ui.label(RichText::new("Je préfère").font(medium(15.0)).color(TITLE()));
                ui.add_space(4.0);
                for (i, text) in [
                    (0, "Une image fluide : 60 images par seconde si l'ordinateur suit"),
                    (1, "Une image nette : la plus haute résolution possible"),
                    (3, "Épargner l'ordinateur : 30 images par seconde"),
                ] {
                    if ui.radio(wz.fps_idx == i, text).clicked() {
                        wz.fps_idx = i;
                    }
                }
                if wz.w.kind == Kind::Streaming {
                    ui.add_space(14.0);
                    let ready = wz.stream_ready();
                    let mut on = wz.st.bandwidth && ready;
                    let r = ui.add_enabled(ready, egui::Checkbox::new(&mut on, "Essayer aussi ma connexion Internet"));
                    if r.changed() {
                        wz.st.bandwidth = on;
                    }
                    let text = if ready {
                        "Un signal d'essai sans son part vers votre plateforme pendant quelques secondes. Twitch et \
                         YouTube ne le montrent pas ; ailleurs, il peut apparaître sur votre chaîne."
                    } else {
                        "Sans clé de stream, seul l'ordinateur est essayé."
                    };
                    ui.add(egui::Label::new(RichText::new(text).small().color(ICON())).wrap());
                }
            }),
            Status::Running { label, sub, progress } => panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(label).font(medium(15.0)).color(TITLE()));
                });
                ui.add_space(4.0);
                ui.label(RichText::new(sub).color(PARAGRAPH()));
                ui.add_space(10.0);
                ui.add(egui::ProgressBar::new(progress.clamp(0, 100) as f32 / 100.0).show_percentage());
                ctx.request_repaint_after(Duration::from_millis(100));
            }),
            Status::Failed(e) => panel(ui, |ui| {
                ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(WARNING()));
            }),
            Status::Done(rows) => panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::CHECK_CIRCLE).font(FontId::proportional(24.0)).color(METER_GREEN()));
                    ui.label(RichText::new("Voici les réglages conseillés").font(medium(16.0)).color(TITLE()));
                });
                ui.add_space(10.0);
                egui::Grid::new("accueil-resultats").num_columns(2).spacing([28.0, 8.0]).show(ui, |ui| {
                    for (k, v) in &rows {
                        ui.label(RichText::new(k).color(ICON()));
                        ui.label(RichText::new(v).color(TITLE()));
                        ui.end_row();
                    }
                });
            }),
        }
    }

    fn accueil_done(&mut self, ui: &mut egui::Ui, a: &Accueil) -> Option<Go> {
        let steps = self.accueil_steps();
        let mut go = None;
        let none = || "Pas encore réglé".to_owned();
        let device = |list: fn(&Devices) -> &Vec<(String, String)>, id: &str| match id {
            "disabled" => None,
            "default" => Some("Par défaut".to_owned()),
            id => Some(
                a.devices
                    .as_ref()
                    .and_then(|d| list(d).iter().find(|(_, v)| v == id).map(|(n, _)| n.clone()))
                    .unwrap_or_else(|| "Périphérique débranché".into()),
            ),
        };
        let mic = device(|d| &d.inputs, &self.global_device(crate::settings_audio::GLOBALS[2].0).0);
        let has_camera =
            a.camera.is_some() || self.loaded.as_ref().is_ok_and(|l| l.sources.iter().any(|s| s.id == "dshow_input"));
        let service = self
            .autoconfig
            .as_ref()
            .filter(|w| w.stream_ready())
            .map(|w| if w.st.custom { "Adresse personnalisée".to_owned() } else { w.st.service.clone() });
        let rows = [
            (Step::Account, icon::USER_CIRCLE, "Compte", self.account.profile().map(|p| p.name.clone())),
            (Step::Stream, icon::BROADCAST, "Plateforme", service),
            (Step::Devices, icon::MICROPHONE, "Micro", mic),
            (Step::Devices, icon::VIDEO_CAMERA, "Caméra", has_camera.then(|| "Ajoutée à vos scènes".to_owned())),
            (
                Step::Scenes,
                icon::STACK,
                "Scènes",
                match &self.loaded {
                    Ok(l) if l.scenes.len() > 1 => Some(format!("{} scènes", l.scenes.len())),
                    _ if self.has_own_scenes() => Some("Vos scènes d'OBS".to_owned()),
                    _ => None,
                },
            ),
            (
                Step::Optimize,
                icon::GAUGE,
                "Qualité",
                self.profile.as_ref().filter(|_| a.tuned).map(|p| format!("{}×{}, {}", p.output.0, p.output.1, p.fps)),
            ),
        ];
        panel(ui, |ui| {
            let mut first = true;
            for (step, glyph, name, value) in rows {
                if !steps.contains(&step) {
                    continue;
                }
                if !std::mem::take(&mut first) {
                    ui.separator();
                }
                ui.horizontal(|ui| {
                    ui.set_height(36.0);
                    let (mark, color) = match value {
                        Some(_) => (icon::CHECK_CIRCLE, METER_GREEN()),
                        None => (icon::MINUS, ICON()),
                    };
                    ui.label(RichText::new(mark).font(FontId::proportional(20.0)).color(color));
                    ui.add_space(6.0);
                    ui.label(RichText::new(glyph).font(FontId::proportional(18.0)).color(PARAGRAPH()));
                    ui.allocate_ui_with_layout(vec2(140.0, 36.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(140.0);
                        ui.label(RichText::new(name).font(medium(15.0)).color(TITLE()));
                    });
                    let set = value.is_some();
                    ui.label(RichText::new(value.unwrap_or_else(none)).color(if set { PARAGRAPH() } else { ICON() }));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let b = ui.button(if set { "Modifier" } else { "Régler" });
                        let label = format!("Revenir à « {} »", step.name());
                        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
                        if b.clicked() {
                            go = Some(Go::To(step));
                        }
                    });
                });
            }
        });
        ui.add_space(12.0);
        ui.label(
            RichText::new("Une courte visite montre ensuite où sont vos scènes, vos sources, le son et le direct.")
                .color(ICON()),
        );
        go
    }
}

/// Icône d'une plateforme.
fn glyph(id: &str) -> &'static str {
    match id {
        "kick" => "K",
        id => crate::account::platform_glyph(id),
    }
}

/// Les pages, à gauche : les pages vues se rouvrent d'un clic.
fn rail(ui: &mut egui::Ui, a: &Accueil, steps: &[Step], current: usize) -> Option<Go> {
    let mut go = None;
    ui.horizontal(|ui| {
        logo(ui, 34.0);
        ui.add_space(4.0);
        ui.label(RichText::new("OBS Studio").font(medium(19.0)).color(TITLE()));
    });
    ui.add_space(34.0);
    for (i, s) in steps.iter().enumerate() {
        let open = i <= a.reached && i != current;
        let sense = if open { Sense::click() } else { Sense::hover() };
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), sense);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, open, i == current, s.name()));
        let c = Pos2::new(rect.left() + 15.0, rect.center().y);
        let p = ui.painter();
        // Trait vers la page suivante.
        if i + 1 < steps.len() {
            let to = c + vec2(0.0, 46.0 + ui.spacing().item_spacing.y);
            let col = if i < current { ACCENT() } else { BORDER() };
            p.line_segment([c + vec2(0.0, 15.0), to - vec2(0.0, 15.0)], Stroke::new(2.0, col));
        }
        if i < current {
            p.circle_filled(c, 13.0, ACCENT());
            p.text(c, Align2::CENTER_CENTER, icon::CHECK, FontId::proportional(14.0), TITLE());
        } else {
            let (edge, text) = if i == current { (ACCENT(), TITLE()) } else { (BORDER(), ICON()) };
            p.circle_stroke(c, 13.0, Stroke::new(2.0, edge));
            p.text(c, Align2::CENTER_CENTER, (i + 1).to_string(), medium(13.0), text);
        }
        let color = if i == current {
            TITLE()
        } else if open {
            mix(PARAGRAPH(), TITLE(), fade(ui.ctx(), r.id, r.hovered(), HOVER_TIME))
        } else {
            ICON()
        };
        let font = if i == current { medium(15.0) } else { FontId::proportional(text_size(15.0)) };
        ui.painter().text(c + vec2(28.0, 0.0), Align2::LEFT_CENTER, crate::langue::tr(s.name()), font, color);
        if open && r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            go = Some(Go::To(*s));
        }
    }
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        ui.label(RichText::new("Le menu Outils le rouvre à tout moment.").small().color(ICON()));
        let b = egui::Button::new(RichText::new("Passer l'accueil").color(PARAGRAPH())).frame(false);
        if ui.add(b).clicked() {
            go = Some(Go::Quit);
        }
    });
    go
}

// ------------------------------------------------------------------ visite

/// Ce que la visite montre : un bloc, un titre, une phrase.
const TOUR: [(Dock, &str, &str); 5] = [
    (
        Dock::Preview,
        "Votre image",
        "Ce que verront vos spectateurs. Déplacez et agrandissez chaque source à la souris.",
    ),
    (Dock::Scenes, "Vos scènes", "Un clic change de scène : démarrage, en direct, pause, fin."),
    (
        Dock::Sources,
        "Vos sources",
        "Ce que contient la scène : jeu, caméra, textes, images. Le bouton + en ajoute une.",
    ),
    (Dock::Mixer, "Votre son", "Le volume du micro et de l'ordinateur. Le vert bouge, le rouge sature."),
    (Dock::Controls, "C'est ici que tout commence", "« Commencer le streaming » vous met en direct."),
];

impl App {
    /// La visite, par-dessus le logiciel : un bloc éclairé à la fois.
    pub(crate) fn tour_ui(&mut self, ctx: &egui::Context) {
        let Some(mut i) = self.tour else { return };
        // Les blocs fermés ou détachés sont passés.
        while i < TOUR.len() && !self.dock_rects.contains_key(&TOUR[i].0) {
            // Première image après l'accueil : rien n'est encore dessiné.
            if self.dock_rects.is_empty() {
                ctx.request_repaint();
                return;
            }
            i += 1;
        }
        let Some((dock, title, text)) = TOUR.get(i) else {
            self.tour = None;
            return;
        };
        // La barre de titre du bloc avec lui ; l'image n'en a pas.
        let mut target = self.dock_rects[dock];
        if *dock != Dock::Preview {
            target.min.y -= crate::layout::TITLE_HEIGHT;
        }
        let target = target.expand(2.0);
        let screen = ctx.content_rect();
        let mut next = i;
        egui::Area::new(egui::Id::unique("visite")).order(egui::Order::Foreground).fixed_pos(screen.min).show(
            ctx,
            |ui| {
                let (_, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
                let p = ui.painter();
                let shade = Color32::from_black_alpha(170);
                for r in [
                    Rect::from_min_max(screen.min, Pos2::new(screen.right(), target.top())),
                    Rect::from_min_max(Pos2::new(screen.left(), target.bottom()), screen.max),
                    Rect::from_min_max(
                        Pos2::new(screen.left(), target.top()),
                        Pos2::new(target.left(), target.bottom()),
                    ),
                    Rect::from_min_max(
                        Pos2::new(target.right(), target.top()),
                        Pos2::new(screen.right(), target.bottom()),
                    ),
                ] {
                    p.rect_filled(r, 0.0, shade);
                }
                p.rect_stroke(target, 4.0, Stroke::new(2.0, ACCENT()), StrokeKind::Outside);
                // La bulle, là où il y a de la place.
                let size = vec2(330.0, 150.0);
                let x = target.center().x.clamp(screen.left() + 175.0, screen.right() - 175.0) - size.x / 2.0;
                let at = if target.height() > screen.height() * 0.5 {
                    target.center() - size / 2.0
                } else if target.top() - screen.top() > size.y + 20.0 {
                    Pos2::new(x, target.top() - size.y - 14.0)
                } else {
                    Pos2::new(x, target.bottom() + 14.0)
                };
                let rect = Rect::from_min_size(at, size);
                let p = ui.painter();
                p.rect(rect, 8.0, SECTION(), Stroke::new(1.0, BORDER()), StrokeKind::Inside);
                let mut ui = ui
                    .new_child(egui::UiBuilder::new().max_rect(rect.shrink(16.0)).layout(Layout::top_down(Align::Min)));
                ui.label(RichText::new(*title).font(medium(16.0)).color(TITLE()));
                ui.add(egui::Label::new(RichText::new(*text).color(PARAGRAPH())).wrap());
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} / {}", i + 1, TOUR.len())).color(ICON()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let last = i + 1 == TOUR.len();
                            let b = egui::Button::new(
                                RichText::new(if last { "Terminer" } else { "Suivant" }).color(TITLE()),
                            )
                            .fill(PRIMARY());
                            if ui.add(b).clicked() {
                                next = i + 1;
                            }
                            if !last && ui.button("Passer la visite").clicked() {
                                next = TOUR.len();
                            }
                        });
                    });
                });
            },
        );
        self.tour = (next < TOUR.len()).then_some(next);
    }
}
