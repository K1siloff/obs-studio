//! Fenêtre « Alertes » (Outils) : adresse de la boîte d'alertes, ajout à
//! la scène en source Navigateur, apparence, et pour chaque sorte
//! d'alerte son message, son image, son son, sa durée, et un essai.

use crate::App;
use crate::overlay::{self, KINDS, Server, Settings};
use crate::theme::*;
use eframe::egui::{self, Color32, RichText};
use egui_phosphor::regular as icon;

pub(crate) struct AlertsUi {
    pub open: bool,
    pub server: Option<Server>,
    /// Pourquoi le serveur ne tourne pas.
    pub error: Option<String>,
    pub settings: Settings,
    saved: Settings,
    /// Réglages enregistrés dans `alertes.json` (jamais dans les essais).
    persist: bool,
}

impl AlertsUi {
    /// `start` : réglages lus et serveur lancé (pas dans les essais, qui le
    /// lancent eux-mêmes).
    pub fn new(start: bool) -> Self {
        let settings = if start { Settings::load() } else { Settings::default() };
        let (server, error) = if start {
            match Server::start(settings.port, settings.clone()) {
                Ok(s) => (Some(s), None),
                Err(e) => {
                    log::warn!("Overlays: {e}");
                    (None, Some(e))
                }
            }
        } else {
            (None, None)
        };
        Self { open: false, server, error, saved: settings.clone(), settings, persist: start }
    }

    /// Lance (ou relance) le serveur sur le port choisi.
    pub fn restart(&mut self) {
        self.server = None;
        match Server::start(self.settings.port, self.settings.clone()) {
            Ok(s) => {
                self.server = Some(s);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
}

fn hex_to_color(s: &str) -> Color32 {
    let h = s.trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0xffffff);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn color_to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// Nom du fichier choisi, ou « aucun ».
fn file_label(path: &str) -> String {
    if path.is_empty() {
        "aucun".into()
    } else {
        std::path::Path::new(path).file_name().map_or(path.to_owned(), |n| n.to_string_lossy().into_owned())
    }
}

impl App {
    /// Chaque image : les événements du chat partent en alertes.
    pub(crate) fn alerts_tick(&mut self) {
        let fresh = self.chat.take_fresh();
        if let Some(s) = &self.alerts_ui.server {
            for e in &fresh {
                s.event(e);
            }
        }
    }

    /// Source Navigateur de la boîte d'alertes dans la scène affichée.
    fn add_alert_box(&mut self) {
        let Some(url) = self.alerts_ui.server.as_ref().map(|s| s.url("alertes")) else { return };
        let scene = self.scene.clone();
        let Some(doc) = self.doc.as_mut() else { return };
        let Some((uuid, _)) = doc.add_new_source(&scene, "browser_source", "Boîte d'alertes", true) else { return };
        let name = doc.coll.sources().into_iter().find(|s| s.uuid == uuid).map(|s| s.name).unwrap_or_default();
        doc.edit_source(&format!("Ajouter '{name}'"), &uuid, |s| {
            s.settings.set_bool("is_local_file", false);
            s.settings.set_string("url", &url);
            s.settings.set_int("width", 800);
            s.settings.set_int("height", 600);
            s.settings.set_bool("reroute_audio", true);
        });
        log::info!("User added alert box '{name}' to scene '{scene}'");
        self.refresh();
        self.selected = Some(uuid);
    }

    pub(crate) fn alerts_window(&mut self, ctx: &egui::Context) {
        if !self.alerts_ui.open {
            return;
        }
        let mut open = true;
        let mut s = self.alerts_ui.settings.clone();
        let url = self.alerts_ui.server.as_ref().map(|v| v.url("alertes"));
        let listeners = self.alerts_ui.server.as_ref().map_or(0, Server::listeners);
        let error = self.alerts_ui.error.clone();
        let scene = self.scene.clone();
        let editable = self.can_edit();
        let (mut add, mut retry, mut copy) = (false, false, None);
        let mut test = None;
        egui::Window::new("Alertes")
            .open(&mut open)
            .collapsible(false)
            .default_width(620.0)
            .default_height(640.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "Les abonnements, réabonnements, abonnements offerts, raids et bits des chaînes suivies \
                             dans le Chat s'affichent dans la boîte d'alertes, une page servie par le logiciel et \
                             montrée par une source Navigateur (comme les widgets de Streamlabs). Les follows et \
                             les dons arriveront avec le compte du site.",
                        )
                        .small()
                        .color(ICON()),
                    );
                    ui.add_space(8.0);
                    match (&url, &error) {
                        (Some(u), _) => {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(icon::GLOBE).color(ICON()));
                                ui.label(RichText::new(u).color(TITLE()));
                                if ui.button(format!("{}  Copier", icon::COPY)).clicked() {
                                    copy = Some(u.clone());
                                }
                            });
                            ui.label(
                                RichText::new(match listeners {
                                    0 => "Aucune page ouverte".to_owned(),
                                    1 => "1 page ouverte".to_owned(),
                                    n => format!("{n} pages ouvertes"),
                                })
                                .small()
                                .color(ICON()),
                            );
                        }
                        (None, Some(e)) => {
                            ui.label(
                                RichText::new(format!("{}  Serveur arrêté : {e}", icon::WARNING)).color(WARNING()),
                            );
                        }
                        _ => {}
                    }
                    ui.horizontal(|ui| {
                        ui.label("Port");
                        let r = ui.add(egui::DragValue::new(&mut s.port).range(1024..=65535));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Port des overlays"));
                        if ui.button("Relancer le serveur").clicked() {
                            retry = true;
                        }
                    });
                    ui.add_space(6.0);
                    let b = ui.add_enabled(
                        editable && url.is_some(),
                        egui::Button::new(format!("{}  Ajouter la boîte d'alertes à « {scene} »", icon::PLUS)),
                    );
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            b.enabled(),
                            "Ajouter la boîte d'alertes à la scène",
                        )
                    });
                    add = b.clicked();
                    ui.add_space(10.0);
                    ui.label(RichText::new("Apparence").font(medium(14.0)).color(TITLE()));
                    egui::Grid::new("alertes-apparence").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label("Taille du texte");
                        let r = ui.add(egui::DragValue::new(&mut s.font_size).range(12..=160).suffix(" px"));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Taille du texte"));
                        ui.end_row();
                        for (label, value) in
                            [("Couleur du texte", &mut s.text_color), ("Mise en valeur", &mut s.accent)]
                        {
                            ui.label(label);
                            let mut c = hex_to_color(value);
                            if ui.color_edit_button_srgba(&mut c).changed() {
                                *value = color_to_hex(c);
                            }
                            ui.end_row();
                        }
                        ui.label("Bits minimum");
                        let r = ui.add(egui::DragValue::new(&mut s.min_bits).range(1..=1_000_000));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Bits minimum"));
                        ui.end_row();
                    });
                    for (key, title) in KINDS {
                        ui.add_space(8.0);
                        let a = s.kind_mut(key).expect("sorte connue");
                        egui::CollapsingHeader::new(RichText::new(title).font(medium(14.0)).color(TITLE()))
                            .id_salt(("alerte", key))
                            .default_open(key == "sub")
                            .show(ui, |ui| {
                                let r = ui.checkbox(&mut a.enabled, "Afficher cette alerte");
                                r.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::CheckBox,
                                        true,
                                        a.enabled,
                                        format!("Afficher l'alerte {title}"),
                                    )
                                });
                                egui::Grid::new(("alerte-grille", key)).num_columns(2).spacing([12.0, 6.0]).show(
                                    ui,
                                    |ui| {
                                        ui.label("Message");
                                        let r = ui.add(egui::TextEdit::singleline(&mut a.message).desired_width(420.0));
                                        r.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::Role::TextInput,
                                                true,
                                                format!("Message {title}"),
                                            )
                                        });
                                        ui.end_row();
                                        for (label, path, image) in
                                            [("Image", &mut a.image, true), ("Son", &mut a.sound, false)]
                                        {
                                            ui.label(label);
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(file_label(path)).color(PARAGRAPH()));
                                                if ui.button("Choisir…").clicked() {
                                                    let d =
                                                        rfd::FileDialog::new().set_title(format!("{label} : {title}"));
                                                    let d = if image {
                                                        d.add_filter("Images", &["png", "gif", "jpg", "jpeg", "webp"])
                                                    } else {
                                                        d.add_filter("Sons", &["mp3", "ogg", "wav"])
                                                    };
                                                    if let Some(f) = d.pick_file() {
                                                        *path = f.to_string_lossy().into_owned();
                                                    }
                                                }
                                                if !path.is_empty() && ui.button("Retirer").clicked() {
                                                    path.clear();
                                                }
                                            });
                                            ui.end_row();
                                        }
                                        ui.label("Volume");
                                        ui.add(egui::Slider::new(&mut a.volume, 0..=100).suffix(" %"));
                                        ui.end_row();
                                        ui.label("Durée");
                                        ui.add(egui::Slider::new(&mut a.duration, 1.0..=30.0).suffix(" s"));
                                        ui.end_row();
                                    },
                                );
                                let b = ui.button(format!("{}  Tester", icon::PLAY));
                                b.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Tester {title}"))
                                });
                                if b.clicked() {
                                    test = Some(key);
                                }
                            });
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Dans les messages : {nom}, {mois}, {nombre}, {destinataire}, {spectateurs}, {montant}, \
                             {niveau}.",
                        )
                        .small()
                        .color(ICON()),
                    );
                });
            });
        if let Some(u) = copy {
            ctx.copy_text(u);
        }
        let ui = &mut self.alerts_ui;
        if s != ui.settings {
            ui.settings = s;
            if let Some(v) = &ui.server {
                v.set_settings(ui.settings.clone());
            }
        }
        if ui.persist && ui.settings != ui.saved {
            match ui.settings.save() {
                Ok(()) => ui.saved = ui.settings.clone(),
                Err(e) => log::warn!("alertes.json: {e}"),
            }
        }
        if retry {
            ui.restart();
        }
        if let Some(k) = test
            && let Some(v) = &ui.server
            && !v.alert(k, &overlay::sample(k), "Message d'essai")
        {
            self.notify("Cette alerte est coupée : cochez « Afficher cette alerte » pour l'essayer.");
        }
        if add {
            self.add_alert_box();
        }
        if !open {
            self.alerts_ui.open = false;
        }
    }
}
