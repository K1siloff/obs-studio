//! Menu de chaque tranche du mixeur (Filtres, Propriétés audio avancées,
//! Propriétés) et fenêtre « Propriétés audio avancées » (le tableau
//! d'OBS), une vraie fenêtre du système indépendante de la fenêtre
//! principale. La fenêtre Filtres est dans `filters_dialog`.

use crate::App;
use crate::audio::{AudioProps, Capture};
use crate::theme::*;
use crate::widgets::section_box;
use eframe::egui::{self, Align2, FontId, Margin, RichText, Sense, Stroke};
use egui_phosphor::regular as icon;

pub(crate) fn advanced_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("propriétés audio avancées")
}

/// Ce que demande la roue d'une tranche.
pub(crate) enum StripAction {
    Filters(String),
    Advanced,
    Properties(String),
    /// Lier ou délier la source au mixeur de la scène au programme.
    Link(String),
    /// Durée du fondu de la scène au programme (`None` : la transition).
    Fade(Option<u32>),
}

/// Le menu d'une tranche (nom à flèche, comme `VolumeName` d'OBS).
pub(crate) fn strip_menu(resp: &egui::Response, uuid: &str, action: &mut Option<StripAction>) {
    egui::Popup::menu(resp).show(|ui| {
        ui.set_min_width(230.0);
        let item = |ui: &mut egui::Ui, g: &str, t: &str| {
            ui.add(egui::Button::new(RichText::new(format!("{g}  {t}")).color(PARAGRAPH())).frame(false)).clicked()
        };
        if item(ui, icon::FUNNEL, "Filtres") {
            *action = Some(StripAction::Filters(uuid.to_owned()));
        }
        if item(ui, icon::SLIDERS_HORIZONTAL, "Propriétés audio avancées…") {
            *action = Some(StripAction::Advanced);
        }
        if item(ui, icon::GEAR_SIX, "Propriétés") {
            *action = Some(StripAction::Properties(uuid.to_owned()));
        }
    });
}

impl App {
    pub(crate) fn strip_action(&mut self, a: StripAction) {
        match a {
            StripAction::Filters(uuid) => self.open_filters(&uuid),
            StripAction::Properties(uuid) => self.open_properties(&uuid),
            StripAction::Link(uuid) => self.toggle_link(&uuid),
            StripAction::Fade(ms) => self.set_mix_fade(ms),
            StripAction::Advanced => {
                if self.advanced_open {
                    self.focus_request = Some(advanced_viewport());
                }
                self.advanced_open = true;
            }
        }
    }

    /// Fenêtre « Propriétés audio avancées ».
    pub(crate) fn advanced_window(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.focus_request.take() {
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
        }
        if !self.advanced_open {
            return;
        }
        let b = egui::ViewportBuilder::default()
            .with_title("Propriétés audio avancées — OBS Studio (moteur Rust)")
            .with_inner_size([980.0, 360.0])
            .with_min_inner_size([760.0, 220.0]);
        let close = ctx.show_viewport_immediate(advanced_viewport(), b, |ui, _| {
            crate::motion::viewport_fade(ui);
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::same(16)))
                .show(ui, |ui| self.advanced_panel(ui));
            ui.input(|i| i.viewport().close_requested())
        });
        if close {
            self.advanced_open = false;
        }
    }

    fn advanced_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Propriétés audio avancées").font(medium(18.0)).color(TITLE()));
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Chaque réglage est enregistré dans la collection et s'annule avec Ctrl+Z. Balance et mono \
                 s'appliquent au son capté ; décalage, écoute et pistes attendent les sorties du moteur.",
            )
            .small()
            .color(ICON()),
        );
        ui.add_space(10.0);
        section_box(ui, "avancées", false, |ui| {
            egui::Frame::new().inner_margin(Margin::same(10)).show(ui, |ui| {
                if self.strips.is_empty() {
                    ui.label(RichText::new("Aucune source audio dans cette scène.").color(ICON()));
                    return;
                }
                let output_channels = self.output_channels;
                let mut edits: Vec<(String, String, AudioProps)> = Vec::new();
                egui::Grid::new("avancées-grille").num_columns(8).spacing([18.0, 10.0]).striped(false).show(ui, |ui| {
                    for h in ["Nom", "État", "Volume", "Mono", "Balance", "Décalage", "Écoute", "Pistes"] {
                        ui.label(RichText::new(h).small().color(ICON()));
                    }
                    ui.end_row();
                    for s in &mut self.strips {
                        ui.label(RichText::new(&s.name).color(TITLE()));
                        let (state, c) = match &s.capture {
                            Capture::Live { .. } => ("Mesurée", METER_GREEN()),
                            Capture::NotPorted(_) => ("Sans moteur", ICON()),
                            Capture::Waiting(_) => ("En attente", ICON()),
                            Capture::Failed(_) => ("Erreur", INFO()),
                        };
                        ui.label(RichText::new(state).color(c));
                        // Volume en dB, de -100 à 26 dB comme dans OBS.
                        let mut db = s.fader.db().max(-100.0);
                        let r = ui.add(
                            egui::DragValue::new(&mut db)
                                .range(-100.0..=26.0)
                                .speed(0.1)
                                .fixed_decimals(1)
                                .suffix(" dB")
                                .custom_formatter(|v, _| format!("{v:.1}").replace('.', ","))
                                .custom_parser(|t| t.replace(',', ".").trim_end_matches("dB").trim().parse().ok()),
                        );
                        if r.changed() {
                            s.set_db(db);
                        }
                        let mut p = s.props;
                        let mut label = None;
                        let name = s.name.clone();
                        let r = ui.checkbox(&mut p.mono, "");
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::CheckBox, true, p.mono, format!("Mono {name}"))
                        });
                        if r.changed() {
                            label = Some(if p.mono {
                                format!("Activer le son mono forcé sur '{name}'")
                            } else {
                                format!("Désactiver le son mono forcé sur '{name}'")
                            });
                        }
                        // Balance de 0 à 100 : grisée pour une source qui
                        // n'est pas en stéréo ou une sortie mono, comme OBS.
                        let stereo = match s.capture {
                            Capture::Live { channels, .. } => channels == 2,
                            _ => output_channels == 2,
                        };
                        ui.add_enabled_ui(stereo && output_channels != 1, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.spacing_mut().slider_width = 110.0;
                                ui.label(RichText::new("L").small().color(ICON()));
                                let mut v = (p.balance * 100.0).round() as i32;
                                let r = ui
                                    .add(egui::Slider::new(&mut v, 0..=100).show_value(false))
                                    .on_hover_text(balance_text(p.balance));
                                ui.label(RichText::new("R").small().color(ICON()));
                                if r.changed() {
                                    // Aimantation au centre à moins de 10.
                                    if (50 - v).abs() < 10 {
                                        v = 50;
                                    }
                                    p.balance = v as f32 / 100.0;
                                    label = Some(format!("Changer la balance audio sur '{name}'"));
                                }
                            });
                        });
                        let mut ms = p.sync / 1_000_000;
                        let r = ui.add(egui::DragValue::new(&mut ms).range(-950..=20000).speed(1.0).suffix(" ms"));
                        if r.changed() {
                            p.sync = ms * 1_000_000;
                            label = Some(format!("Modifier le décalage de la synchronisation audio sur '{name}'"));
                        }
                        if ui.checkbox(&mut p.monitoring, "Activer").changed() {
                            label = Some(format!("Modifier le Monitoring audio sur \"{name}\""));
                        }
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for t in 0..6 {
                                let on = p.mixers & (1 << t) != 0;
                                let (r, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
                                let hover = resp.hovered();
                                ui.painter().rect_filled(
                                    r,
                                    3.0,
                                    if on { ACCENT().linear_multiply(0.3) } else { SECTION() },
                                );
                                ui.painter().rect_stroke(
                                    r,
                                    3.0,
                                    Stroke::new(1.0, if on || hover { ACCENT() } else { BORDER() }),
                                    egui::StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    (t + 1).to_string(),
                                    FontId::proportional(11.0),
                                    if on { TITLE() } else { ICON() },
                                );
                                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                if resp.clicked() {
                                    p.mixers ^= 1 << t;
                                    label = Some(format!("Modifier les mélangeurs audio sur '{name}'"));
                                }
                                resp.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::CheckBox,
                                        true,
                                        on,
                                        format!("Piste {}", t + 1),
                                    )
                                });
                            }
                        })
                        .response
                        .on_hover_text("Pistes audio où OBS envoie la source");
                        if let Some(l) = label {
                            s.apply_props(p);
                            edits.push((l, s.uuid.clone(), p));
                        }
                        ui.end_row();
                    }
                });
                if let Some(doc) = self.doc.as_mut() {
                    for (label, uuid, p) in edits {
                        doc.edit_source(&label, &uuid, |src| {
                            src.flags = (src.flags & !(1 << 1)) | if p.mono { 1 << 1 } else { 0 };
                            src.balance = p.balance;
                            src.sync = p.sync;
                            src.monitoring_enabled = p.monitoring;
                            src.mixers = p.mixers;
                        });
                    }
                }
            });
        });
    }
}

/// « Centre », « 30 % à gauche » : la balance d'OBS va de 0 (gauche) à 1.
fn balance_text(b: f32) -> String {
    let pct = ((b - 0.5) * 200.0).round() as i32;
    match pct {
        0 => "Centre".into(),
        p if p < 0 => format!("{} % à gauche", -p),
        p => format!("{p} % à droite"),
    }
}
