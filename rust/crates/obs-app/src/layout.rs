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
}

impl Dock {
    pub const ALL: [Dock; 9] = [
        Dock::Preview,
        Dock::Scenes,
        Dock::Sources,
        Dock::Mixer,
        Dock::Transitions,
        Dock::Controls,
        Dock::Stats,
        Dock::Chat,
        Dock::Events,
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
        }
    }

    /// Taille d'une fenêtre détachée à sa première ouverture.
    fn window_size(self) -> Vec2 {
        match self {
            Dock::Preview => Vec2::new(960.0, 600.0),
            Dock::Stats => Vec2::new(900.0, 640.0),
            Dock::Mixer => Vec2::new(460.0, 520.0),
            Dock::Chat | Dock::Events => Vec2::new(400.0, 640.0),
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

/// État de la disposition dans l'application.
pub struct Layout {
    pub dock: Option<DockState<Dock>>,
    pub detached: Vec<Detached>,
    pub locked: bool,
    /// Pas d'enregistrement (captures de vérification).
    pub ephemeral: bool,
    saved: String,
    last_check: std::time::Instant,
}

impl Layout {
    pub fn new(file: Option<LayoutFile>, preset: Preset, ephemeral: bool) -> (Self, Option<(bool, bool)>) {
        let (dock, detached, locked, extra) = match file {
            Some(f) => (f.dock, f.detached, f.locked, Some((f.mixer_vertical, f.nav_open))),
            None => (preset.build(), Vec::new(), false, None),
        };
        let l = Self {
            dock: Some(dock),
            detached,
            locked,
            ephemeral,
            saved: String::new(),
            last_check: std::time::Instant::now(),
        };
        (l, extra)
    }

    pub fn apply(&mut self, preset: Preset) {
        self.dock = Some(preset.build());
        self.detached.clear();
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
        let Some(dock) = self.dock.clone() else { return };
        let f = LayoutFile {
            version: 1,
            dock,
            detached: self.detached.clone(),
            locked: self.locked,
            mixer_vertical,
            nav_open,
        };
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
    s.separator.color_hovered = PARAGRAPH();
    s.separator.color_dragged = ACCENT();
    s.tab_bar.bg_fill = TITLE_BAR();
    s.tab_bar.height = 26.0;
    s.tab_bar.hline_color = BORDER();
    s.tab_bar.corner_radius = top;
    s.tab_bar.fill_tab_bar = false;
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
    s.tab.hovered.bg_fill = BUTTON();
    s.overlay.selection_color = ACCENT().linear_multiply(0.35);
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
        egui::RichText::new(tab.title()).font(medium(12.0)).into()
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
    /// Le contenu d'un bloc, docké ou détaché.
    pub(crate) fn dock_ui(&mut self, ui: &mut egui::Ui, dock: Dock) {
        let margin = if dock == Dock::Preview { Margin::ZERO } else { Margin::same(4) };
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
            let mut b = egui::ViewportBuilder::default()
                .with_title(format!("{} — OBS Studio (moteur Rust)", d.dock.title()))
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
