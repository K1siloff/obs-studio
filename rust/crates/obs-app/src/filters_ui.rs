//! Fenêtres des sources audio, ouvertes depuis la roue de chaque tranche du
//! mixeur : « Filtres audio » (liste des filtres à gauche, réglages à
//! droite, comme la fenêtre de filtres d'OBS et de Streamlabs) et
//! « Propriétés audio avancées » (le tableau d'OBS). Chacune est une vraie
//! fenêtre du système, indépendante de la fenêtre principale.
//!
//! Les filtres modifiés agissent tout de suite sur le son mesuré ; ils ne
//! sont pas encore écrits dans la collection d'OBS.

use crate::App;
use crate::audio::{ADDABLE_FILTERS, AudioProps, Capture, Chain};
use crate::docks::filter_label;
use crate::theme::*;
use crate::widgets::{icon_button, section_box};
use eframe::egui::{self, Align, Align2, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke};
use egui_phosphor::regular as icon;
use obs_audio::filters;
use obs_data::Data;
use std::sync::{Arc, Mutex};

/// Une fenêtre « Filtres audio » ouverte.
pub(crate) struct FilterWindow {
    pub uuid: String,
    pub selected: usize,
}

pub(crate) fn filters_viewport(uuid: &str) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("filtres", uuid))
}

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
            ui.add(egui::Button::new(RichText::new(format!("{g}  {t}")).color(PARAGRAPH)).frame(false)).clicked()
        };
        if item(ui, icon::FUNNEL, "Filtres audio…") {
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
            StripAction::Filters(uuid) => {
                if !self.filter_windows.iter().any(|w| w.uuid == uuid) {
                    self.filter_windows.push(FilterWindow { uuid, selected: 0 });
                } else {
                    // Déjà ouverte : on la ramène devant.
                    self.focus_request = Some(filters_viewport(&uuid));
                }
            }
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

    /// Fenêtres « Filtres audio » ouvertes, une par source.
    pub(crate) fn filter_windows(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.focus_request.take() {
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
        }
        let list = std::mem::take(&mut self.filter_windows);
        let mut keep = Vec::new();
        for mut w in list {
            // La source n'est plus dans le mixeur (autre scène) : la fenêtre
            // se ferme, comme dans OBS quand la source disparaît.
            let Some(strip) = self.strips.iter().find(|s| s.uuid == w.uuid) else { continue };
            let chain = strip.chain.clone();
            let name = strip.name.clone();
            let capture = strip.capture.clone();
            let b = egui::ViewportBuilder::default()
                .with_title(format!("Filtres audio — {name}"))
                .with_inner_size([860.0, 540.0])
                .with_min_inner_size([640.0, 400.0]);
            let close = ctx.show_viewport_immediate(filters_viewport(&w.uuid), b, |ui, _| {
                crate::motion::viewport_fade(ui);
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(Margin::same(16)))
                    .show(ui, |ui| filters_panel(ui, &chain, &mut w.selected, &name, &capture));
                ui.input(|i| i.viewport().close_requested())
            });
            if !close {
                keep.push(w);
            }
        }
        keep.append(&mut self.filter_windows);
        self.filter_windows = keep;
    }

    /// Fenêtre « Propriétés audio avancées ».
    pub(crate) fn advanced_window(&mut self, ctx: &egui::Context) {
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
                .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(Margin::same(16)))
                .show(ui, |ui| self.advanced_panel(ui));
            ui.input(|i| i.viewport().close_requested())
        });
        if close {
            self.advanced_open = false;
        }
    }

    fn advanced_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Propriétés audio avancées").font(medium(18.0)).color(TITLE));
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Chaque réglage est enregistré dans la collection et s'annule avec Ctrl+Z. Balance et mono \
                 s'appliquent au son capté ; décalage, écoute et pistes attendent les sorties du moteur.",
            )
            .small()
            .color(ICON),
        );
        ui.add_space(10.0);
        section_box(ui, "avancées", false, |ui| {
            egui::Frame::new().inner_margin(Margin::same(10)).show(ui, |ui| {
                if self.strips.is_empty() {
                    ui.label(RichText::new("Aucune source audio dans cette scène.").color(ICON));
                    return;
                }
                let output_channels = self.output_channels;
                let mut edits: Vec<(String, String, AudioProps)> = Vec::new();
                egui::Grid::new("avancées-grille").num_columns(8).spacing([18.0, 10.0]).striped(false).show(ui, |ui| {
                    for h in ["Nom", "État", "Volume", "Mono", "Balance", "Décalage", "Écoute", "Pistes"] {
                        ui.label(RichText::new(h).small().color(ICON));
                    }
                    ui.end_row();
                    for s in &mut self.strips {
                        ui.label(RichText::new(&s.name).color(TITLE));
                        let (state, c) = match &s.capture {
                            Capture::Live { .. } => ("Mesurée", METER_GREEN),
                            Capture::NotPorted(_) => ("Sans moteur", ICON),
                            Capture::Failed(_) => ("Erreur", INFO),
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
                                ui.label(RichText::new("L").small().color(ICON));
                                let mut v = (p.balance * 100.0).round() as i32;
                                let r = ui
                                    .add(egui::Slider::new(&mut v, 0..=100).show_value(false))
                                    .on_hover_text(balance_text(p.balance));
                                ui.label(RichText::new("R").small().color(ICON));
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
                                    if on { ACCENT.linear_multiply(0.3) } else { SECTION },
                                );
                                ui.painter().rect_stroke(
                                    r,
                                    3.0,
                                    Stroke::new(1.0, if on || hover { ACCENT } else { BORDER }),
                                    egui::StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    (t + 1).to_string(),
                                    FontId::proportional(11.0),
                                    if on { TITLE } else { ICON },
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

/// Contenu de la fenêtre « Filtres audio ».
fn filters_panel(ui: &mut egui::Ui, chain: &Arc<Mutex<Chain>>, selected: &mut usize, name: &str, capture: &Capture) {
    let mut c = chain.lock().unwrap_or_else(|e| e.into_inner());
    if *selected >= c.slots.len() {
        *selected = c.slots.len().saturating_sub(1);
    }

    // En-tête : titre, source, état du moteur.
    ui.horizontal(|ui| {
        ui.label(RichText::new("Filtres audio").font(medium(18.0)).color(TITLE));
        ui.label(RichText::new(name).color(ICON));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (t, col) = match capture {
                Capture::Live { rate, .. } => (format!("Mesurée en direct, {} kHz", rate / 1000), METER_GREEN),
                Capture::NotPorted(what) => (format!("Pas encore de moteur pour : {what}"), ICON),
                Capture::Failed(e) => (format!("Périphérique : {e}"), INFO),
            };
            ui.label(RichText::new(t).small().color(col));
            let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, col);
        });
    });
    ui.add_space(10.0);

    let footer_h = 34.0;
    let area = ui.available_rect_before_wrap();
    let list_w = 270.0;
    let left = Rect::from_min_max(area.min, Pos2::new(area.left() + list_w, area.bottom() - footer_h));
    let right = Rect::from_min_max(Pos2::new(left.right() + 14.0, area.top()), Pos2::new(area.right(), left.bottom()));
    let foot = Rect::from_min_max(Pos2::new(area.left(), left.bottom() + 8.0), area.max);

    let mut l = ui.new_child(egui::UiBuilder::new().id_salt("liste").max_rect(left));
    filter_list(&mut l, &mut c, selected);
    let mut r = ui.new_child(egui::UiBuilder::new().id_salt("réglages").max_rect(right));
    filter_settings(&mut r, &mut c, *selected, capture);
    let mut f = ui.new_child(egui::UiBuilder::new().id_salt("pied").max_rect(foot));
    let mut note = String::from(
        "Les réglages agissent tout de suite sur le son mesuré. Ils ne sont pas encore écrits dans la \
         collection d'OBS : au prochain lancement, ceux d'OBS reviennent.",
    );
    if c.video_filters > 0 {
        let n = c.video_filters;
        note.push_str(&format!(
            " {n} filtre{} vidéo de la source attend{} le moteur vidéo (phase 4).",
            if n > 1 { "s" } else { "" },
            if n > 1 { "ent" } else { "" }
        ));
    }
    f.label(RichText::new(note).small().color(if c.edited { INFO } else { ICON }));
    ui.allocate_rect(area, Sense::hover());
}

/// Colonne de gauche : ajout, liste avec l'œil d'activation, ordre et
/// suppression.
fn filter_list(ui: &mut egui::Ui, c: &mut Chain, selected: &mut usize) {
    ui.horizontal(|ui| {
        ui.set_height(30.0);
        ui.label(RichText::new("Filtres").font(medium(15.0)).color(TITLE));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let resp = icon_button(ui, icon::PLUS, ACCENT, "Ajouter un filtre");
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(220.0);
                ui.label(RichText::new("Filtres portés").small().color(ICON));
                for id in ADDABLE_FILTERS {
                    let label = filter_label(id);
                    if ui.add(egui::Button::new(RichText::new(label).color(PARAGRAPH)).frame(false)).clicked() {
                        *selected = c.add(id, label);
                    }
                }
            });
        });
    });
    ui.add_space(4.0);

    let toolbar_h = 36.0;
    let list =
        Rect::from_min_max(ui.cursor().min, Pos2::new(ui.max_rect().right(), ui.max_rect().bottom() - toolbar_h));
    let mut lu = ui.new_child(egui::UiBuilder::new().id_salt("lignes").max_rect(list));
    section_box(&mut lu, "filtres-liste", false, |ui| {
        if c.slots.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("   Aucun filtre audio.\n   Ajoute-en un avec +.").color(ICON));
            return;
        }
        let mut toggle = None;
        for i in 0..c.slots.len() {
            let problem = c.problem(i).is_some();
            let slot = &c.slots[i];
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click());
            let sel = i == *selected;
            let p = ui.painter();
            if sel {
                p.rect(rect, 2.0, PRIMARY, Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
            } else if resp.hovered() {
                p.rect(rect, 2.0, HOVER, Stroke::new(1.0, BUTTON), egui::StrokeKind::Inside);
            }
            let dim = !slot.enabled;
            let glyph_c = if sel { TITLE } else { PARAGRAPH };
            p.text(
                Pos2::new(rect.left() + 12.0, rect.center().y),
                Align2::LEFT_CENTER,
                icon::SLIDERS_HORIZONTAL,
                FontId::proportional(15.0),
                glyph_c,
            );
            let text_c = if dim {
                ICON
            } else if sel {
                TITLE
            } else {
                PARAGRAPH
            };
            let eye = Rect::from_center_size(Pos2::new(rect.right() - 20.0, rect.center().y), egui::vec2(26.0, 26.0));
            let mut text_right = eye.left() - 4.0;
            if problem && slot.enabled {
                p.text(
                    Pos2::new(eye.left() - 10.0, rect.center().y),
                    Align2::CENTER_CENTER,
                    icon::WARNING,
                    FontId::proportional(14.0),
                    WARNING,
                );
                text_right -= 20.0;
            }
            let clip =
                Rect::from_min_max(Pos2::new(rect.left() + 36.0, rect.top()), Pos2::new(text_right, rect.bottom()));
            let g = p.layout_no_wrap(slot.name.clone(), FontId::proportional(14.0), text_c);
            p.with_clip_rect(clip).galley(Pos2::new(clip.left(), rect.center().y - g.size().y / 2.0), g, text_c);
            // L'œil, au-dessus de la ligne pour recevoir son propre clic.
            let er = ui.interact(eye, ui.scope_id().with(("œil", i)), Sense::click());
            let (g, col) = if slot.enabled { (icon::EYE, ICON) } else { (icon::EYE_SLASH, ICON) };
            if er.hovered() {
                ui.painter().rect_filled(eye, 4.0, BACKGROUND);
            }
            ui.painter().text(
                eye.center(),
                Align2::CENTER_CENTER,
                g,
                FontId::proportional(15.0),
                if er.hovered() { TITLE } else { col },
            );
            if er.on_hover_text(if slot.enabled { "Désactiver" } else { "Activer" }).clicked() {
                toggle = Some(i);
            } else if resp.clicked() {
                *selected = i;
            }
        }
        if let Some(i) = toggle {
            let on = !c.slots[i].enabled;
            c.set_enabled(i, on);
        }
    });

    // Barre du bas : monter, descendre, supprimer (comme sous la liste d'OBS).
    let bar = Rect::from_min_max(Pos2::new(list.left(), list.bottom() + 4.0), ui.max_rect().max);
    let mut b = ui
        .new_child(egui::UiBuilder::new().id_salt("barre").max_rect(bar).layout(Layout::left_to_right(Align::Center)));
    let n = c.slots.len();
    let i = *selected;
    let can_up = n > 0 && i > 0;
    let can_down = n > 0 && i + 1 < n;
    if b.add_enabled_ui(can_up, |ui| icon_button(ui, icon::ARROW_UP, ICON, "Monter")).inner.clicked() {
        c.swap(i - 1, i);
        *selected = i - 1;
    }
    if b.add_enabled_ui(can_down, |ui| icon_button(ui, icon::ARROW_DOWN, ICON, "Descendre")).inner.clicked() {
        c.swap(i, i + 1);
        *selected = i + 1;
    }
    b.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui.add_enabled_ui(n > 0, |ui| icon_button(ui, icon::TRASH, WARNING, "Supprimer le filtre")).inner.clicked() {
            c.remove(i);
            *selected = i.saturating_sub(1);
        }
    });
}

/// Partie droite : nom, état et réglages du filtre choisi.
fn filter_settings(ui: &mut egui::Ui, c: &mut Chain, i: usize, capture: &Capture) {
    section_box(ui, "filtre-réglages", false, |ui| {
        egui::Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
            if c.slots.is_empty() {
                ui.label(RichText::new("Choisis ou ajoute un filtre pour voir ses réglages.").color(ICON));
                return;
            }
            let problem = c.problem(i);
            let no_engine = c.info().is_none();
            let slot = &mut c.slots[i];
            ui.horizontal(|ui| {
                ui.label(RichText::new(&slot.name).font(medium(17.0)).color(TITLE));
                ui.label(RichText::new(filter_label(&slot.id)).color(ICON));
            });
            ui.add_space(4.0);
            let (t, col) = if !slot.enabled {
                ("Désactivé : le son passe sans ce filtre".to_owned(), ICON)
            } else if let Some(p) = &problem {
                (format!("Ignoré : {p}"), WARNING)
            } else if no_engine {
                let why = match capture {
                    Capture::NotPorted(w) => format!("pas encore de moteur pour : {w}"),
                    Capture::Failed(e) => format!("périphérique : {e}"),
                    Capture::Live { .. } => "périphérique pas encore ouvert".into(),
                };
                (format!("Réglages gardés, rien n'est appliqué ({why})"), INFO)
            } else {
                ("Appliqué avant le vumètre, au bit près comme OBS".to_owned(), METER_GREEN)
            };
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 16.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, col);
                ui.label(RichText::new(t).small().color(col));
            });
            ui.add_space(14.0);

            let changed = params(ui, &slot.id, &mut slot.settings);
            ui.add_space(18.0);
            let reset = ui
                .add(
                    egui::Button::new(
                        RichText::new(format!("{}  Valeurs par défaut", icon::ARROW_COUNTER_CLOCKWISE))
                            .color(PARAGRAPH),
                    )
                    .fill(BORDER),
                )
                .on_hover_text("Remet les réglages d'origine du filtre");
            if reset.clicked() {
                slot.settings = Data::new();
                filters::defaults(&slot.id, &mut slot.settings);
            }
            if changed || reset.clicked() {
                c.settings_changed(i);
            }
        });
    });
}

/// Réglages d'un filtre, avec les bornes, pas et libellés d'OBS. Renvoie
/// vrai quand une valeur a changé.
fn params(ui: &mut egui::Ui, id: &str, s: &mut Data) -> bool {
    let mut changed = false;
    ui.spacing_mut().slider_width = (ui.available_width() - 260.0).clamp(160.0, 360.0);
    egui::Grid::new(("réglages", id)).num_columns(2).spacing([20.0, 12.0]).min_col_width(150.0).show(ui, |ui| {
        let mut f = |ui: &mut egui::Ui, label: &str, key: &str, lo: f64, hi: f64, step: f64, suffix: &str| {
            ui.label(RichText::new(label).color(PARAGRAPH));
            let mut v = s.get_double(key);
            if float_slider(ui, &mut v, lo, hi, step, suffix) {
                s.set_double(key, v);
                changed = true;
            }
            ui.end_row();
        };
        match id {
            "gain_filter" => f(ui, "Gain", "db", -30.0, 30.0, 0.1, " dB"),
            "noise_gate_filter" => {
                f(ui, "Seuil de fermeture", "close_threshold", -96.0, 0.0, 1.0, " dB");
                f(ui, "Seuil d'ouverture", "open_threshold", -96.0, 0.0, 1.0, " dB");
            }
            "compressor_filter" => {
                f(ui, "Ratio", "ratio", 1.0, 32.0, 0.5, ":1");
                f(ui, "Seuil", "threshold", -60.0, 0.0, 0.1, " dB");
            }
            "limiter_filter" => f(ui, "Seuil", "threshold", -60.0, 0.0, 0.1, " dB"),
            "expander_filter" => {
                f(ui, "Ratio", "ratio", 1.0, 20.0, 0.1, ":1");
                f(ui, "Seuil", "threshold", -60.0, 0.0, 0.1, " dB");
            }
            "upward_compressor_filter" => {
                f(ui, "Ratio", "ratio", 0.0, 1.0, 0.1, ":1");
                f(ui, "Seuil", "threshold", -60.0, 0.0, 0.1, " dB");
            }
            "basic_eq_filter" => {
                f(ui, "Aiguës", "high", -20.0, 20.0, 0.1, " dB");
                f(ui, "Medium", "mid", -20.0, 20.0, 0.1, " dB");
                f(ui, "Basses", "low", -20.0, 20.0, 0.1, " dB");
            }
            _ => {}
        }
        let mut n = |ui: &mut egui::Ui, label: &str, key: &str, lo: i64, hi: i64, suffix: &str| {
            ui.label(RichText::new(label).color(PARAGRAPH));
            let mut v = s.get_int(key);
            if ui.add(egui::Slider::new(&mut v, lo..=hi).suffix(suffix)).changed() {
                s.set_int(key, v);
                changed = true;
            }
            ui.end_row();
        };
        match id {
            "noise_gate_filter" => {
                n(ui, "Temps d'attaque", "attack_time", 0, 10000, " ms");
                n(ui, "Temps de maintien", "hold_time", 0, 10000, " ms");
                n(ui, "Temps de relâche", "release_time", 0, 10000, " ms");
            }
            "compressor_filter" => {
                n(ui, "Attaque", "attack_time", 1, 500, " ms");
                n(ui, "Relâchement", "release_time", 1, 1000, " ms");
            }
            "limiter_filter" => n(ui, "Relâchement", "release_time", 1, 1000, " ms"),
            "expander_filter" | "upward_compressor_filter" => {
                n(ui, "Attaque", "attack_time", 1, 100, " ms");
                n(ui, "Relâchement", "release_time", 1, 1000, " ms");
            }
            _ => {}
        }
        // Après les durées, comme dans OBS.
        let mut f = |ui: &mut egui::Ui, label: &str, key: &str, lo: f64, hi: f64, step: f64, suffix: &str| {
            ui.label(RichText::new(label).color(PARAGRAPH));
            let mut v = s.get_double(key);
            if float_slider(ui, &mut v, lo, hi, step, suffix) {
                s.set_double(key, v);
                changed = true;
            }
            ui.end_row();
        };
        match id {
            "compressor_filter" => f(ui, "Gain en sortie", "output_gain", -32.0, 32.0, 0.1, " dB"),
            "expander_filter" | "upward_compressor_filter" => {
                f(ui, "Gain en sortie", "output_gain", -32.0, 32.0, 0.1, " dB")
            }
            _ => {}
        }
        match id {
            "expander_filter" => {
                changed |= list(ui, "Pré-réglages", s, "presets", &[("expander", "Expandeur"), ("gate", "Gate")]);
                changed |= list(ui, "Détection", s, "detector", &[("RMS", "RMS"), ("peak", "Crête")]);
            }
            "upward_compressor_filter" => {
                ui.label(RichText::new("Largeur du coude").color(PARAGRAPH));
                let mut v = s.get_int("knee_width");
                if ui.add(egui::Slider::new(&mut v, 0..=20).suffix(" dB")).changed() {
                    s.set_int("knee_width", v);
                    changed = true;
                }
                ui.end_row();
            }
            "compressor_filter" => {
                ui.label(RichText::new("Source pour la Sidechain/Ducking").color(PARAGRAPH));
                let side = s.get_string("sidechain_source");
                let t = if side.is_empty() || side == "none" {
                    "Aucune (la sidechain n'est pas encore portée)".to_owned()
                } else {
                    format!("{side} (sidechain pas encore portée : ignorée)")
                };
                ui.label(RichText::new(t).color(ICON));
                ui.end_row();
            }
            "noise_suppress_filter" | "noise_suppress_filter_v2" => {
                changed |= list(
                    ui,
                    "Méthode",
                    s,
                    "method",
                    &[
                        ("speex", "Speex (faible utilisation du processeur, faible qualité)"),
                        ("rnnoise", "RNNoise (bonne qualité, plus d'utilisation du processeur)"),
                    ],
                );
                // Le seuil ne sert qu'à Speex, comme dans OBS.
                if s.get_string("method") == "speex" {
                    ui.label(RichText::new("Seuil de suppression").color(PARAGRAPH));
                    let mut v = s.get_int("suppress_level");
                    if ui.add(egui::Slider::new(&mut v, -60..=0).suffix(" dB")).changed() {
                        s.set_int("suppress_level", v);
                        changed = true;
                    }
                    ui.end_row();
                }
            }
            "invert_polarity_filter" => {
                ui.label(RichText::new("Ce filtre n'a pas de réglage.").color(ICON));
                ui.end_row();
            }
            "vst_filter" | "async_delay_filter" => {
                ui.label(RichText::new("Pas encore porté : les réglages restent ceux d'OBS.").color(ICON));
                ui.end_row();
            }
            _ => {}
        }
    });
    changed
}

/// Curseur flottant au pas d'OBS, avec la virgule française.
fn float_slider(ui: &mut egui::Ui, v: &mut f64, lo: f64, hi: f64, step: f64, suffix: &str) -> bool {
    let decimals = if step >= 1.0 { 0 } else { 1 };
    ui.add(
        egui::Slider::new(v, lo..=hi)
            .step_by(step)
            .suffix(suffix)
            .custom_formatter(move |x, _| format!("{x:.decimals$}").replace('.', ","))
            .custom_parser(|t| {
                t.replace(',', ".").trim_end_matches(|c: char| c.is_alphabetic() || c == ':').trim().parse().ok()
            }),
    )
    .changed()
}

/// Liste déroulante d'une valeur texte.
fn list(ui: &mut egui::Ui, label: &str, s: &mut Data, key: &str, items: &[(&str, &str)]) -> bool {
    ui.label(RichText::new(label).color(PARAGRAPH));
    let cur = s.get_string(key).to_owned();
    let shown = items.iter().find(|(v, _)| *v == cur).map_or(cur.as_str(), |(_, l)| l);
    let mut pick = None;
    egui::ComboBox::from_id_salt((label, key)).selected_text(shown).width(380.0).show_ui(ui, |ui| {
        for (v, l) in items {
            if ui.selectable_label(cur == *v, *l).clicked() && cur != *v {
                pick = Some(*v);
            }
        }
    });
    ui.end_row();
    match pick {
        Some(v) => {
            s.set_string(key, v);
            true
        }
        None => false,
    }
}
