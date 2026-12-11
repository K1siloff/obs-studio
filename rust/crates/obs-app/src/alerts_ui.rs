//! Fenêtre « Alertes et widgets » (Outils) : le serveur local des
//! overlays, puis un onglet par page (boîte d'alertes, chat à l'écran,
//! liste d'événements, objectif, compteur, générique de fin, roue, mur
//! d'emotes) avec son adresse, son ajout à la scène en source Navigateur et
//! ses réglages.

use crate::App;
use crate::chat::Fresh;
use crate::overlay::{self, KINDS, Server, Settings};
use crate::overlay_widgets::{self as widgets, GoalKind, PAGES};
use crate::theme::*;
use eframe::egui::{self, Color32, RichText};
use egui_phosphor::regular as icon;
use serde_json::json;
use std::time::SystemTime;

pub(crate) struct AlertsUi {
    pub open: bool,
    pub server: Option<Server>,
    /// Pourquoi le serveur ne tourne pas.
    pub error: Option<String>,
    pub settings: Settings,
    /// Derniers réglages donnés au serveur, et enregistrés.
    sent: Settings,
    saved: Settings,
    /// Réglages enregistrés dans `alertes.json` (jamais dans les essais).
    persist: bool,
    /// Onglet affiché (indice dans [`PAGES`]).
    pub tab: usize,
    /// Début du générique : le lancement, puis chaque début de direct.
    session_start: SystemTime,
    was_live: bool,
    /// Listes (événements, générique) déjà données au serveur.
    published: bool,
    pub last_spin: Option<String>,
    /// Onglet « Thèmes ».
    pub theme: crate::overlay_themes::ThemeForm,
}

impl AlertsUi {
    /// L'onglet « Thèmes » (les habillages) est affiché.
    pub fn on_themes(&self) -> bool {
        self.tab >= PAGES.len()
    }

    /// Ouvre la fenêtre sur les habillages, ou sur les alertes et widgets.
    pub fn open_themes(&mut self) {
        (self.open, self.tab) = (true, PAGES.len());
    }

    pub fn open_widgets(&mut self) {
        self.open = true;
        if self.on_themes() {
            self.tab = 0;
        }
    }

    /// `start` : réglages lus et serveur lancé (pas dans les essais, qui le
    /// lancent eux-mêmes).
    pub fn new(start: bool) -> Self {
        let settings = if start { Settings::load() } else { Settings::default() };
        let mut ui = Self {
            open: false,
            server: None,
            error: None,
            sent: settings.clone(),
            saved: settings.clone(),
            settings,
            persist: start,
            tab: 0,
            session_start: SystemTime::now(),
            was_live: false,
            published: false,
            last_spin: None,
            theme: Default::default(),
        };
        if start {
            ui.restart();
            if let Some(e) = &ui.error {
                log::warn!("Overlays: {e}");
            }
        }
        ui
    }

    /// Début du bilan : le lancement, puis chaque début de direct.
    pub fn session_start(&self) -> SystemTime {
        self.session_start
    }

    /// Lance (ou relance) le serveur sur le port choisi.
    pub fn restart(&mut self) {
        self.server = None;
        match Server::start(self.settings.port, self.settings.clone()) {
            Ok(s) => {
                self.server = Some(s);
                self.error = None;
                self.sent = self.settings.clone();
                self.published = false;
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Réglages changés : donnés aux pages ouvertes, puis enregistrés.
    fn commit(&mut self) {
        if self.settings != self.sent {
            self.sent = self.settings.clone();
            if let Some(s) = &self.server {
                s.set_settings(self.settings.clone());
            }
        }
        if self.persist && self.settings != self.saved {
            if let Err(e) = self.settings.save() {
                // Pas de nouvel essai à chaque image.
                log::warn!("alertes.json: {e}");
            }
            self.saved = self.settings.clone();
        }
    }

    /// Lance la roue : tirage, puis la page tourne jusqu'à lui.
    fn spin(&mut self) {
        let entries: Vec<String> =
            self.settings.widgets.wheel.iter().map(|e| e.trim().to_owned()).filter(|e| !e.is_empty()).collect();
        let Some((index, jitter)) = widgets::spin(&entries) else { return };
        log::info!("Wheel: '{}'", entries[index]);
        if let Some(s) = &self.server {
            s.send(&json!({"type": "roue", "index": index, "jitter": jitter, "entries": entries}));
        }
        self.last_spin = Some(entries[index].clone());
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

/// Champ numérique avec un nom accessible.
fn number<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    v: &mut N,
    range: std::ops::RangeInclusive<N>,
    suffix: &str,
    name: &str,
) {
    let r = ui.add(egui::DragValue::new(v).range(range).suffix(suffix));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name));
}

/// Champ de texte avec un nom accessible.
fn text(ui: &mut egui::Ui, v: &mut String, width: f32, name: &str) {
    let r = ui.add(egui::TextEdit::singleline(v).desired_width(width));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
}

fn button(ui: &mut egui::Ui, label: String, name: &str) -> bool {
    let b = ui.button(label);
    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    b.clicked()
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([12.0, 6.0]).show(ui, add);
}

/// Ce que la fenêtre demande, fait après son dessin.
#[derive(Default)]
struct Asks {
    add: Option<usize>,
    retry: bool,
    copy: Option<String>,
    test: Option<&'static str>,
    spin: bool,
    restart_credits: bool,
    theme: Option<usize>,
}

impl App {
    /// Chaque image : le chat part vers les overlays (alertes, chat à
    /// l'écran, mur d'emotes, objectif, compteur, listes).
    pub(crate) fn alerts_tick(&mut self) {
        let live = self.streaming_active();
        let fresh = self.chat.take_fresh();
        let ui = &mut self.alerts_ui;
        let mut lists = !ui.published;
        if live && !ui.was_live {
            ui.session_start = SystemTime::now();
            lists = true;
        }
        ui.was_live = live;
        let now = std::time::Instant::now();
        let info = crate::bot::Live {
            uptime: live.then(|| ui.session_start.elapsed().map_or(0, |d| d.as_secs())),
            viewers: self.chat.viewers(),
        };
        let mut replies = Vec::new();
        if !ui.published {
            // Serveur (re)lancé : il n'a plus la musique en cours.
            self.music.sent = None;
        }
        for f in fresh {
            match f {
                Fresh::Event(e) => {
                    if let Some(s) = &ui.server {
                        s.event(&e);
                    }
                    widgets::goal_add(&mut ui.settings.widgets, &e.kind);
                    lists = true;
                }
                Fresh::Message { msg, parts } => {
                    if widgets::counter_command(&ui.settings.widgets, &msg) {
                        ui.settings.widgets.counter_value += 1;
                    }
                    if let Some(s) = &ui.server {
                        s.send(&widgets::chat_json(&msg, &parts));
                    }
                    replies.extend(self.bot.message(&msg, info, now));
                }
                Fresh::Deleted { user_id, message_id } => {
                    if let Some(s) = &ui.server {
                        s.send(&json!({"type": "suppr", "id": message_id, "user_id": user_id}));
                    }
                }
                Fresh::Cleared { channel } => {
                    if let Some(s) = &ui.server {
                        s.send(&json!({"type": "vide", "channel": channel}));
                    }
                }
            }
        }
        if lists && let Some(s) = &ui.server {
            s.publish("evenements", widgets::event_list(self.chat.events(), 20));
            s.publish("credits", widgets::credits(self.chat.events(), ui.session_start));
            ui.published = true;
        }
        ui.commit();
        self.bot_tick(replies, info, now);
    }

    /// Source Navigateur d'une page des overlays dans la scène affichée.
    pub(crate) fn add_overlay_source(&mut self, page: usize) {
        let p = &PAGES[page];
        let Some(url) = self.alerts_ui.server.as_ref().map(|s| s.url(p.path)) else { return };
        let scene = self.scene.clone();
        let Some(doc) = self.doc.as_mut() else { return };
        let Some((uuid, _)) = doc.add_new_source(&scene, "browser_source", p.source, true) else { return };
        let name = doc.coll.sources().into_iter().find(|s| s.uuid == uuid).map(|s| s.name).unwrap_or_default();
        doc.edit_source(&format!("Ajouter '{name}'"), &uuid, |s| {
            s.settings.set_bool("is_local_file", false);
            s.settings.set_string("url", &url);
            s.settings.set_int("width", p.size.0);
            s.settings.set_int("height", p.size.1);
            s.settings.set_bool("reroute_audio", true);
        });
        log::info!("User added overlay '{name}' ({}) to scene '{scene}'", p.path);
        self.refresh();
        self.selected = Some(uuid);
    }

    pub(crate) fn alerts_window(&mut self, ctx: &egui::Context) {
        if !self.alerts_ui.open {
            return;
        }
        let mut open = true;
        let mut s = self.alerts_ui.settings.clone();
        let mut tab = self.alerts_ui.tab;
        let base = self.alerts_ui.server.as_ref().map(|v| v.url(""));
        let listeners = self.alerts_ui.server.as_ref().map_or(0, Server::listeners);
        let error = self.alerts_ui.error.clone();
        let scene = self.scene.clone();
        let editable = self.can_edit();
        let live = self.streaming_active();
        let last_spin = self.alerts_ui.last_spin.clone();
        let mut asks = Asks::default();
        let mut theme = std::mem::take(&mut self.alerts_ui.theme);
        crate::fenetre::Window::new("Alertes et widgets")
            .open(&mut open)
            .collapsible(false)
            .default_width(660.0)
            .default_height(660.0)
            .show(ctx, |ui| {
                match (&base, &error) {
                    (Some(_), _) => {
                        let pages = match listeners {
                            0 => "aucune page ouverte".to_owned(),
                            1 => "1 page ouverte".to_owned(),
                            n => format!("{n} pages ouvertes"),
                        };
                        ui.label(
                            RichText::new(format!("{}  Serveur des overlays actif · {pages}", icon::BROADCAST))
                                .small()
                                .color(ICON()),
                        );
                    }
                    (None, Some(e)) => {
                        ui.label(RichText::new(format!("{}  Serveur arrêté : {e}", icon::WARNING)).color(WARNING()));
                    }
                    _ => {}
                }
                ui.horizontal(|ui| {
                    ui.label("Port");
                    number(ui, &mut s.port, 1024..=65535, "", "Port des overlays");
                    if ui.button("Relancer le serveur").clicked() {
                        asks.retry = true;
                    }
                    ui.separator();
                    ui.label("Texte");
                    number(ui, &mut s.font_size, 12..=160, " px", "Taille du texte");
                    for (label, value) in [("Couleur du texte", &mut s.text_color), ("Mise en valeur", &mut s.accent)] {
                        let mut c = hex_to_color(value);
                        if ui.color_edit_button_srgba(&mut c).on_hover_text(label).changed() {
                            *value = color_to_hex(c);
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (i, p) in PAGES.iter().enumerate() {
                        let r = ui.selectable_label(tab == i, p.title);
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Tab, true, tab == i, format!("Onglet {}", p.title))
                        });
                        if r.clicked() {
                            tab = i;
                        }
                    }
                    let i = PAGES.len();
                    let r = ui.selectable_label(tab == i, "Thèmes");
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, tab == i, "Onglet Thèmes"));
                    if r.clicked() {
                        tab = i;
                    }
                });
                ui.separator();
                if tab >= PAGES.len() {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        asks.theme = crate::overlay_themes::themes_tab(ui, &mut theme, base.is_some(), editable);
                    });
                    return;
                }
                let page = &PAGES[tab];
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new(page.help).small().color(ICON()));
                    ui.add_space(6.0);
                    if let Some(b) = &base {
                        let url = format!("{b}{}", page.path);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon::GLOBE).color(ICON()));
                            ui.label(RichText::new(&url).color(TITLE()));
                            let name = format!("Copier l'adresse {}", page.title);
                            if button(ui, format!("{}  Copier", icon::COPY), &name) {
                                asks.copy = Some(url.clone());
                            }
                        });
                    }
                    let b = ui.add_enabled(
                        editable && base.is_some(),
                        egui::Button::new(format!("{}  Ajouter « {} » à « {scene} »", icon::PLUS, page.source)),
                    );
                    b.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            b.enabled(),
                            format!("Ajouter à la scène : {}", page.title),
                        )
                    });
                    if b.clicked() {
                        asks.add = Some(tab);
                    }
                    ui.add_space(10.0);
                    page_options(ui, page.path, &mut s, &mut asks, live, last_spin.as_deref(), base.is_some());
                });
            });
        if let Some(u) = asks.copy {
            ctx.copy_text(u);
        }
        let ui = &mut self.alerts_ui;
        ui.theme = theme;
        ui.tab = tab;
        ui.settings = s;
        if asks.restart_credits {
            ui.session_start = SystemTime::now();
            ui.published = false;
        }
        if asks.retry {
            ui.restart();
        }
        if asks.spin {
            ui.spin();
        }
        ui.commit();
        if let Some(k) = asks.test
            && let Some(v) = &ui.server
            && !v.alert(k, &overlay::sample(k), "Message d'essai")
        {
            self.notify("Cette alerte est coupée : cochez « Afficher cette alerte » pour l'essayer.");
        }
        if let Some(p) = asks.add {
            self.add_overlay_source(p);
        }
        if let Some(t) = asks.theme {
            let n = self.apply_theme(t).len();
            if n > 0 {
                let name = crate::overlay_themes::THEMES[t].name;
                self.notify(format!("Thème {name} : {n} scènes ajoutées à la collection."));
            }
        }
        if !open {
            self.alerts_ui.open = false;
        }
    }
}

/// Les réglages propres à une page.
fn page_options(
    ui: &mut egui::Ui,
    path: &str,
    s: &mut Settings,
    asks: &mut Asks,
    live: bool,
    last_spin: Option<&str>,
    running: bool,
) {
    let w = &mut s.widgets;
    match path {
        "alertes" => alerts_tab(ui, s, asks),
        "chat" => grid(ui, "w-chat", |ui| {
            ui.label("Taille du texte");
            number(ui, &mut w.chat_font, 10..=96, " px", "Taille du texte du chat");
            ui.end_row();
            ui.label("Messages affichés");
            number(ui, &mut w.chat_max, 1..=100, "", "Messages affichés");
            ui.end_row();
            ui.label("Disparition");
            ui.horizontal(|ui| {
                number(ui, &mut w.chat_fade, 0..=600, " s", "Disparition des messages");
                ui.label(RichText::new("0 : les messages restent").small().color(ICON()));
            });
            ui.end_row();
        }),
        "evenements" => grid(ui, "w-ev", |ui| {
            ui.label("Événements affichés");
            number(ui, &mut w.events_max, 1..=20, "", "Événements affichés");
            ui.end_row();
        }),
        "objectif" => grid(ui, "w-goal", |ui| {
            ui.label("Titre");
            text(ui, &mut w.goal_title, 360.0, "Titre de l'objectif");
            ui.end_row();
            ui.label("Compte");
            egui::ComboBox::from_id_salt("goal-kind").width(260.0).selected_text(w.goal_kind.label()).show_ui(
                ui,
                |ui| {
                    for k in GoalKind::ALL {
                        ui.selectable_value(&mut w.goal_kind, k, k.label());
                    }
                },
            );
            ui.end_row();
            ui.label("But");
            number(ui, &mut w.goal_target, 1..=10_000_000, "", "But de l'objectif");
            ui.end_row();
            ui.label("Atteint");
            ui.horizontal(|ui| {
                number(ui, &mut w.goal_current, 0..=10_000_000, "", "Objectif atteint");
                if button(ui, "Remettre à zéro".into(), "Remettre l'objectif à zéro") {
                    w.goal_current = 0;
                    w.goal_cents = 0;
                }
            });
            ui.end_row();
        }),
        "compteur" => grid(ui, "w-count", |ui| {
            ui.label("Titre");
            text(ui, &mut w.counter_title, 300.0, "Titre du compteur");
            ui.end_row();
            ui.label("Valeur");
            ui.horizontal(|ui| {
                number(ui, &mut w.counter_value, -1_000_000..=1_000_000, "", "Valeur du compteur");
                if button(ui, icon::MINUS.into(), "Compteur moins un") {
                    w.counter_value -= 1;
                }
                if button(ui, icon::PLUS.into(), "Compteur plus un") {
                    w.counter_value += 1;
                }
                if button(ui, "Zéro".into(), "Compteur à zéro") {
                    w.counter_value = 0;
                }
            });
            ui.end_row();
            ui.label("Commande du chat");
            ui.horizontal(|ui| {
                text(ui, &mut w.counter_command, 140.0, "Commande du compteur");
                ui.label(
                    RichText::new("ajoute 1 quand le streamer ou un modérateur la tape ; vide : aucune")
                        .small()
                        .color(ICON()),
                );
            });
            ui.end_row();
        }),
        "credits" => {
            grid(ui, "w-credits", |ui| {
                ui.label("Titre");
                text(ui, &mut w.credits_title, 360.0, "Titre du générique");
                ui.end_row();
                ui.label("Vitesse");
                number(ui, &mut w.credits_speed, 10..=600, " px/s", "Vitesse du générique");
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(if live {
                    "Le générique compte les événements depuis le début du direct."
                } else {
                    "Le générique compte les événements depuis le lancement du logiciel, puis depuis le début de \
                     chaque direct."
                })
                .small()
                .color(ICON()),
            );
            if button(ui, "Repartir de maintenant".into(), "Repartir de maintenant") {
                asks.restart_credits = true;
            }
        }
        "roue" => {
            ui.label("Cases (une par ligne)");
            let mut lines = w.wheel.join("\n");
            let r = ui.add(egui::TextEdit::multiline(&mut lines).desired_rows(6).desired_width(360.0));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Cases de la roue"));
            if r.changed() {
                w.wheel = lines.split('\n').map(str::to_owned).collect();
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let filled = w.wheel.iter().any(|e| !e.trim().is_empty());
                let b = ui.add_enabled(
                    filled && running,
                    egui::Button::new(format!("{}  Lancer la roue", icon::SPINNER_GAP)),
                );
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, b.enabled(), "Lancer la roue"));
                asks.spin = b.clicked();
                if let Some(r) = last_spin {
                    ui.label(RichText::new(format!("Dernier tirage : {r}")).color(TITLE()));
                }
            });
        }
        "emotes" => grid(ui, "w-emotes", |ui| {
            ui.label("Taille");
            number(ui, &mut w.emote_size, 16..=512, " px", "Taille des emotes");
            ui.end_row();
            ui.label("Emotes par message");
            number(ui, &mut w.emote_max, 1..=50, "", "Emotes par message");
            ui.end_row();
            ui.label("Durée de la montée");
            ui.add(egui::Slider::new(&mut w.emote_duration, 1.0..=20.0).suffix(" s"));
            ui.end_row();
        }),
        _ => {}
    }
}

/// Onglet de la boîte d'alertes : une section par sorte.
fn alerts_tab(ui: &mut egui::Ui, s: &mut Settings, asks: &mut Asks) {
    grid(ui, "alertes-bits", |ui| {
        ui.label("Bits minimum");
        number(ui, &mut s.min_bits, 1..=1_000_000, "", "Bits minimum");
        ui.end_row();
        ui.label("Pièces minimum (cadeaux TikTok)");
        number(ui, &mut s.min_coins, 1..=1_000_000, "", "Pièces minimum");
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
                grid(ui, &format!("alerte-grille-{key}"), |ui| {
                    ui.label("Message");
                    text(ui, &mut a.message, 420.0, &format!("Message {title}"));
                    ui.end_row();
                    for (label, path, image) in [("Image", &mut a.image, true), ("Son", &mut a.sound, false)] {
                        ui.label(label);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(file_label(path)).color(PARAGRAPH()));
                            if ui.button("Choisir…").clicked() {
                                let d = rfd::FileDialog::new().set_title(format!("{label} : {title}"));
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
                });
                if button(ui, format!("{}  Tester", icon::PLAY), &format!("Tester {title}")) {
                    asks.test = Some(key);
                }
            });
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(
            "Dans les messages : {nom}, {mois}, {nombre}, {destinataire}, {spectateurs}, {montant}, {niveau}, \
             {cadeau}, {pieces}.",
        )
        .small()
        .color(ICON()),
    );
}
