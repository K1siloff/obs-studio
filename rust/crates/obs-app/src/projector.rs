//! Projecteurs d'OBS (`OBSProjector`, `OBSBasic_Projectors.cpp`) :
//! aperçu, programme, scène ou source dans une fenêtre à part, en plein
//! écran sur l'écran choisi ou en fenêtre (480 × 270 au départ).
//!
//! Clic droit comme dans OBS : « Plein écran » (écrans « nom : L×H @ x,y »),
//! « Fenêtré » ou « Ajuster la fenêtre au contenu », « Toujours au premier
//! plan » (`ProjectorAlwaysOnTop` par défaut), « Fermer » ; Échap ferme.
//! `HideProjectorCursor` cache le pointeur en plein écran. Le contenu est
//! celui de l'aperçu : images et couleurs dessinées, cadres nommés pour les
//! sources que le moteur vidéo rendra (phase 4).
//!
//! Comme `OpenProjector` : 10 écrans au plus, `CloseExistingProjectors`
//! ferme le projecteur déjà en plein écran sur l'écran choisi. Les
//! projecteurs ouverts sont rangés dans la collection (`saved_projectors`,
//! géométrie au format `QWidget::saveGeometry` en base64) et rouverts au
//! chargement si `SaveProjectors` est coché.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Color32, Rect, Vec2};
use egui_phosphor::regular as icon;
use obs_config::{Config, OpenType};

/// Ce que montre un projecteur (`ProjectorType`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjKind {
    Preview,
    Program,
    Scene(String),
    /// Identifiant de la source.
    Source(String),
    Multiview,
}

/// Écran proposé dans les menus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub label: String,
    pub pos: (i32, i32),
    pub size: (i32, i32),
}

/// `GetProjectorMenuMonitorsFormatted` : « nom : L×H @ x,y », « Moniteur n »
/// sans nom.
pub fn screen_label(i: usize, name: &str, w: i32, h: i32, x: i32, y: i32) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = if name.is_empty() { format!("Moniteur {}", i + 1) } else { name };
    format!("{name}: {w}x{h} @ {x},{y}")
}

pub fn screens() -> Vec<Screen> {
    obs_platform::capture::monitors()
        .iter()
        .enumerate()
        .map(|(i, m)| Screen {
            label: screen_label(i, &m.name, m.width, m.height, m.x, m.y),
            pos: (m.x, m.y),
            size: (m.width, m.height),
        })
        .collect()
}

/// Titre de la fenêtre (`UpdateProjectorTitle`).
pub fn title(kind: &ProjKind, source_name: &str) -> String {
    match kind {
        ProjKind::Scene(n) => format!("Projecteur - Scène : {n}"),
        ProjKind::Source(_) => format!("Projecteur - Source : {source_name}"),
        ProjKind::Preview => "Projecteur - Aperçu".into(),
        ProjKind::Program => "Projecteur - Programme".into(),
        ProjKind::Multiview => "Projecteur - Vue Multiple".into(),
    }
}

/// `GetScaleAndCenterPos` puis `ResizeToContent` : taille de fenêtre qui
/// épouse le contenu sans bandes.
pub fn fit_to_content(content: (u32, u32), window: Vec2) -> Vec2 {
    let (cx, cy) = (content.0.max(1) as f32, content.1.max(1) as f32);
    let scale = (window.x / cx).min(window.y / cy);
    Vec2::new(cx * scale, cy * scale)
}

/// Réglages des projecteurs (`[BasicWindow]` de `user.ini`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ProjCfg {
    on_top: bool,
    hide_cursor: bool,
    close_existing: bool,
    save: bool,
}

fn settings(dir: Option<&std::path::Path>) -> ProjCfg {
    let c = dir.and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok());
    let b = |k: &str| c.as_ref().is_some_and(|c| c.get_bool("BasicWindow", k));
    ProjCfg {
        on_top: b("ProjectorAlwaysOnTop"),
        hide_cursor: b("HideProjectorCursor"),
        close_existing: b("CloseExistingProjectors"),
        save: b("SaveProjectors"),
    }
}

/// `ProjectorType` d'OBS.
pub fn type_value(kind: &ProjKind) -> i64 {
    match kind {
        ProjKind::Source(_) => 0,
        ProjKind::Scene(_) => 1,
        ProjKind::Preview => 2,
        ProjKind::Program => 3,
        ProjKind::Multiview => 4,
    }
}

/// Rectangle Qt : x, y, largeur, hauteur (pixels logiques).
pub type QRect = [i32; 4];

/// Contenu de `QWidget::saveGeometry` (version 3.0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QtGeometry {
    pub frame: QRect,
    pub normal: QRect,
    pub screen: i32,
    pub maximized: bool,
    pub fullscreen: bool,
    pub screen_width: i32,
    /// Zone cliente (versions 3 et plus).
    pub geometry: Option<QRect>,
}

const QT_GEOMETRY_MAGIC: u32 = 0x01D9_D0CB;

impl QtGeometry {
    /// `saveGeometry` : flux `QDataStream` gros-boutiste en base64. Les
    /// états sont écrits comme Qt les écrit (`windowState() & Qt::WindowMaximized`
    /// vaut 2, `& Qt::WindowFullScreen` vaut 4).
    pub fn to_base64(&self) -> String {
        use base64::Engine;
        let mut b = Vec::with_capacity(66);
        b.extend_from_slice(&QT_GEOMETRY_MAGIC.to_be_bytes());
        b.extend_from_slice(&3u16.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        let rect = |b: &mut Vec<u8>, r: QRect| {
            for v in [r[0], r[1], r[0] + r[2] - 1, r[1] + r[3] - 1] {
                b.extend_from_slice(&v.to_be_bytes());
            }
        };
        rect(&mut b, self.frame);
        rect(&mut b, self.normal);
        b.extend_from_slice(&self.screen.to_be_bytes());
        b.push(if self.maximized { 2 } else { 0 });
        b.push(if self.fullscreen { 4 } else { 0 });
        b.extend_from_slice(&self.screen_width.to_be_bytes());
        rect(&mut b, self.geometry.unwrap_or(self.normal));
        base64::engine::general_purpose::STANDARD.encode(b)
    }

    /// `restoreGeometry` : versions 1 à 3.
    pub fn from_base64(s: &str) -> Option<Self> {
        use base64::Engine;
        let b = base64::engine::general_purpose::STANDARD.decode(s.trim()).ok()?;
        let mut r = Reader { b: &b, at: 0 };
        if r.u32()? != QT_GEOMETRY_MAGIC {
            return None;
        }
        let major = r.u16()?;
        r.u16()?;
        let frame = r.rect()?;
        let normal = r.rect()?;
        let screen = r.u32()? as i32;
        let maximized = r.u8()? != 0;
        let fullscreen = r.u8()? != 0;
        let screen_width = if major > 1 { r.u32()? as i32 } else { 0 };
        let geometry = if major > 2 { r.rect() } else { None };
        Some(Self { frame, normal, screen, maximized, fullscreen, screen_width, geometry })
    }
}

/// Lecture d'un flux `QDataStream` gros-boutiste.
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let r = self.b.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(r)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take::<1>()?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take()?))
    }

    /// `QRect` : gauche, haut, droite, bas (bords compris).
    fn rect(&mut self) -> Option<QRect> {
        let mut v = [0i32; 4];
        for x in &mut v {
            *x = self.u32()? as i32;
        }
        Some([v[0], v[1], v[2] - v[0] + 1, v[3] - v[1] + 1])
    }
}

pub struct Projector {
    pub id: u64,
    pub kind: ProjKind,
    /// Écran en plein écran, sinon fenêtré.
    pub monitor: Option<usize>,
    pub on_top: bool,
    /// « Toujours au premier plan » choisi dans le menu du projecteur
    /// (`alwaysOnTopOverridden`).
    pub on_top_overridden: bool,
    hide_cursor: bool,
    opened: bool,
    /// Changement demandé par le menu, appliqué à l'image suivante.
    pending: Option<Change>,
    inner: Option<Vec2>,
    /// Cadre et zone cliente de la fenêtre (points).
    frame: Option<Rect>,
    client: Option<Rect>,
    /// Géométrie rangée, pour la première ouverture.
    pub(crate) restore: Option<QtGeometry>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Fullscreen(usize),
    Windowed,
    Resize,
    OnTop(bool),
}

impl App {
    /// `OpenProjector` : nouvelle fenêtre de projecteur.
    pub(crate) fn open_projector(&mut self, kind: ProjKind, monitor: Option<usize>) {
        self.open_projector_in(kind, monitor, screens().len());
    }

    pub(crate) fn open_projector_in(
        &mut self,
        kind: ProjKind,
        monitor: Option<usize>,
        screens: usize,
    ) -> Option<&mut Projector> {
        // « seriously?  10 monitors? »
        if monitor.is_some_and(|m| m > 9 || m >= screens) {
            return None;
        }
        let cfg = settings(self.dir.as_deref());
        if cfg.close_existing && monitor.is_some() {
            self.projectors.retain(|p| p.monitor != monitor);
        }
        self.next_projector += 1;
        self.projectors.push(Projector {
            id: self.next_projector,
            kind,
            monitor,
            on_top: cfg.on_top,
            on_top_overridden: false,
            hide_cursor: cfg.hide_cursor,
            opened: false,
            pending: None,
            inner: None,
            frame: None,
            client: None,
            restore: None,
        });
        self.projectors.last_mut()
    }

    /// `LoadSavedProjectors` : projecteurs rangés dans la collection,
    /// rouverts si `SaveProjectors` est coché ; sinon la liste rangée sera
    /// vidée à la prochaine sauvegarde, comme dans OBS.
    pub(crate) fn load_saved_projectors(&mut self) {
        self.projectors.clear();
        let saved = self.doc.as_ref().map(|d| d.saved_projectors()).unwrap_or_default();
        if settings(self.dir.as_deref()).save && !saved.is_empty() {
            let n = screens().len();
            for d in saved {
                let name = d.get_string("name").to_owned();
                let kind = match d.get_int("type") {
                    0 => match self.loaded.as_ref().ok().and_then(|l| l.sources.iter().find(|s| s.name == name)) {
                        Some(s) => ProjKind::Source(s.uuid.clone()),
                        None => continue,
                    },
                    1 if self.loaded.as_ref().is_ok_and(|l| l.scene(&name).is_some()) => ProjKind::Scene(name),
                    1 => continue,
                    2 => ProjKind::Preview,
                    3 => ProjKind::Program,
                    4 => ProjKind::Multiview,
                    _ => continue,
                };
                let monitor = usize::try_from(d.get_int("monitor")).ok();
                let geometry = d.get_string("geometry").to_owned();
                let (on_top, overridden) = (d.get_bool("alwaysOnTop"), d.get_bool("alwaysOnTopOverridden"));
                let Some(p) = self.open_projector_in(kind, monitor, n) else { continue };
                if monitor.is_none() {
                    p.restore = QtGeometry::from_base64(&geometry);
                    if overridden {
                        p.on_top = on_top;
                        p.on_top_overridden = true;
                    }
                }
            }
        }
        let list = self.saved_projectors_data();
        self.projector_sig = sig(&list);
        if let Some(d) = self.doc.as_mut() {
            d.set_saved_projectors(list, false);
        }
    }

    /// `SaveProjectors` : un objet par projecteur ouvert.
    fn saved_projectors_data(&self) -> obs_data::DataArray {
        let mut a = obs_data::DataArray::new();
        let zoom = self.egui_ctx.zoom_factor();
        let native = self.egui_ctx.native_pixels_per_point().unwrap_or(1.0);
        let all = screens();
        for p in &self.projectors {
            let mut d = obs_data::Data::new();
            match &p.kind {
                ProjKind::Scene(n) => d.set_string("name", n),
                ProjKind::Source(u) => d.set_string(
                    "name",
                    self.loaded.as_ref().ok().and_then(|l| l.source(u)).map_or("", |s| s.name.as_str()),
                ),
                _ => {}
            }
            d.set_int("monitor", p.monitor.map_or(-1, |m| m as i64));
            d.set_int("type", type_value(&p.kind));
            d.set_string("geometry", &p.geometry(zoom, native, &all).to_base64());
            if p.on_top_overridden {
                d.set_bool("alwaysOnTop", p.on_top);
            }
            d.set_bool("alwaysOnTopOverridden", p.on_top_overridden);
            a.push(d);
        }
        a
    }

    /// La collection suit les projecteurs ouverts (enregistrée quand ils
    /// changent : ouverture, fermeture, déplacement).
    fn sync_saved_projectors(&mut self) {
        let list = self.saved_projectors_data();
        let s = sig(&list);
        if s != self.projector_sig {
            self.projector_sig = s;
            if let Some(d) = self.doc.as_mut() {
                d.set_saved_projectors(list, true);
            }
        }
    }

    /// Taille du contenu d'un projecteur (`ResizeToContent`).
    fn projector_content(&self, kind: &ProjKind) -> (u32, u32) {
        let Ok(l) = &self.loaded else { return (1920, 1080) };
        let base = (l.base.width, l.base.height);
        match kind {
            ProjKind::Source(uuid) => self.sizes.get(uuid).copied().unwrap_or(base),
            _ => base,
        }
    }

    /// Fenêtres des projecteurs ouverts.
    pub(crate) fn projector_windows(&mut self, ctx: &egui::Context) {
        let list = std::mem::take(&mut self.projectors);
        let mut keep = Vec::new();
        let screens = if list.is_empty() { Vec::new() } else { screens() };
        let ppp = ctx.native_pixels_per_point().unwrap_or(1.0);
        for mut p in list {
            let vid = egui::ViewportId::from_hash_of(("projecteur", p.id));
            let name = match &p.kind {
                ProjKind::Source(u) => {
                    self.loaded.as_ref().ok().and_then(|l| l.source(u)).map(|s| s.name.clone()).unwrap_or_default()
                }
                _ => String::new(),
            };
            let mut b = egui::ViewportBuilder::default()
                .with_title(title(&p.kind, &name))
                .with_min_inner_size([160.0, 90.0])
                .with_window_level(crate::view::window_level(p.on_top));
            if !p.opened {
                b = match p.monitor.and_then(|m| screens.get(m)) {
                    Some(s) => b
                        .with_position([s.pos.0 as f32 / ppp, s.pos.1 as f32 / ppp])
                        .with_inner_size([s.size.0 as f32 / ppp, s.size.1 as f32 / ppp])
                        .with_decorations(false)
                        .with_fullscreen(true),
                    None => match p.restore.as_ref().map(|g| restored_rect(g, ctx, &screens)) {
                        Some((pos, size)) => b.with_position(pos).with_inner_size(size),
                        None => b.with_inner_size([480.0, 270.0]),
                    },
                };
            }
            if let Some(c) = p.pending.take() {
                match c {
                    Change::Fullscreen(m) => {
                        if let Some(s) = screens.get(m) {
                            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Fullscreen(false));
                            ctx.send_viewport_cmd_to(
                                vid,
                                egui::ViewportCommand::OuterPosition(egui::pos2(
                                    s.pos.0 as f32 / ppp,
                                    s.pos.1 as f32 / ppp,
                                )),
                            );
                            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Fullscreen(true));
                            p.monitor = Some(m);
                        }
                    }
                    Change::Windowed => {
                        ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Fullscreen(false));
                        ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Decorations(true));
                        ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::InnerSize(Vec2::new(480.0, 270.0)));
                        p.monitor = None;
                    }
                    Change::Resize => {
                        if let Some(inner) = p.inner {
                            let size = fit_to_content(self.projector_content(&p.kind), inner);
                            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::InnerSize(size));
                        }
                    }
                    Change::OnTop(on) => {
                        p.on_top = on;
                        p.on_top_overridden = true;
                        ctx.send_viewport_cmd_to(
                            vid,
                            egui::ViewportCommand::WindowLevel(crate::view::window_level(on)),
                        );
                    }
                }
            }
            let kind = p.kind.clone();
            let (fullscreen, on_top, hide_cursor) = (p.monitor.is_some(), p.on_top, p.hide_cursor);
            let (close, change, inner) = ctx.show_viewport_immediate(vid, b, |ui, _| {
                let mut close = false;
                let mut change = None;
                egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
                    let area = ui.max_rect();
                    self.projector_content_ui(ui, area, &kind, p.id);
                    let r = ui.interact(area, ui.scope_id().with("projecteur"), egui::Sense::click());
                    if kind == ProjKind::Multiview
                        && let Some(pos) = r.interact_pointer_pos()
                    {
                        if r.double_clicked() {
                            self.multiview_click(area, pos, true);
                        } else if r.clicked() {
                            self.multiview_click(area, pos, false);
                        }
                    }
                    if fullscreen && hide_cursor && r.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                    }
                    r.context_menu(|ui| {
                        ui.set_min_width(220.0);
                        ui.menu_button(format!("{}  Plein écran", icon::CORNERS_OUT), |ui| {
                            for (i, s) in screens.iter().enumerate() {
                                if ui.button(&s.label).clicked() {
                                    change = Some(Change::Fullscreen(i));
                                }
                            }
                        });
                        if fullscreen {
                            if ui.button(format!("{}  Fenêtré", icon::CORNERS_IN)).clicked() {
                                change = Some(Change::Windowed);
                            }
                        } else if ui.button(format!("{}  Ajuster la fenêtre au contenu", icon::FRAME_CORNERS)).clicked()
                        {
                            change = Some(Change::Resize);
                        }
                        let mut top = on_top;
                        if ui.checkbox(&mut top, "Toujours au premier plan").changed() {
                            change = Some(Change::OnTop(top));
                        }
                        if ui.button(format!("{}  Fermer", icon::X)).clicked() {
                            close = true;
                        }
                    });
                });
                let (req, esc, rects) = ui.input(|i| {
                    let v = i.viewport();
                    (v.close_requested(), i.key_pressed(egui::Key::Escape), (v.outer_rect, v.inner_rect))
                });
                (close || req || esc, change, rects)
            });
            p.opened = true;
            p.inner = inner.1.map(|r| r.size()).or(p.inner);
            p.frame = inner.0.or(p.frame);
            p.client = inner.1.or(p.client);
            p.pending = change;
            if !close {
                keep.push(p);
            }
        }
        // Projecteurs ouverts pendant l'affichage.
        keep.append(&mut self.projectors);
        self.projectors = keep;
        self.sync_saved_projectors();
    }

    /// Contenu d'un projecteur, ajusté à la fenêtre.
    fn projector_content_ui(&mut self, ui: &mut egui::Ui, area: Rect, kind: &ProjKind, id: u64) {
        let key = format!("projecteur-{id}");
        match kind {
            // Hors mode studio, l'aperçu est la sortie.
            ProjKind::Preview => {
                let s = self.scene.clone();
                let output = !self.studio;
                self.canvas(ui, area, &s, false, &key, output);
            }
            ProjKind::Program => {
                let s = self.program.clone();
                self.canvas(ui, area, &s, false, &key, true);
            }
            ProjKind::Scene(s) => {
                let s = s.clone();
                self.canvas(ui, area, &s, false, &key, false);
            }
            ProjKind::Source(uuid) => {
                let Ok(l) = &self.loaded else { return };
                let Some(src) = l.source(uuid).cloned() else { return };
                let painter = ui.painter_at(area);
                if let Some((tex, size)) = self.video.as_mut().and_then(|v| v.source(ui.ctx(), l, &src)) {
                    crate::video::paint_fit(&painter, tex, size, area);
                    return;
                }
                let mut p = crate::preview::Painter {
                    ctx: ui.ctx(),
                    painter: &painter,
                    loaded: l,
                    textures: &mut self.textures,
                    screen: obs_scene::Affine2::IDENTITY,
                    selected: None,
                    accent: crate::a11y::colors().selection,
                    crop_color: crate::a11y::colors().crop,
                    labels: Vec::new(),
                    hits: Vec::new(),
                    selected_frame: None,
                    selected_parent: None,
                    sizes: Vec::new(),
                    boxes: Vec::new(),
                    content: true,
                    video_sizes: None,
                };
                if !p.source_fit(&src, area) {
                    painter.text(
                        area.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{}  {}", icon::MONITOR, src.name),
                        medium(16.0),
                        PARAGRAPH(),
                    );
                }
            }
            ProjKind::Multiview => self.multiview_ui(ui, area, &key),
        }
    }
}

/// Empreinte de la liste rangée.
fn sig(a: &obs_data::DataArray) -> String {
    let mut d = obs_data::Data::new();
    d.set_array("p", a.clone());
    d.to_json()
}

impl Projector {
    /// `saveGeometry` : cadre et zone cliente en pixels logiques de Windows
    /// (points × zoom de l'interface), écran qui contient la fenêtre.
    fn geometry(&self, zoom: f32, native: f32, screens: &[Screen]) -> QtGeometry {
        let q = |r: Rect| -> QRect {
            [
                (r.min.x * zoom).round() as i32,
                (r.min.y * zoom).round() as i32,
                (r.width() * zoom).round() as i32,
                (r.height() * zoom).round() as i32,
            ]
        };
        let (frame, client) = match (self.frame, self.client) {
            (Some(f), Some(c)) => (q(f), q(c)),
            _ => match &self.restore {
                Some(g) => (g.frame, g.geometry.unwrap_or(g.normal)),
                None => ([0, 0, 480, 270], [0, 0, 480, 270]),
            },
        };
        let center = ((frame[0] + frame[2] / 2) as f32 * native, (frame[1] + frame[3] / 2) as f32 * native);
        let screen = screens
            .iter()
            .position(|s| {
                center.0 >= s.pos.0 as f32
                    && center.1 >= s.pos.1 as f32
                    && center.0 < (s.pos.0 + s.size.0) as f32
                    && center.1 < (s.pos.1 + s.size.1) as f32
            })
            .unwrap_or(0);
        let screen_width = screens.get(screen).map_or(0, |s| (s.size.0 as f32 / native).round() as i32);
        QtGeometry {
            frame,
            normal: client,
            screen: screen as i32,
            maximized: false,
            fullscreen: self.monitor.is_some(),
            screen_width,
            geometry: Some(client),
        }
    }
}

/// Position (coin du cadre) et taille cliente d'une géométrie rangée, en
/// points ; hors de tout écran (`WindowPositionValid`), centrée sur le
/// premier.
fn restored_rect(g: &QtGeometry, ctx: &egui::Context, screens: &[Screen]) -> (egui::Pos2, Vec2) {
    let zoom = ctx.zoom_factor();
    let native = ctx.native_pixels_per_point().unwrap_or(1.0);
    let client = g.geometry.unwrap_or(g.normal);
    let size = Vec2::new(client[2] as f32, client[3] as f32) / zoom;
    let n = g.normal;
    let (l, t, r, b) =
        (n[0] as f32 * native, n[1] as f32 * native, (n[0] + n[2]) as f32 * native, (n[1] + n[3]) as f32 * native);
    let valid = screens.iter().any(|s| {
        l < (s.pos.0 + s.size.0) as f32 && r > s.pos.0 as f32 && t < (s.pos.1 + s.size.1) as f32 && b > s.pos.1 as f32
    });
    let pos = match screens.first() {
        Some(s) if !valid => {
            let c = egui::pos2((s.pos.0 + s.size.0 / 2) as f32 / native, (s.pos.1 + s.size.1 / 2) as f32 / native);
            (c - size * zoom / 2.0) / zoom
        }
        _ => egui::pos2(g.frame[0] as f32, g.frame[1] as f32) / zoom,
    };
    (pos, size)
}

/// Sous-menu « Ouvrir le projecteur … » : écrans, puis « Nouvelle fenêtre ».
pub fn projector_menu(ui: &mut egui::Ui, label: &str, kind: ProjKind, cmd: &mut Option<crate::edit::Cmd>) {
    ui.menu_button(format!("{}  {label}", icon::PROJECTOR_SCREEN), |ui| {
        for (i, s) in screens().iter().enumerate() {
            if ui.button(&s.label).clicked() {
                *cmd = Some(crate::edit::Cmd::OpenProjector(kind.clone(), Some(i)));
            }
        }
        ui.separator();
        if ui.button("Nouvelle fenêtre").clicked() {
            *cmd = Some(crate::edit::Cmd::OpenProjector(kind.clone(), None));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecrans_et_titres_comme_obs() {
        assert_eq!(screen_label(0, "DELL  U2719D ", 2560, 1440, 0, 0), "DELL U2719D: 2560x1440 @ 0,0");
        assert_eq!(screen_label(1, "", 1920, 1080, -1920, 0), "Moniteur 2: 1920x1080 @ -1920,0");
        assert_eq!(title(&ProjKind::Scene("Jeu".into()), ""), "Projecteur - Scène : Jeu");
        assert_eq!(title(&ProjKind::Source("u".into()), "Caméra"), "Projecteur - Source : Caméra");
        assert_eq!(title(&ProjKind::Program, ""), "Projecteur - Programme");
        assert_eq!(fit_to_content((1920, 1080), Vec2::new(480.0, 400.0)), Vec2::new(480.0, 270.0));
    }

    /// Géométrie au format de Qt : la chaîne commence comme celles que
    /// range OBS (« AdnQywADAAA », magie 0x1D9D0CB puis version 3.0) et se
    /// relit à l'identique.
    #[test]
    fn geometrie_au_format_qt() {
        let g = QtGeometry {
            frame: [100, 50, 482, 302],
            normal: [101, 81, 480, 270],
            screen: 0,
            maximized: false,
            fullscreen: false,
            screen_width: 2560,
            geometry: Some([101, 81, 480, 270]),
        };
        let s = g.to_base64();
        assert!(s.starts_with("AdnQywADAAA"), "{s}");
        assert_eq!(s.len(), 88);
        assert_eq!(QtGeometry::from_base64(&s), Some(g));
        assert_eq!(QtGeometry::from_base64("AAAA"), None);
        assert_eq!(type_value(&ProjKind::Program), 3);
    }
}
