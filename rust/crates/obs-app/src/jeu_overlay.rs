//! Affichage en jeu, comme le « Game Overlay » de Streamlabs : une petite
//! fenêtre translucide au-dessus du jeu, que les clics traversent, avec
//! l'état du direct, le chat et les derniers événements.
//!
//! Elle se pose sur les jeux en fenêtré ou en plein écran sans bordure ; un
//! jeu en plein écran exclusif passe devant elle. Elle peut rester invisible
//! dans les captures d'écran : les spectateurs ne la voient pas.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Color32, RichText, ViewportBuilder, ViewportId};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const WINDOW: &str = "Affichage en jeu — OBS Studio (moteur Rust)";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Opacité de la fenêtre, en pour cent.
    pub opacity: u8,
    pub text: f32,
    pub status: bool,
    pub chat: bool,
    pub events: bool,
    /// Absente des captures d'écran et donc du direct.
    pub hidden: bool,
    pub pos: [f32; 2],
    pub size: [f32; 2],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: false,
            opacity: 75,
            text: 14.0,
            status: true,
            chat: true,
            events: true,
            hidden: true,
            pos: [40.0, 120.0],
            size: [340.0, 460.0],
        }
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::journal::data_dir()?.join("jeu.json"))
}

pub struct GameOverlay {
    /// Fenêtre des réglages.
    pub open: bool,
    pub settings: Settings,
    saved: Settings,
    saved_at: Instant,
    persist: bool,
    /// On la déplace : cadre visible, clics reçus.
    pub moving: bool,
    hwnd: isize,
    /// Dernier style posé, et quand.
    style: Option<(u8, bool, bool)>,
    style_at: Instant,
}

impl GameOverlay {
    pub fn new(persist: bool) -> Self {
        let settings: Settings = file()
            .filter(|_| persist)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            open: false,
            saved: settings.clone(),
            settings,
            saved_at: Instant::now(),
            persist,
            moving: false,
            hwnd: 0,
            style: None,
            style_at: Instant::now(),
        }
    }

    fn commit(&mut self) {
        // La fenêtre se déplace : au plus une écriture par seconde.
        if !self.persist || self.settings == self.saved || self.saved_at.elapsed() < Duration::from_secs(1) {
            return;
        }
        (self.saved, self.saved_at) = (self.settings.clone(), Instant::now());
        let (Some(p), Ok(text)) = (file(), serde_json::to_string_pretty(&self.settings)) else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(p, text) {
            log::warn!("jeu.json non écrit : {e}");
        }
    }
}

impl App {
    pub(crate) fn game_overlay_toggle(&mut self) {
        self.game_overlay.settings.on = !self.game_overlay.settings.on;
    }

    /// La fenêtre au-dessus du jeu.
    pub(crate) fn game_overlay_show(&mut self, ctx: &egui::Context) {
        self.game_overlay.commit();
        let g = &mut self.game_overlay;
        if !g.settings.on {
            (g.hwnd, g.style, g.moving) = (0, None, false);
            return;
        }
        let (s, moving) = (g.settings.clone(), g.moving);
        let mut b = ViewportBuilder::default()
            .with_title(WINDOW)
            .with_decorations(moving)
            .with_resizable(moving)
            .with_taskbar(false)
            .with_always_on_top()
            .with_active(false)
            .with_min_inner_size([200.0, 120.0]);
        if g.style.is_none() {
            b = b.with_position(s.pos).with_inner_size(s.size);
        }
        let id = ViewportId::from_hash_of("affichage-en-jeu");
        let (place, closed) = ctx.show_viewport_immediate(id, b, |ui, _| {
            let frame = egui::Frame::new().fill(Color32::from_rgb(10, 11, 14)).inner_margin(8.0);
            egui::CentralPanel::default().frame(frame).show(ui, |ui| self.game_overlay_ui(ui));
            ui.input(|i| ((i.viewport().outer_rect, i.viewport().inner_rect), i.viewport().close_requested()))
        });
        let g = &mut self.game_overlay;
        if closed {
            g.settings.on = false;
        }
        if moving && let (Some(o), Some(i)) = place {
            g.settings.pos = o.min.into();
            g.settings.size = i.size().into();
        }
        if !crate::fenetre::real(ctx) {
            g.style = Some((0, false, false));
            return;
        }
        #[cfg(windows)]
        {
            if g.hwnd == 0 {
                g.hwnd = obs_platform::system::adopt_window(WINDOW, 0);
            }
            let want = (if moving { 100 } else { s.opacity.clamp(20, 100) }, !moving, s.hidden);
            // Reposé de temps en temps : un jeu peut repasser devant.
            if g.hwnd != 0 && (g.style != Some(want) || g.style_at.elapsed() > Duration::from_secs(2)) {
                let alpha = (u32::from(want.0) * 255 / 100) as u8;
                if !obs_platform::system::float_window(g.hwnd, alpha, want.1, want.2) {
                    log::warn!("Affichage en jeu : fenêtre non posée au-dessus");
                }
                (g.style, g.style_at) = (Some(want), Instant::now());
            }
        }
    }

    /// Son contenu.
    pub(crate) fn game_overlay_ui(&mut self, ui: &mut egui::Ui) {
        let s = self.game_overlay.settings.clone();
        ui.spacing_mut().item_spacing.y = 4.0;
        if self.game_overlay.moving {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Placez et dimensionnez cette fenêtre.").color(TITLE()));
                if ui.button("Terminé").clicked() {
                    self.game_overlay.moving = false;
                }
            });
            ui.separator();
        }
        if s.status {
            self.game_status(ui, s.text);
            ui.separator();
        }
        let room = ui.available_height();
        let events = if s.events && s.chat { (room * 0.34).min(190.0) } else { room };
        if s.events {
            egui::Panel::bottom("jeu-activite")
                .exact_size(events)
                .resizable(false)
                .show_separator_line(s.chat)
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("jeu-activite-liste")
                        .auto_shrink(false)
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            let mut any = false;
                            for e in self.chat.events().rev().take(8) {
                                any = true;
                                crate::chat::event_row(ui, e, None, false);
                            }
                            if !any {
                                ui.label(RichText::new("Aucun événement pour l'instant").size(s.text).color(ICON()));
                            }
                        });
                });
        }
        if s.chat {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.chat.compact_ui(ui, s.text));
        }
    }

    /// Direct, enregistrement, spectateurs, images perdues.
    fn game_status(&mut self, ui: &mut egui::Ui, size: f32) {
        let clock = |t: u64| format!("{:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60);
        let part = |ui: &mut egui::Ui, glyph: &str, text: String, c: Color32| {
            ui.label(RichText::new(format!("{glyph} {text}")).size(size).color(c));
        };
        ui.horizontal_wrapped(|ui| {
            let live = self.stream_ui.stream.as_ref().filter(|s| s.stats.was_live.load(Ordering::Acquire));
            match live {
                Some(st) => {
                    part(ui, icon::BROADCAST, clock(st.elapsed().as_secs()), WARNING());
                    let (n, lost) = (st.stats.frames.load(Ordering::Relaxed), st.stats.dropped.load(Ordering::Relaxed));
                    if lost > 0 && n > 0 {
                        let pc = format!("{:.1} %", lost as f64 * 100.0 / n as f64).replace('.', ",");
                        part(ui, icon::WARNING_CIRCLE, pc, WARNING());
                    }
                }
                None => part(ui, icon::BROADCAST, crate::langue::tr("Hors ligne"), ICON()),
            }
            if let Some(r) = &self.rec_ui.rec {
                let c = if r.is_paused() { ICON() } else { WARNING() };
                part(ui, icon::RECORD, clock(r.elapsed().as_secs()), c);
            }
            if let Some(n) = self.chat.viewers() {
                part(ui, icon::EYE, crate::chat::thousands(n), TITLE());
            }
        });
    }

    /// La fenêtre des réglages.
    pub(crate) fn game_overlay_window(&mut self, ctx: &egui::Context) {
        if !self.game_overlay.open {
            return;
        }
        let mut open = true;
        let g = &mut self.game_overlay;
        crate::fenetre::Window::new("Affichage en jeu").open(&mut open).resizable(false).default_width(430.0).show(
            ctx,
            |ui| {
                ui.set_width(430.0);
                ui.label("Le chat, l'activité et l'état du direct par-dessus votre jeu, sans deuxième écran.");
                ui.add_space(6.0);
                let s = &mut g.settings;
                ui.checkbox(&mut s.on, "Afficher par-dessus le jeu");
                ui.add_enabled_ui(s.on, |ui| {
                    let t = if g.moving { "Terminer le placement" } else { "Déplacer et redimensionner" };
                    if ui.button(format!("{}  {}", icon::ARROWS_OUT_CARDINAL, crate::langue::tr(t))).clicked() {
                        g.moving = !g.moving;
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut s.status, "État du direct");
                    ui.checkbox(&mut s.chat, "Chat");
                    ui.checkbox(&mut s.events, "Activité");
                });
                egui::Grid::new("jeu").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label("Opacité");
                    ui.add(egui::Slider::new(&mut s.opacity, 20..=100).suffix(" %"));
                    ui.end_row();
                    ui.label("Taille du texte");
                    ui.add(egui::Slider::new(&mut s.text, 10.0..=28.0).step_by(1.0).suffix(" px"));
                    ui.end_row();
                });
                ui.checkbox(&mut s.hidden, "Invisible pour les spectateurs (absente des captures)");
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Raccourci pour la montrer ou la cacher : Paramètres > Raccourcis.")
                        .small()
                        .color(ICON()),
                );
                ui.label(
                    RichText::new(
                        "Les clics la traversent. Mettez le jeu en « plein écran fenêtré » (sans bordure) : en plein \
                         écran exclusif, Windows n'affiche rien par-dessus.",
                    )
                    .small()
                    .color(ICON()),
                );
            },
        );
        g.open = open;
    }
}
