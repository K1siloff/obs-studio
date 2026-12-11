//! Disposition personnalisable, comme les docks d'OBS : chaque bloc
//! (aperçu, scènes, sources, mixeur, transitions, commandes, statistiques)
//! est un onglet qu'on déplace, qu'on regroupe ou qu'on découpe à côté d'un
//! autre, et qu'on détache dans sa propre fenêtre du système, indépendante
//! de la fenêtre principale (autre écran, taille libre). Fermer une fenêtre
//! détachée remet le bloc dans la disposition.
//!
//! La disposition est gardée dans `%APPDATA%\obs-rs-studio\disposition.json`
//! (jamais dans les fichiers d'OBS).

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Color32, CornerRadius, Id, Margin, Pos2, Stroke, Vec2, WidgetText};
use egui_dock::{DockArea, DockState, NodeIndex, Style, Surface, TabViewer, Translations};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Un bloc de l'interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dock {
    Preview,
    Scenes,
    Sources,
    Mixer,
    Transitions,
    Controls,
    Stats,
    Chat,
    Events,
    /// Sortie du canevas vertical.
    Vertical,
    /// Dock Internet personnalisé (identifiant de son uuid).
    Browser(u64),
    /// Downstream Keyer.
    Keyer,
}

impl Dock {
    pub const ALL: [Dock; 11] = [
        Dock::Preview,
        Dock::Scenes,
        Dock::Sources,
        Dock::Mixer,
        Dock::Transitions,
        Dock::Controls,
        Dock::Stats,
        Dock::Chat,
        Dock::Events,
        Dock::Vertical,
        Dock::Keyer,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Dock::Preview => "Aperçu",
            Dock::Scenes => "Scènes",
            Dock::Sources => "Sources",
            Dock::Mixer => "Mixeur audio",
            Dock::Transitions => "Transitions de scène",
            Dock::Controls => "Commandes",
            Dock::Stats => "Statistiques",
            Dock::Chat => "Chat",
            Dock::Events => "Activité",
            Dock::Vertical => "Vertical",
            Dock::Browser(_) => "Dock Internet",
            Dock::Keyer => crate::downstream_keyer::TITLE,
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Dock::Preview => icon::MONITOR_PLAY,
            Dock::Scenes => icon::FILM_SLATE,
            Dock::Sources => icon::STACK,
            Dock::Mixer => icon::SLIDERS_HORIZONTAL,
            Dock::Transitions => icon::SHUFFLE,
            Dock::Controls => icon::TOGGLE_RIGHT,
            Dock::Stats => icon::CHART_LINE,
            Dock::Chat => icon::CHATS_CIRCLE,
            Dock::Events => icon::BELL_RINGING,
            Dock::Vertical => icon::DEVICE_MOBILE,
            Dock::Browser(_) => icon::GLOBE,
            Dock::Keyer => icon::STACK_SIMPLE,
        }
    }

    /// Taille d'une fenêtre détachée à sa première ouverture.
    fn window_size(self) -> Vec2 {
        match self {
            Dock::Preview => Vec2::new(960.0, 600.0),
            Dock::Stats => Vec2::new(900.0, 640.0),
            Dock::Mixer => Vec2::new(460.0, 520.0),
            Dock::Chat | Dock::Events => Vec2::new(400.0, 640.0),
            Dock::Vertical => Vec2::new(380.0, 760.0),
            // `dock->resize(460, 600)`
            Dock::Browser(_) => Vec2::new(460.0, 600.0),
            _ => Vec2::new(380.0, 460.0),
        }
    }
}

/// Dispositions toutes prêtes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// Grand aperçu, puis scènes, sources et mixeur côte à côte.
    Streamlabs,
    /// La disposition d'OBS : aperçu, puis scènes, sources, mixeur,
    /// transitions et commandes.
    Classic,
    /// Aperçu et listes à gauche, mixeur sur toute la hauteur à droite.
    BigMixer,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Classic, Preset::Streamlabs, Preset::BigMixer];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Streamlabs => "Streamlabs : aperçu, trois blocs, chat à droite",
            Preset::Classic => "OBS classique : cinq docks sous l'aperçu, chat à droite",
            Preset::BigMixer => "Grand mixeur à droite",
        }
    }

    pub fn build(self) -> DockState<Dock> {
        let mut s = DockState::new(vec![Dock::Preview]);
        let t = s.main_surface_mut();
        match self {
            Preset::Streamlabs => {
                let [main, chat] = t.split_right(NodeIndex::root(), 0.78, vec![Dock::Chat]);
                t.split_below(chat, 0.62, vec![Dock::Events]);
                let [_, bottom] = t.split_below(main, 0.64, vec![Dock::Scenes]);
                let [_, rest] = t.split_right(bottom, 1.0 / 3.0, vec![Dock::Sources]);
                t.split_right(rest, 0.5, vec![Dock::Mixer]);
            }
            Preset::Classic => {
                let [main, chat] = t.split_right(NodeIndex::root(), 0.8, vec![Dock::Chat]);
                t.split_below(chat, 0.62, vec![Dock::Events]);
                let [_, bottom] = t.split_below(main, 0.66, vec![Dock::Scenes]);
                let [_, b] = t.split_right(bottom, 0.16, vec![Dock::Sources]);
                let [_, c] = t.split_right(b, 0.22, vec![Dock::Mixer]);
                let [_, d] = t.split_right(c, 0.48, vec![Dock::Transitions]);
                t.split_right(d, 0.5, vec![Dock::Controls]);
            }
            Preset::BigMixer => {
                let [left, _] = t.split_right(NodeIndex::root(), 0.72, vec![Dock::Mixer]);
                let [_, bottom] = t.split_below(left, 0.64, vec![Dock::Scenes]);
                t.split_right(bottom, 0.5, vec![Dock::Sources]);
            }
        }
        hide_preview_title(&mut s);
        s
    }
}

/// Un bloc détaché dans sa propre fenêtre.
#[derive(Clone, Serialize, Deserialize)]
pub struct Detached {
    pub dock: Dock,
    /// Position et taille de la fenêtre (points), gardées pour la rouvrir
    /// au même endroit.
    pub pos: Option<[f32; 2]>,
    pub size: Option<[f32; 2]>,
    #[serde(skip)]
    pub opened: bool,
}

/// Ce qui est enregistré entre deux lancements.
#[derive(Serialize, Deserialize)]
pub struct LayoutFile {
    pub version: u32,
    pub dock: DockState<Dock>,
    pub detached: Vec<Detached>,
    pub locked: bool,
    pub mixer_vertical: bool,
    pub nav_open: bool,
    /// Docks Internet déjà vus : un nouveau s'affiche une fois, ensuite
    /// le choix de l'utilisateur est gardé.
    #[serde(default)]
    pub browser_known: Vec<u64>,
}

/// Titre de la fenêtre d'un bloc détaché.
pub fn detached_title(title: &str) -> String {
    format!("{title} — OBS Studio (moteur Rust)")
}

pub fn layout_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("obs-rs-studio").join("disposition.json"))
}

pub fn load() -> Option<LayoutFile> {
    parse(&std::fs::read_to_string(layout_path()?).ok()?)
}

/// Retire un bloc de la fenêtre principale. `retain_tabs` d'egui_dock ne
/// déplace pas le sous-arbre voisin quand une feuille disparaît (les blocs
/// d'à côté deviennent orphelins et ne s'affichent plus) : `remove_tab`
/// passe par `remove_leaf`, qui le déplace correctement.
pub fn remove_dock(s: &mut DockState<Dock>, d: Dock) {
    while let Some(path) = s.find_tab(&d) {
        s.remove_tab(path);
    }
}

/// Chaque bloc de la fenêtre principale est rattaché à la racine (un
/// fichier écrit avant la correction ci-dessus peut contenir des orphelins).
pub fn tree_ok(s: &DockState<Dock>) -> bool {
    let t = s.main_surface();
    t.iter().enumerate().skip(1).all(|(i, n)| n.is_empty() || t[NodeIndex((i - 1) / 2)].is_parent())
}

/// Relit une disposition. egui_dock enregistre les rectangles pas encore
/// calculés (NaN) comme `null`, qu'il refuse ensuite de relire : ils sont
/// remis à 0, puisqu'ils sont recalculés à chaque image.
pub fn parse(text: &str) -> Option<LayoutFile> {
    fn fix(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    if x.is_null() && (k == "x" || k == "y") {
                        *x = serde_json::Value::from(0.0);
                    } else {
                        fix(x);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(fix),
            _ => {}
        }
    }
    let mut v: serde_json::Value = serde_json::from_str(text).ok()?;
    fix(&mut v);
    let f: LayoutFile = serde_json::from_value(v).ok()?;
    (f.version == 1 && tree_ok(&f.dock)).then_some(f)
}

/// Une disposition gardée sous un nom (`dispositions.json`).
#[derive(Clone, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    /// Le `LayoutFile`, relu avec [`parse`] au moment de l'appliquer.
    pub layout: serde_json::Value,
}

fn named_path() -> Option<PathBuf> {
    Some(layout_path()?.with_file_name("dispositions.json"))
}

/// État de la disposition dans l'application.
pub struct Layout {
    /// Dispositions de la personne, par nom.
    pub named: Vec<Named>,
    /// Nom tapé pour enregistrer la disposition.
    pub new_name: String,
    pub dock: Option<DockState<Dock>>,
    pub detached: Vec<Detached>,
    pub locked: bool,
    /// Pas d'enregistrement (captures de vérification).
    pub ephemeral: bool,
    pub browser_known: Vec<u64>,
    saved: String,
    last_check: std::time::Instant,
}

impl Layout {
    pub fn new(file: Option<LayoutFile>, preset: Preset, ephemeral: bool) -> (Self, Option<(bool, bool)>) {
        let (dock, detached, locked, extra, known) = match file {
            Some(f) => (f.dock, f.detached, f.locked, Some((f.mixer_vertical, f.nav_open)), f.browser_known),
            None => (preset.build(), Vec::new(), false, None, Vec::new()),
        };
        let named = (!ephemeral)
            .then(|| std::fs::read_to_string(named_path()?).ok())
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let l = Self {
            named,
            new_name: String::new(),
            dock: Some(dock),
            detached,
            locked,
            ephemeral,
            browser_known: known,
            saved: String::new(),
            last_check: std::time::Instant::now(),
        };
        (l, extra)
    }

    pub fn apply(&mut self, preset: Preset) {
        self.dock = Some(preset.build());
        self.detached.clear();
    }

    /// La disposition telle qu'elle est maintenant.
    pub fn file(&self, mixer_vertical: bool, nav_open: bool) -> Option<LayoutFile> {
        Some(LayoutFile {
            version: 1,
            dock: self.dock.clone()?,
            detached: self.detached.clone(),
            locked: self.locked,
            mixer_vertical,
            nav_open,
            browser_known: self.browser_known.clone(),
        })
    }

    /// Garde la disposition actuelle sous ce nom (le remplace s'il existe).
    pub fn save_named(&mut self, name: &str, mixer_vertical: bool, nav_open: bool) -> bool {
        let name = name.trim();
        let Some(layout) = self.file(mixer_vertical, nav_open).and_then(|f| serde_json::to_value(f).ok()) else {
            return false;
        };
        if name.is_empty() {
            return false;
        }
        match self.named.iter_mut().find(|n| n.name == name) {
            Some(n) => n.layout = layout,
            None => self.named.push(Named { name: name.to_owned(), layout }),
        }
        self.write_named();
        true
    }

    pub fn remove_named(&mut self, i: usize) {
        if i < self.named.len() {
            self.named.remove(i);
            self.write_named();
        }
    }

    fn write_named(&self) {
        if self.ephemeral {
            return;
        }
        let (Some(p), Ok(text)) = (named_path(), serde_json::to_string_pretty(&self.named)) else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(p, text) {
            log::warn!("dispositions.json non écrit : {e}");
        }
    }

    /// Reprend une disposition gardée ; son mixeur vertical, ou `None` si
    /// elle ne se relit plus.
    pub fn apply_named(&mut self, i: usize) -> Option<bool> {
        let f = parse(&self.named.get(i)?.layout.to_string())?;
        self.dock = Some(f.dock);
        self.detached = f.detached;
        self.locked = f.locked;
        Some(f.mixer_vertical)
    }

    /// Le bloc est-il affiché (dans la disposition ou détaché) ?
    pub fn is_shown(&self, d: Dock) -> bool {
        self.detached.iter().any(|x| x.dock == d)
            || self.dock.as_ref().is_some_and(|s| s.iter_all_tabs().any(|(_, t)| *t == d))
    }

    pub fn show(&mut self, d: Dock) {
        if !self.is_shown(d) {
            self.dock_in(d);
        }
    }

    pub fn hide(&mut self, d: Dock) {
        self.detached.retain(|x| x.dock != d);
        if let Some(s) = &mut self.dock {
            remove_dock(s, d);
        }
    }

    /// Nouveau dock Internet : à droite, comme `AddDockWidget(dock,
    /// Qt::RightDockWidgetArea)`.
    pub fn show_right(&mut self, d: Dock) {
        if self.is_shown(d) {
            return;
        }
        let s = self.dock.get_or_insert_with(|| DockState::new(Vec::new()));
        if s.main_surface().is_empty() {
            s.main_surface_mut().push_to_first_leaf(d);
        } else {
            s.main_surface_mut().split_right(NodeIndex::root(), 0.75, vec![d]);
        }
    }

    /// Remet un bloc dans la fenêtre principale.
    pub fn dock_in(&mut self, d: Dock) {
        let s = self.dock.get_or_insert_with(|| DockState::new(Vec::new()));
        s.main_surface_mut().push_to_first_leaf(d);
    }

    /// Détache un bloc dans sa propre fenêtre.
    pub fn detach(&mut self, d: Dock, pos: Option<Pos2>) {
        if let Some(s) = &mut self.dock {
            remove_dock(s, d);
        }
        if !self.detached.iter().any(|x| x.dock == d) {
            let size = d.window_size();
            self.detached.push(Detached {
                dock: d,
                pos: pos.map(|p| [p.x, p.y]),
                size: Some([size.x, size.y]),
                opened: false,
            });
        }
    }

    /// Enregistre la disposition quand elle a changé (au plus une fois par
    /// seconde).
    pub fn save_if_changed(&mut self, mixer_vertical: bool, nav_open: bool) {
        if self.ephemeral || self.last_check.elapsed().as_secs_f32() < 1.0 {
            return;
        }
        self.last_check = std::time::Instant::now();
        let Some(f) = self.file(mixer_vertical, nav_open) else { return };
        let Ok(text) = serde_json::to_string_pretty(&f) else { return };
        if text == self.saved {
            return;
        }
        if let Some(p) = layout_path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::write(&p, &text).is_ok() {
                self.saved = text;
            }
        }
    }
}

/// Hauteur de la barre de titre d'un bloc.
pub(crate) const TITLE_HEIGHT: f32 = 26.0;

/// Style des onglets : barre sombre des blocs, onglet actif clair, liseré
/// turquoise comme la navigation.
pub fn dock_style(ui: &egui::Ui) -> Style {
    // Docks d'OBS (Yami) : barre de titre grey5 bordée de grey4, coins du
    // haut arrondis ; contenu grey6 bordé, coins du bas arrondis.
    let mut s = Style::from_egui(ui.style());
    let top = CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
    let bottom = CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 };
    s.dock_area_padding = Some(Margin::same(4));
    s.main_surface_border_stroke = Stroke::NONE;
    s.main_surface_border_rounding = CornerRadius::ZERO;
    s.separator.width = 4.0;
    s.separator.color_idle = BACKGROUND();
    s.separator.color_hovered = ACCENT();
    s.separator.color_dragged = ACCENT_LIGHT();
    s.tab_bar.bg_fill = TITLE_BAR();
    s.tab_bar.height = TITLE_HEIGHT;
    s.tab_bar.hline_color = BORDER();
    s.tab_bar.corner_radius = top;
    s.tab_bar.fill_tab_bar = false;
    // Triangle qui réaffiche une barre de titre masquée (celle de
    // l'aperçu) : invisible au repos, il n'apparaît qu'au survol.
    s.buttons.show_tab_bar_color = egui::Color32::TRANSPARENT;
    s.buttons.show_tab_bar_active_color = ACCENT();
    s.tab.tab_body.bg_fill = SECTION();
    s.tab.tab_body.stroke = Stroke::new(1.0, BORDER());
    s.tab.tab_body.corner_radius = bottom;
    s.tab.tab_body.inner_margin = Margin::ZERO;
    s.tab.hline_below_active_tab_name = false;
    for (st, text) in [
        (&mut s.tab.active, TITLE()),
        (&mut s.tab.focused, TITLE()),
        (&mut s.tab.inactive, ICON()),
        (&mut s.tab.hovered, TITLE()),
    ] {
        st.bg_fill = TITLE_BAR();
        st.text_color = text;
        st.outline_color = Color32::TRANSPARENT;
        st.corner_radius = top;
    }
    s.tab.hovered.bg_fill = HOVER_BG();
    // Couleur repère : l'aperçu de dépôt est retrouvé puis animé
    // (`animate_drop_preview`).
    s.overlay.selection_color = DROP_SENTINEL;
    s.overlay.button_color = ACCENT();
    s.overlay.button_border_stroke = Stroke::new(1.0, ACCENT_LIGHT());
    s.buttons.close_tab_color = ICON();
    s.buttons.close_tab_active_color = TITLE();
    s.buttons.close_tab_bg_fill = BUTTON();
    s.buttons.close_all_tabs_color = PARAGRAPH();
    s.buttons.close_all_tabs_active_color = TITLE();
    s.buttons.close_all_tabs_bg_fill = BUTTON();
    s.buttons.close_all_tabs_border_color = Color32::TRANSPARENT;
    s.buttons.close_all_tabs_disabled_color = ICON();
    s
}

/// Couleur que seul l'aperçu de dépôt d'egui_dock utilise.
const DROP_SENTINEL: Color32 = Color32::from_rgba_premultiplied(3, 5, 7, 11);

/// Aperçu animé de l'endroit où un bloc va se poser.
#[derive(Clone, Copy)]
struct DropAnim {
    rect: egui::Rect,
    alpha: f32,
}

/// L'aperçu d'egui_dock (couche `overlay`, dessiné à la couleur repère) est
/// remplacé : il apparaît en fondu en grandissant depuis 92 %, glisse d'une
/// zone à l'autre au lieu de sauter, et s'efface après le dépôt. Les autres
/// tracés à cette couleur (survol d'un bouton de dépôt, cadre d'une fenêtre)
/// reprennent la vraie couleur.
pub(crate) fn animate_drop_preview(ctx: &egui::Context) {
    use egui::epaint::Shape;
    let layer = egui::LayerId::new(egui::Order::Foreground, Id::unique("overlay"));
    let real = ACCENT().linear_multiply(0.35);
    let mut target: Option<(usize, egui::Rect)> = None;
    ctx.graphics_mut(|g| {
        let Some(list) = g.get_mut(layer) else { return };
        for i in 0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                if let Shape::Rect(r) = &mut c.shape {
                    if r.fill == DROP_SENTINEL {
                        let area = r.rect.area();
                        if target.is_none_or(|(_, t)| area > t.area()) {
                            target = Some((i, r.rect));
                        }
                        r.fill = real;
                    }
                    if r.stroke.color == DROP_SENTINEL {
                        r.stroke.color = real;
                    }
                }
            });
        }
    });
    let key = Id::unique("apercu-depot");
    let prev: Option<DropAnim> = ctx.data(|d| d.get_temp(key));
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let reduced = reduced_motion();
    let next = match (target, prev) {
        (Some((_, t)), _) if reduced => Some(DropAnim { rect: t, alpha: 1.0 }),
        (Some((_, t)), Some(p)) => {
            let k = 1.0 - (-dt * 18.0).exp();
            let lerp = |a: egui::Pos2, b: egui::Pos2| a + (b - a) * k;
            let rect = egui::Rect::from_min_max(lerp(p.rect.min, t.min), lerp(p.rect.max, t.max));
            Some(DropAnim { rect, alpha: (p.alpha + dt / 0.12).min(1.0) })
        }
        (Some((_, t)), _) => {
            Some(DropAnim { rect: egui::Rect::from_center_size(t.center(), t.size() * 0.92), alpha: 0.0 })
        }
        (None, Some(p)) if !reduced && p.alpha > 0.0 => {
            Some(DropAnim { rect: p.rect, alpha: (p.alpha - dt / 0.15).max(0.0) })
        }
        _ => None,
    };
    match next {
        Some(a) => {
            ctx.data_mut(|d| d.insert_temp(key, a));
        }
        None => ctx.data_mut(|d| d.remove::<DropAnim>(key)),
    }
    let Some(a) = next else { return };
    let eased = 1.0 - (1.0 - a.alpha).powi(3);
    let shape = Shape::Rect(egui::epaint::RectShape::new(
        a.rect,
        CornerRadius::same(4),
        real.linear_multiply(eased),
        Stroke::new(1.0, ACCENT_LIGHT().linear_multiply(eased)),
        egui::StrokeKind::Inside,
    ));
    match target {
        Some((i, _)) => ctx.graphics_mut(|g| {
            if let Some(list) = g.get_mut(layer) {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| c.shape = shape);
            }
        }),
        None => {
            ctx.layer_painter(layer).add(shape);
        }
    }
    let settled = target.is_some_and(|(_, t)| (a.rect.min - t.min).length() + (a.rect.max - t.max).length() < 0.5);
    if !(settled && a.alpha >= 1.0) && !reduced {
        ctx.request_repaint();
    }
}

/// Textes d'egui_dock en français. Le menu d'un onglet propose « Détacher
/// dans une fenêtre » (la fenêtre flottante devient ensuite une vraie
/// fenêtre du système) et le masquage de la barre de titre.
fn translations() -> Translations {
    let mut t = Translations::english();
    let m = &mut t.tab_context_menu;
    m.close_button = "Fermer".into();
    m.eject_button = "Détacher dans une fenêtre".into();
    m.hide_tab_bar_button = "Masquer la barre de titre".into();
    m.show_tab_bar_button = "Afficher la barre de titre".into();
    let l = &mut t.leaf;
    l.close_button_disabled_tooltip = "Ce bloc ne peut pas être fermé.".into();
    l.close_all_button = "Fermer le bloc".into();
    l.close_all_button_menu_hint = "Clic droit pour fermer ce bloc.".into();
    l.close_all_button_modifier_hint = "Maintenir Maj pour fermer ce bloc.".into();
    l.close_all_button_modifier_menu_hint = "Maintenir Maj ou clic droit pour fermer ce bloc.".into();
    l.close_all_button_disabled_tooltip = "Ce bloc ne peut pas être fermé.".into();
    l.minimize_button = "Réduire".into();
    l.minimize_button_menu_hint = "Clic droit pour réduire.".into();
    l.minimize_button_modifier_hint = "Maintenir Maj pour réduire.".into();
    l.minimize_button_modifier_menu_hint = "Maintenir Maj ou clic droit pour réduire.".into();
    let a = &mut t.accessibility;
    a.close_button = "Fermer l'onglet".into();
    a.add_button = "Ajouter un onglet".into();
    a.close_all_button = "Fermer le bloc".into();
    a.collapse_button = "Replier".into();
    a.expand_button = "Déplier".into();
    a.expand_window_button = "Déplier la fenêtre".into();
    t
}

/// L'aperçu, seul dans son emplacement, n'a pas de barre de titre, comme
/// la zone centrale d'OBS (clic droit pour la réafficher).
fn hide_preview_title(s: &mut DockState<Dock>) {
    for node in s.main_surface_mut().iter_mut() {
        if node.is_leaf() && node.tabs().is_some_and(|t| t == [Dock::Preview]) {
            node.set_tab_bar_hidden(true);
        }
    }
}

/// Affiche les onglets d'un bloc, en dehors de la disposition.
struct Viewer<'a> {
    app: &'a mut App,
    detach: Vec<Dock>,
    locked: bool,
}

impl TabViewer for Viewer<'_> {
    type Tab = Dock;

    fn id(&mut self, tab: &mut Dock) -> Id {
        Id::unique(("dock", *tab))
    }

    fn title(&mut self, tab: &mut Dock) -> WidgetText {
        // Titre de dock d'OBS : petit, gras, sans icône.
        egui::RichText::new(self.app.dock_title(*tab)).font(medium(12.0)).into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Dock) {
        self.app.dock_ui(ui, *tab);
    }

    fn on_tab_button(&mut self, tab: &mut Dock, response: &egui::Response) {
        // Double-clic sur l'onglet : le bloc part dans sa fenêtre, comme le
        // double-clic sur la barre de titre d'un dock d'OBS.
        if response.double_clicked() {
            self.detach.push(*tab);
        }
    }

    fn is_closeable(&self, _tab: &Dock) -> bool {
        !self.locked
    }

    fn closeable(&mut self, _tab: &mut Dock) -> bool {
        !self.locked
    }

    fn clear_background(&self, _tab: &Dock) -> bool {
        false
    }

    fn scroll_bars(&self, _tab: &Dock) -> [bool; 2] {
        [false, false]
    }
}

/// Fenêtre système d'un bloc détaché.
pub(crate) fn viewport_id(dock: Dock) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("détaché", dock))
}

impl App {
    /// Titre d'un bloc (nom donné aux docks Internet).
    pub(crate) fn dock_title(&self, d: Dock) -> String {
        match d {
            Dock::Browser(id) => self.browser_title(id),
            _ => d.title().to_owned(),
        }
    }

    /// Docks Internet de user.ini dans la disposition : ceux qui n'existent
    /// plus sont retirés, un nouveau s'affiche à droite la première fois.
    pub(crate) fn sync_browser_layout(&mut self) {
        let ids: Vec<u64> = self.shown_browser_docks().map(|b| b.id()).collect();
        let stale: Vec<Dock> = self
            .layout
            .dock
            .iter()
            .flat_map(|s| s.iter_all_tabs().map(|(_, t)| *t))
            .chain(self.layout.detached.iter().map(|d| d.dock))
            .filter(|d| matches!(d, Dock::Browser(id) if !ids.contains(id)))
            .collect();
        for d in stale {
            self.layout.hide(d);
        }
        let ids_now = ids.clone();
        for id in ids {
            if !self.layout.browser_known.contains(&id) {
                self.layout.browser_known.push(id);
                self.layout.show_right(Dock::Browser(id));
            }
        }
        self.layout.browser_known.retain(|id| ids_now.contains(id));
    }

    /// Le contenu d'un bloc, docké ou détaché.
    pub(crate) fn dock_ui(&mut self, ui: &mut egui::Ui, dock: Dock) {
        let margin = if matches!(dock, Dock::Preview | Dock::Browser(_)) { Margin::ZERO } else { Margin::same(4) };
        if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
            self.dock_rects.insert(dock, ui.max_rect());
        }
        egui::Frame::new().fill(SECTION()).inner_margin(margin).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            match dock {
                Dock::Preview => self.editor(ui),
                Dock::Scenes => self.scenes_dock(ui),
                Dock::Sources => self.sources_dock(ui),
                Dock::Mixer => self.mixer_dock(ui),
                Dock::Transitions => self.transitions_dock(ui),
                Dock::Controls => self.controls_dock(ui),
                Dock::Stats => self.stats_page(ui),
                Dock::Chat => self.chat.chat_ui(ui),
                Dock::Events => self.chat.events_ui(ui),
                Dock::Vertical => self.vertical_dock(ui),
                Dock::Browser(id) => self.browser_dock_ui(ui, id),
                Dock::Keyer => self.keyer_dock(ui),
            }
        });
    }

    /// La disposition dans la fenêtre principale.
    pub(crate) fn dock_area(&mut self, ui: &mut egui::Ui) {
        let Some(mut state) = self.layout.dock.take() else { return };
        let locked = self.layout.locked;
        state.translations = translations();
        let style = dock_style(ui);
        let mut viewer = Viewer { app: self, detach: Vec::new(), locked };
        DockArea::new(&mut state)
            .id(Id::unique("disposition"))
            .style(style)
            .draggable_tabs(!locked)
            .show_close_buttons(false)
            .show_add_buttons(false)
            .show_leaf_close_all_buttons(!locked)
            .hidable_tab_bars(true)
            .show_leaf_collapse_buttons(false)
            .show_inside(ui, &mut viewer);
        animate_drop_preview(ui.ctx());
        let detach = viewer.detach;

        // Un onglet tiré hors de la disposition devient une vraie fenêtre.
        let origin = ui.ctx().input(|i| i.viewport().inner_rect.map(|r| r.min)).unwrap_or_default();
        let floating: Vec<_> = state
            .iter_surfaces_indexed()
            .filter_map(|(idx, s)| match s {
                Surface::Window(tree, w) => Some((idx, tree.tabs().copied().collect::<Vec<_>>(), w.rect().min)),
                _ => None,
            })
            .collect();
        self.layout.dock = Some(state);
        for (idx, tabs, at) in floating {
            if let Some(s) = &mut self.layout.dock {
                s.remove_surface(idx);
            }
            for t in tabs {
                self.layout.detach(t, Some(origin + at.to_vec2()));
            }
        }
        for t in detach {
            let at = ui.ctx().input(|i| i.pointer.hover_pos()).map(|p| origin + p.to_vec2() - Vec2::new(40.0, 12.0));
            self.layout.detach(t, at);
        }
    }

    /// Les blocs détachés, chacun dans sa fenêtre du système.
    pub(crate) fn detached_windows(&mut self, ctx: &egui::Context) {
        let list = std::mem::take(&mut self.layout.detached);
        let mut keep = Vec::new();
        let mut back = Vec::new();
        for mut d in list {
            let id = viewport_id(d.dock);
            let mut b = crate::fenetre::builder(detached_title(&crate::langue::tr(&self.dock_title(d.dock))))
                .with_min_inner_size([260.0, 180.0]);
            // Position et taille seulement à l'ouverture : ensuite la
            // fenêtre appartient au système.
            if !d.opened {
                if let Some([x, y]) = d.pos {
                    b = b.with_position([x, y]);
                }
                if let Some([w, h]) = d.size {
                    b = b.with_inner_size([w, h]);
                }
            }
            let dock = d.dock;
            let closed = ctx.show_viewport_immediate(id, b, |ui, _| {
                crate::motion::viewport_fade(ui);
                egui::CentralPanel::default().frame(egui::Frame::new().fill(BACKGROUND())).show(ui, |ui| {
                    self.dock_ui(ui, dock);
                });
                ui.input(|i| {
                    let v = i.viewport();
                    (v.close_requested(), v.outer_rect, v.inner_rect)
                })
            });
            d.opened = true;
            let (close, outer, inner) = closed;
            if let Some(r) = outer {
                d.pos = Some([r.min.x, r.min.y]);
            }
            if let Some(r) = inner {
                d.size = Some([r.width(), r.height()]);
            }
            if close {
                back.push(dock);
            } else {
                keep.push(d);
            }
        }
        // Les blocs détachés pendant l'affichage s'ajoutent à la suite.
        keep.append(&mut self.layout.detached);
        self.layout.detached = keep;
        for d in back {
            self.layout.dock_in(d);
        }
    }

    /// Menu « Disposition » : dispositions toutes prêtes, blocs affichés,
    /// verrou.
    pub(crate) fn layout_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(300.0);
        ui.label(egui::RichText::new("Dispositions").small().color(ICON()));
        for p in Preset::ALL {
            if ui.add(egui::Button::new(p.label()).frame(false)).clicked() {
                self.layout.apply(p);
                // OBS classique : mixeur vertical, comme dans OBS 32.
                self.mixer_vertical = p == Preset::Classic;
                self.page = crate::Page::Editor;
                ui.close();
            }
        }
        ui.separator();
        ui.label(egui::RichText::new("Mes dispositions").small().color(ICON()));
        let (mut apply, mut remove) = (None, None);
        for (i, n) in self.layout.named.iter().enumerate() {
            ui.horizontal(|ui| {
                let b = egui::Button::new(format!("{}  {}", icon::LAYOUT, n.name)).frame(false);
                if egui::translate::untranslated(|| ui.add(b)).clicked() {
                    apply = Some(i);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let tip = format!("Supprimer la disposition {}", n.name);
                    if crate::widgets::icon_button(ui, icon::TRASH, ICON(), &tip).clicked() {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = apply {
            match self.layout.apply_named(i) {
                Some(v) => {
                    self.mixer_vertical = v;
                    self.page = crate::Page::Editor;
                    ui.close();
                }
                None => self.notify("Cette disposition ne se relit plus."),
            }
        }
        if let Some(i) = remove {
            self.layout.remove_named(i);
        }
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.layout.new_name)
                    .hint_text("Nom de la disposition")
                    .desired_width(200.0),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Nom de la disposition"));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ok = !self.layout.new_name.trim().is_empty();
            let b = ui.add_enabled(ok, egui::Button::new(format!("{}  Enregistrer", icon::FLOPPY_DISK)));
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ok, "Enregistrer la disposition"));
            if (b.clicked() || (enter && ok))
                && self.layout.save_named(&self.layout.new_name.clone(), self.mixer_vertical, self.nav_open)
            {
                self.layout.new_name.clear();
            }
        });
        ui.separator();
        ui.label(egui::RichText::new("Blocs").small().color(ICON()));
        for d in Dock::ALL {
            ui.horizontal(|ui| {
                let mut on = self.layout.is_shown(d);
                if ui.checkbox(&mut on, format!("{}  {}", d.glyph(), d.title())).changed() {
                    if on {
                        self.layout.show(d);
                    } else {
                        self.layout.hide(d);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let detached = self.layout.detached.iter().any(|x| x.dock == d);
                    let b = egui::Button::new(icon::ARROW_SQUARE_OUT).frame(false);
                    if ui.add_enabled(!detached, b).on_hover_text("Détacher dans une fenêtre").clicked() {
                        self.layout.detach(d, None);
                    }
                });
            });
        }
        let browsers: Vec<Dock> = self.shown_browser_docks().map(|b| Dock::Browser(b.id())).collect();
        if !browsers.is_empty() {
            ui.separator();
        }
        for d in browsers {
            let title = self.dock_title(d);
            ui.horizontal(|ui| {
                let mut on = self.layout.is_shown(d);
                if ui.checkbox(&mut on, format!("{}  {title}", d.glyph())).changed() {
                    if on {
                        self.layout.show(d);
                    } else {
                        self.layout.hide(d);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let detached = self.layout.detached.iter().any(|x| x.dock == d);
                    let b = egui::Button::new(icon::ARROW_SQUARE_OUT).frame(false);
                    if ui.add_enabled(!detached, b).on_hover_text("Détacher dans une fenêtre").clicked() {
                        self.layout.detach(d, None);
                    }
                });
            });
        }
        ui.separator();
        if ui.button(format!("{}  Docks Internet personnalisés...", icon::GLOBE)).clicked() {
            self.open_browser_dialog();
            ui.close();
        }
        ui.separator();
        ui.checkbox(&mut self.layout.locked, format!("{}  Verrouiller les blocs", icon::LOCK_SIMPLE));
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "Glisser la barre de titre d'un bloc pour le déplacer ; la lâcher hors des blocs, \
                 double-cliquer dessus, clic droit « Détacher » ou l'icône ci-dessus ouvre le bloc dans \
                 sa propre fenêtre. Fermer cette fenêtre le remet en place.",
            )
            .small()
            .color(ICON()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rectangle dessiné à la place de l'aperçu, pour une image où egui_dock
    /// montre `target` (ou rien).
    fn frame(ctx: &egui::Context, target: Option<egui::Rect>) -> Option<(egui::Rect, u8)> {
        let raw = egui::RawInput { predicted_dt: 1.0 / 60.0, ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            let layer = egui::LayerId::new(egui::Order::Foreground, Id::unique("overlay"));
            if let Some(t) = target {
                ui.ctx().layer_painter(layer).rect_filled(t, 0.0, DROP_SENTINEL);
            }
            animate_drop_preview(ui.ctx());
        });
        out.textures_delta.clear();
        out.shapes.iter().find_map(|c| match &c.shape {
            egui::epaint::Shape::Rect(r) if r.corner_radius == CornerRadius::same(4) => Some((r.rect, r.fill.a())),
            _ => None,
        })
    }

    #[test]
    fn apercu_de_depot_anime() {
        let ctx = egui::Context::default();
        let a = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let b = egui::Rect::from_min_size(egui::pos2(400.0, 0.0), egui::vec2(200.0, 300.0));
        // Apparition : plus petit et transparent, puis en place.
        let (r, alpha) = frame(&ctx, Some(a)).unwrap();
        assert!(r.width() < a.width() && alpha == 0);
        let mut last = (r, alpha);
        for _ in 0..40 {
            last = frame(&ctx, Some(a)).unwrap();
        }
        assert!((last.0.min - a.min).length() < 0.5 && last.1 > 0);
        // Autre zone : il glisse au lieu de sauter.
        let (r, _) = frame(&ctx, Some(b)).unwrap();
        assert!(r.min.x > a.min.x && r.min.x < b.min.x);
        for _ in 0..40 {
            last = frame(&ctx, Some(b)).unwrap();
        }
        assert!((last.0.min - b.min).length() < 0.5);
        // Déposé : il s'efface sur place puis disparaît.
        frame(&ctx, None);
        frame(&ctx, None);
        let (r, fading) = frame(&ctx, None).unwrap();
        assert!((r.min - b.min).length() < 0.5 && fading < last.1);
        for _ in 0..20 {
            frame(&ctx, None);
        }
        assert!(frame(&ctx, None).is_none());
    }

    fn tabs(s: &DockState<Dock>) -> Vec<Dock> {
        s.iter_all_tabs().map(|(_, t)| *t).collect()
    }

    /// Chaque disposition, avec un bloc détaché, se relit telle quelle.
    #[test]
    fn disposition_relue_a_l_identique() {
        for p in Preset::ALL {
            let mut dock = p.build();
            remove_dock(&mut dock, Dock::Mixer);
            assert!(tree_ok(&dock), "{} : arbre cassé", p.label());
            let f = LayoutFile {
                version: 1,
                dock,
                detached: vec![Detached {
                    dock: Dock::Mixer,
                    pos: Some([120.0, 80.0]),
                    size: Some([460.0, 520.0]),
                    opened: true,
                }],
                locked: true,
                mixer_vertical: true,
                nav_open: false,
                browser_known: vec![7],
            };
            let text = serde_json::to_string_pretty(&f).unwrap();
            let back = parse(&text).expect("disposition illisible");
            assert_eq!(tabs(&back.dock), tabs(&f.dock), "{}", p.label());
            assert!(!tabs(&back.dock).contains(&Dock::Mixer));
            assert_eq!(back.detached.len(), 1);
            assert_eq!(back.detached[0].dock, Dock::Mixer);
            assert_eq!(back.detached[0].pos, Some([120.0, 80.0]));
            assert!(!back.detached[0].opened, "la fenêtre doit être recréée au lancement");
            assert!(back.locked && back.mixer_vertical && !back.nav_open);
        }
    }

    /// Les dispositions toutes prêtes montrent chacune l'aperçu, les scènes,
    /// les sources et le mixeur.
    #[test]
    fn dispositions_completes() {
        for p in Preset::ALL {
            let t = tabs(&p.build());
            for d in [Dock::Preview, Dock::Scenes, Dock::Sources, Dock::Mixer] {
                assert!(t.contains(&d), "{} sans {}", p.label(), d.title());
            }
        }
    }
}
