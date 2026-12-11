//! Tableau de bord du direct, comme celui de Streamlabs : l'état du direct
//! et de l'enregistrement, la santé de la diffusion, le bilan du direct
//! (abonnés, offerts, bits, raids, objectif), l'activité et le chat, avec
//! les commandes et le mode performance à portée de main.

use crate::App;
use crate::output_timer::hms_text;
use crate::pages::{card, kv, page_title, tile};
use crate::theme::*;
use eframe::egui::{self, RichText, Sense, Vec2};
use egui_phosphor::regular as icon;
use obs_chat::{Event, EventKind};
use std::sync::atomic::Ordering::Relaxed;
use std::time::SystemTime;

/// Bilan des événements depuis `since`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Tally {
    pub subs: u32,
    pub resubs: u32,
    pub gifts: u32,
    pub bits: u32,
    pub raids: u32,
    pub viewers: u32,
    pub follows: u32,
    pub tips: u32,
    /// Pièces des cadeaux TikTok.
    pub coins: u32,
}

pub(crate) fn tally<'a>(events: impl Iterator<Item = &'a Event>, since: SystemTime) -> Tally {
    let mut t = Tally::default();
    for e in events.filter(|e| e.time >= since) {
        match &e.kind {
            EventKind::Sub { .. } => t.subs += 1,
            EventKind::Resub { .. } => t.resubs += 1,
            EventKind::Gift { .. } => t.gifts += 1,
            EventKind::GiftBomb { count, .. } => t.gifts += count,
            EventKind::Bits { amount } => t.bits += amount,
            EventKind::Raid { viewers } => {
                t.raids += 1;
                t.viewers += viewers;
            }
            EventKind::Follow => t.follows += 1,
            EventKind::Tip { .. } => t.tips += 1,
            EventKind::Present { coins, .. } => t.coins = t.coins.saturating_add(*coins),
            EventKind::Announcement | EventKind::Share => {}
        }
    }
    t
}

impl App {
    pub(crate) fn dashboard_page(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("tableau").auto_shrink(false).show(ui, |ui| {
            page_title(ui, "Tableau de bord", "Le direct d'un coup d'œil : état, santé, bilan, activité et chat.");
            let w = ((ui.available_width() - 3.0 * 12.0) / 4.0).max(150.0);
            let live = self.streaming_active();
            let stream = self.stream_ui.stream.as_ref().map(|s| {
                let (total, dropped) = (s.stats.frames.load(Relaxed), s.stats.dropped.load(Relaxed));
                (total, dropped)
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (v, l) = if live {
                    (hms_text(i64::from(self.stream_ui.seconds)), "En direct")
                } else {
                    ("Hors ligne".to_owned(), "Direct")
                };
                tile(ui, w, icon::BROADCAST, &v, l, "Durée du direct en cours");
                let rec = match &self.rec_ui.rec {
                    Some(r) if r.is_paused() => format!("En pause · {}", hms_text(r.elapsed().as_secs() as i64)),
                    Some(r) => hms_text(r.elapsed().as_secs() as i64),
                    None => "Arrêté".into(),
                };
                tile(ui, w, icon::RECORD, &rec, "Enregistrement", "Durée de l'enregistrement en cours");
                let kbps = match (live, self.stream_ui.kbps) {
                    (true, Some(k)) => format!("{k:.0} kb/s"),
                    _ => "—".into(),
                };
                tile(ui, w, icon::WIFI_HIGH, &kbps, "Débit envoyé", "Débit envoyé aux plateformes");
                let drops = match stream {
                    Some((total, dropped)) if total > 0 => {
                        format!("{:.1} %", dropped as f64 * 100.0 / total as f64).replace('.', ",")
                    }
                    Some(_) => "0 %".into(),
                    None => "—".into(),
                };
                tile(ui, w, icon::WARNING_CIRCLE, &drops, "Images perdues", "Images abandonnées faute de réseau");
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let label = if live || self.stream_ui.preparing.is_some() {
                    format!("{}  Arrêter le direct", icon::STOP)
                } else {
                    format!("{}  Passer en direct", icon::BROADCAST)
                };
                if ui.add(egui::Button::new(RichText::new(label).font(medium(14.0)))).clicked() {
                    if live {
                        self.stop_streaming(false);
                    } else if self.stream_ui.preparing.is_none() {
                        self.start_streaming();
                    }
                }
                let rec = self.recording_active();
                let label = if rec {
                    format!("{}  Arrêter l'enregistrement", icon::STOP)
                } else {
                    format!("{}  Démarrer l'enregistrement", icon::RECORD)
                };
                if ui.button(label).clicked() {
                    if rec {
                        self.stop_recording();
                    } else {
                        self.start_recording();
                    }
                }
                ui.separator();
                let mut perf = self.view.performance;
                let r = ui.checkbox(&mut perf, "Mode performance");
                r.on_hover_text("Coupe tous les aperçus pour soulager la carte graphique ; les sorties continuent");
                if perf != self.view.performance {
                    self.set_view(crate::view::ViewOptions { performance: perf, ..self.view });
                }
            });
            ui.add_space(12.0);
            let mut replay = None;
            let since = self.alerts_ui.session_start();
            let t = tally(self.chat.events(), since);
            let w = &self.alerts_ui.settings.widgets;
            let goal = (w.goal_title.clone(), w.goal_current, w.goal_target, w.goal_kind);
            ui.columns(2, |cols| {
                card(&mut cols[0], icon::TROPHY, if live { "Ce direct" } else { "Cette session" }, |ui| {
                    egui::Grid::new("bilan").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                        if let Some(n) = self.chat.viewers() {
                            kv(ui, "Spectateurs", crate::chat::thousands(n));
                        }
                        if let Some(n) = self.chat.followers() {
                            kv(ui, "Follows de la chaîne", crate::chat::thousands(n));
                        }
                        kv(ui, "Nouveaux follows", t.follows.to_string());
                        kv(ui, "Nouveaux abonnés", t.subs.to_string());
                        kv(ui, "Réabonnements", t.resubs.to_string());
                        kv(ui, "Abonnements offerts", t.gifts.to_string());
                        kv(ui, "Dons et Super Chats", t.tips.to_string());
                        kv(ui, "Bits", t.bits.to_string());
                        if t.coins > 0 {
                            kv(ui, "Pièces TikTok", crate::chat::thousands(u64::from(t.coins)));
                        }
                        let raids = match t.raids {
                            0 => "0".to_owned(),
                            n => format!("{n} ({} spectateurs)", t.viewers),
                        };
                        kv(ui, "Raids", raids);
                    });
                    ui.add_space(10.0);
                    let (title, cur, target, kind) = goal;
                    let unit = kind.unit();
                    ui.label(RichText::new(format!("{title} : {cur} / {target}{unit}")).color(TITLE()));
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
                    let p = if target > 0 { (cur as f32 / target as f32).min(1.0) } else { 0.0 };
                    ui.painter().rect_filled(r, 4.0, BORDER());
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(r.min, Vec2::new(r.width() * p, r.height())),
                        4.0,
                        ACCENT(),
                    );
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::ProgressIndicator,
                            true,
                            format!("{title} {cur} sur {target}"),
                        )
                    });
                });
                card(&mut cols[1], icon::BELL_RINGING, "Activité", |ui| {
                    let mut any = false;
                    for e in self.chat.events().rev().take(8) {
                        any = true;
                        if crate::chat::event_row(ui, e, None, self.chat.alerts.on) {
                            replay = Some(e.clone());
                        }
                    }
                    if !any {
                        ui.label(
                            RichText::new("Aucun événement : suivez vos chaînes dans le bloc Chat.").color(ICON()),
                        );
                    }
                });
            });
            if let Some(e) = replay {
                self.chat.alert_ask = Some(crate::chat::AlertAsk::Replay(e));
            }
            ui.add_space(12.0);
            card(ui, icon::CHAT_CIRCLE_TEXT, "Chat", |ui| {
                ui.allocate_ui(Vec2::new(ui.available_width(), 380.0), |ui| {
                    ui.set_min_height(380.0);
                    self.chat.chat_ui(ui);
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_chat::Platform;

    #[test]
    fn bilan_du_direct() {
        let t0 = SystemTime::now();
        let ev = |kind, t| Event {
            platform: Platform::Twitch,
            channel: "c".into(),
            user: "A".into(),
            kind,
            message: String::new(),
            time: t,
        };
        let list = [
            ev(EventKind::Sub { tier: 1 }, t0 - std::time::Duration::from_secs(9)),
            ev(EventKind::Sub { tier: 1 }, t0),
            ev(EventKind::Resub { tier: 1, months: 2 }, t0),
            ev(EventKind::GiftBomb { tier: 1, count: 5 }, t0),
            ev(EventKind::Bits { amount: 300 }, t0),
            ev(EventKind::Raid { viewers: 40 }, t0),
            ev(EventKind::Raid { viewers: 2 }, t0),
        ];
        assert_eq!(
            tally(list.iter(), t0),
            Tally { subs: 1, resubs: 1, gifts: 5, bits: 300, raids: 2, viewers: 42, ..Tally::default() }
        );
    }
}
