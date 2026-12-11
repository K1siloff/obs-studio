//! Barre latérale, comme celle de Streamlabs Desktop : l'état du direct en
//! haut, puis les pages et les outils rangés par usage, le compte et les
//! paramètres en bas. Un clic droit choisit les entrées affichées.

use crate::theme::*;
use crate::widgets::nav_item;
use crate::{App, Page, icon};
use eframe::egui::{self, Align, Align2, FontId, Layout, Pos2, Rect, Sense, Stroke, Vec2};
use std::sync::atomic::Ordering;

/// Largeurs de la barre, fermée et ouverte.
pub(crate) const CLOSED: f32 = 56.0;
pub(crate) const OPEN: f32 = 216.0;

/// Une entrée de la barre. L'ordre sert de numéro dans les préférences
/// (`Interface::nav_hidden`) : n'ajouter qu'à la fin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Editor,
    Studio,
    Dashboard,
    Overlays,
    Alerts,
    Bot,
    Collab,
    Recordings,
    Highlights,
    Stats,
    Plugins,
    Arrange,
    Folder,
    Source,
    Remote,
    GameOverlay,
}

use Key::*;

/// Les groupes d'entrées du haut.
const GROUPS: &[(&str, &[Key])] = &[
    ("Direct", &[Editor, Studio, Dashboard]),
    ("Création", &[Overlays, Alerts, Bot, Collab]),
    ("Vidéos", &[Recordings, Highlights]),
    ("Outils", &[Stats, Remote, GameOverlay, Plugins, Arrange]),
];

/// Les entrées du bas qu'on peut cacher.
const BOTTOM: &[Key] = &[Source, Folder];

/// Cachées tant que la personne ne les demande pas.
pub(crate) const HIDDEN_BY_DEFAULT: u32 = 1 << Source as u32;

impl Key {
    /// Icône au repos, icône de l'entrée active, nom, infobulle.
    fn look(self) -> (&'static str, &'static str, &'static str, &'static str) {
        use egui_phosphor::fill;
        match self {
            Editor => (icon::SQUARES_FOUR, fill::SQUARES_FOUR, "Éditeur", "Éditeur"),
            Studio => (icon::COLUMNS, fill::COLUMNS, "Mode studio", "Mode studio : aperçu et programme côte à côte"),
            Dashboard => (icon::GAUGE, fill::GAUGE, "Tableau de bord", "Tableau de bord"),
            Overlays => (
                icon::PAINT_BRUSH_BROAD,
                fill::PAINT_BRUSH_BROAD,
                "Habillages",
                "Habillages : scènes prêtes à l'emploi",
            ),
            Alerts => (icon::BELL_RINGING, fill::BELL_RINGING, "Alertes et widgets", "Alertes et widgets"),
            Bot => (icon::ROBOT, fill::ROBOT, "Bot de chat", "Bot de chat : commandes, minuteurs, points"),
            Collab => {
                (icon::USERS_THREE, fill::USERS_THREE, "Collab Cam", "Collab Cam : des invités par un simple lien")
            }
            Recordings => (icon::VIDEO, fill::VIDEO, "Enregistrements", "Enregistrements : toutes vos vidéos"),
            Highlights => (icon::FILM_STRIP, fill::FILM_STRIP, "Moments forts", "Moments forts"),
            Stats => (icon::CHART_LINE, fill::CHART_LINE, "Statistiques", "Statistiques"),
            Plugins => (icon::PUZZLE_PIECE, fill::PUZZLE_PIECE, "Plugins", "Gestionnaire de plugins"),
            Arrange => {
                (icon::LAYOUT, fill::LAYOUT, "Disposition", "Disposition : blocs affichés, dispositions prêtes, verrou")
            }
            Folder => {
                (icon::FOLDER_OPEN, fill::FOLDER_OPEN, "Dossier d'OBS", "Ouvrir le dossier de configuration d'OBS")
            }
            Source => (icon::GITHUB_LOGO, fill::GITHUB_LOGO, "Code source", "Code source du moteur Rust (GitHub)"),
            Remote => (
                icon::DEVICE_MOBILE,
                fill::DEVICE_MOBILE,
                "Télécommande",
                "Télécommande : le direct depuis votre téléphone",
            ),
            GameOverlay => (
                icon::GAME_CONTROLLER,
                fill::GAME_CONTROLLER,
                "Affichage en jeu",
                "Affichage en jeu : chat et activité par-dessus le jeu",
            ),
        }
    }

    /// L'éditeur et la disposition restent toujours là : sans eux, on ne
    /// pourrait plus revenir en arrière.
    fn locked(self) -> bool {
        self == Editor
    }
}

/// Titre d'un groupe : son nom quand la barre est ouverte, un trait sinon.
fn heading(ui: &mut egui::Ui, open: f32, title: &str, first: bool) {
    let h = if first { 4.0 } else { 14.0 + 10.0 * open };
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    if first {
        return;
    }
    let p = ui.painter();
    let line = BORDER().gamma_multiply(1.0 - open);
    p.hline(egui::Rangef::new(r.left() + 16.0, r.left() + CLOSED - 16.0), r.center().y, Stroke::new(1.0, line));
    if open > 0.05 {
        let text = crate::langue::tr(title).to_uppercase();
        let c = ICON().gamma_multiply(0.85 * open);
        p.with_clip_rect(r).text(
            Pos2::new(r.left() + 18.0, r.bottom() - 3.0),
            Align2::LEFT_BOTTOM,
            text,
            medium(10.0),
            c,
        );
    }
}

impl App {
    fn nav_active(&self, k: Key) -> bool {
        match k {
            Editor => self.page == Page::Editor && !self.studio,
            Studio => self.page == Page::Editor && self.studio,
            Dashboard => self.page == Page::Dashboard,
            Recordings => self.page == Page::Recordings,
            Highlights => self.page == Page::Highlights,
            Stats => self.page == Page::Stats,
            Overlays => self.alerts_ui.open && self.alerts_ui.on_themes(),
            Alerts => self.alerts_ui.open && !self.alerts_ui.on_themes(),
            Bot => self.bot.open,
            Collab => self.collab.open,
            Remote => self.remote.open,
            GameOverlay => self.game_overlay.open || self.game_overlay.settings.on,
            Plugins | Arrange | Folder | Source => false,
        }
    }

    fn nav_pick(&mut self, ui: &egui::Ui, k: Key) {
        match k {
            Editor => {
                self.page = Page::Editor;
                if self.studio {
                    self.set_studio(false);
                }
            }
            Studio => {
                let on = !self.nav_active(Studio);
                self.set_studio(on);
            }
            Dashboard => self.page = Page::Dashboard,
            Recordings => {
                self.recordings.refresh();
                self.page = Page::Recordings;
            }
            Highlights => self.page = Page::Highlights,
            Stats => self.page = Page::Stats,
            Overlays => self.alerts_ui.open_themes(),
            Alerts => self.alerts_ui.open_widgets(),
            Bot => self.bot.open = true,
            Collab => self.collab.open = true,
            Remote => self.remote.open = true,
            GameOverlay => self.game_overlay.open = true,
            Plugins => self.open_plugin_manager(),
            Arrange => {}
            Folder => {
                if let Some(dir) = &self.dir {
                    let _ = std::process::Command::new("explorer").arg(dir).spawn();
                }
            }
            Source => {
                let link = "https://github.com/K1siloff/obs-studio/tree/rust/rust";
                ui.ctx().open_url(egui::OpenUrl::new_tab(link));
            }
        }
    }

    fn nav_shown(&self, k: Key) -> bool {
        k.locked() || self.interface.nav_hidden & (1 << k as u32) == 0
    }

    fn nav_entry(&mut self, ui: &mut egui::Ui, open: f32, k: Key) {
        if !self.nav_shown(k) || (k == Folder && self.dir.is_none()) {
            return;
        }
        let active = self.nav_active(k);
        let (idle, full, name, tip) = k.look();
        let resp = nav_item(ui, open, (idle, full), name, active, tip);
        if k == Arrange {
            egui::Popup::menu(&resp)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| self.layout_menu(ui));
        } else if resp.clicked() {
            self.nav_pick(ui, k);
        }
        resp.context_menu(|ui| self.nav_menu(ui));
    }

    /// Clic droit : les entrées affichées.
    fn nav_menu(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Entrées du menu").font(medium(13.0)).color(TITLE()));
        let mut hidden = self.interface.nav_hidden;
        for k in GROUPS.iter().flat_map(|(_, l)| l.iter()).chain(BOTTOM) {
            if k.locked() {
                continue;
            }
            let bit = 1 << *k as u32;
            let mut on = hidden & bit == 0;
            let (glyph, _, name, _) = k.look();
            if ui.checkbox(&mut on, format!("{glyph}  {name}")).changed() {
                hidden ^= bit;
            }
        }
        ui.separator();
        if ui.button("Tout remettre comme au départ").clicked() {
            hidden = HIDDEN_BY_DEFAULT;
            ui.close();
        }
        if hidden != self.interface.nav_hidden {
            self.interface.nav_hidden = hidden;
            if !self.layout.ephemeral
                && let Err(e) = self.interface.save()
            {
                log::warn!("interface.json non écrit : {e}");
            }
        }
    }

    /// L'état du direct : gris hors ligne, rouge qui pulse en direct, avec
    /// la durée. Un clic ouvre le tableau de bord.
    fn nav_status(&mut self, ui: &mut egui::Ui, open: f32) {
        let live = self.stream_ui.stream.as_ref().filter(|s| s.stats.was_live.load(Ordering::Acquire));
        let rec = self.rec_ui.rec.as_ref();
        let clock = |t: u64| format!("{:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60);
        let (title, detail, color, beat) = match (live, rec) {
            (Some(s), _) => ("En direct", clock(s.elapsed().as_secs()), WARNING(), Some(s.elapsed())),
            (None, Some(r)) => ("Enregistrement", clock(r.elapsed().as_secs()), INFO(), Some(r.elapsed())),
            (None, None) => ("Hors ligne", String::new(), ICON(), None),
        };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::click());
        let name = if detail.is_empty() { title.to_owned() } else { format!("{title} {detail}") };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        let h = fade(ui.ctx(), resp.id.with("survol"), resp.hovered(), HOVER_TIME);
        let p = ui.painter();
        let card = rect.shrink2(Vec2::new(8.0, 5.0));
        let fill = mix(mix(SECTION(), color, if beat.is_some() { 0.18 } else { 0.0 }), HOVER_BG(), h);
        let edge = mix(if beat.is_some() { color } else { BORDER() }, ACCENT(), h);
        p.rect(card, 8.0, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        let pulse = match beat {
            Some(t) if !reduced_motion() => 0.55 + 0.45 * (0.5 + 0.5 * (t.as_secs_f32() * 3.9).cos()),
            _ => 1.0,
        };
        let c = Pos2::new(rect.left() + CLOSED / 2.0, rect.center().y);
        p.text(c, Align2::CENTER_CENTER, icon::BROADCAST, FontId::proportional(20.0), color.gamma_multiply(pulse));
        if open > 0.05 {
            let clip = p.with_clip_rect(card);
            let x = rect.left() + CLOSED - 6.0;
            let t = TITLE().gamma_multiply(open);
            let y = if detail.is_empty() { c.y } else { c.y - 8.0 };
            clip.text(Pos2::new(x, y), Align2::LEFT_CENTER, crate::langue::tr(title), medium(13.0), t);
            if !detail.is_empty() {
                let t = PARAGRAPH().gamma_multiply(open);
                clip.text(Pos2::new(x, c.y + 9.0), Align2::LEFT_CENTER, &detail, text_font(12.0), t);
            }
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let resp = if open < 0.5 { resp.on_hover_text(name) } else { resp };
        if resp.clicked() {
            self.page = Page::Dashboard;
        }
    }

    pub(crate) fn nav(&mut self, ui: &mut egui::Ui, open: f32) {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add_space(6.0);
        self.nav_status(ui, open);
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(8.0);
            let on = self.settings_open || self.page == Page::Settings;
            let g = (icon::GEAR_SIX, egui_phosphor::fill::GEAR_SIX);
            if nav_item(ui, open, g, "Réglages", on, "Réglages du profil").clicked() {
                self.page = Page::Settings;
            }
            let who = match self.account.profile() {
                Some(p) => format!("Compte : {}", p.name),
                None => "Compte : connexion au site et chaînes liées".to_owned(),
            };
            let g = (icon::USER_CIRCLE, egui_phosphor::fill::USER_CIRCLE);
            if nav_item(ui, open, g, "Compte", self.page == Page::Account, &who).clicked() {
                self.page = Page::Account;
            }
            for k in BOTTOM.iter().rev() {
                self.nav_entry(ui, open, *k);
            }
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 11.0), Sense::hover());
            let y = r.center().y;
            ui.painter().hline(egui::Rangef::new(r.left() + 12.0, r.right() - 12.0), y, Stroke::new(1.0, BORDER()));
            // Le reste de la hauteur : les groupes, qui défilent dans une
            // petite fenêtre.
            let area: Rect = ui.available_rect_before_wrap();
            let mut top = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
            egui::ScrollArea::vertical()
                .id_salt("menu-lateral")
                .auto_shrink(false)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(&mut top, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (i, (title, keys)) in GROUPS.iter().enumerate() {
                        if keys.iter().any(|k| self.nav_shown(*k)) {
                            heading(ui, open, title, i == 0);
                        }
                        for k in *keys {
                            self.nav_entry(ui, open, *k);
                        }
                    }
                });
            ui.allocate_rect(area, Sense::hover()).context_menu(|ui| self.nav_menu(ui));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chaque entrée n'est rangée qu'une fois, et toutes sont là.
    #[test]
    fn entrees_du_menu() {
        let all: Vec<u32> = GROUPS.iter().flat_map(|(_, l)| l.iter()).chain(BOTTOM).map(|k| *k as u32).collect();
        let mut sorted = all.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..=GameOverlay as u32).collect::<Vec<_>>());
    }
}
