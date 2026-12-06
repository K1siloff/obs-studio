//! Fenêtre « Passer en direct », comme celle de Streamlabs Desktop : juste
//! avant le stream, les destinations du multistream à cocher (horizontales
//! et verticales), puis le titre et la catégorie de chaque chaîne liée au
//! compte du site, lus et changés par lui (`docs/compte-site.md`, partie
//! 3). Elle s'ouvre quand il y a des destinations ou un compte connecté,
//! et peut être coupée (case en bas, `ObsRsGoLiveWindow` de user.ini).

use crate::App;
use crate::account::{Api, Category, Channel, platform_glyph, platform_label};
use crate::multistream::{self, Destination};
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Clé de user.ini ([BasicWindow]) : montrer la fenêtre avant le direct.
const KEY: &str = "ObsRsGoLiveWindow";
/// Attente après la dernière frappe avant de chercher une catégorie.
const SEARCH_DELAY: Duration = Duration::from_millis(300);

/// Titre et catégorie d'une chaîne, tels qu'on les modifie.
struct Edit {
    platform: String,
    title: String,
    title0: String,
    category: Option<Category>,
    category0: Option<Category>,
    /// Texte du champ de catégorie.
    query: String,
    /// Dernière recherche envoyée.
    asked: String,
    typed: Instant,
    results: Vec<Category>,
}

impl Edit {
    fn of(c: Channel) -> Self {
        let query = c.category.as_ref().map(|k| k.name.clone()).unwrap_or_default();
        Self {
            platform: c.platform,
            title0: c.title.clone(),
            title: c.title,
            category0: c.category.clone(),
            category: c.category,
            asked: query.clone(),
            query,
            typed: Instant::now(),
            results: Vec::new(),
        }
    }

    fn changed(&self) -> bool {
        self.title != self.title0 || self.category != self.category0
    }
}

type Loaded = (Result<Vec<Channel>, String>, Api);
type Found = (usize, String, Result<Vec<Category>, String>, Api);
type Sent = (Vec<(String, Result<(), String>)>, Api);

pub(crate) struct GoLive {
    profile_dir: PathBuf,
    /// Service principal (Paramètres > Stream).
    main: String,
    dests: Vec<Destination>,
    dests0: Vec<Destination>,
    linked: bool,
    channels: Vec<Edit>,
    load: Option<Receiver<Loaded>>,
    error: Option<String>,
    search: Option<Receiver<Found>>,
    send: Option<Receiver<Sent>>,
    /// Échecs de la mise à jour, par plateforme.
    failures: Vec<(String, String)>,
    always: bool,
}

/// Nom du service principal d'après `service.json` du profil.
pub fn main_service(profile_dir: &Path) -> String {
    let v: serde_json::Value = std::fs::read_to_string(profile_dir.join("service.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let s = &v["settings"];
    match v["type"].as_str() {
        Some("rtmp_common") => s["service"].as_str().unwrap_or("Service").to_owned(),
        Some("whip_custom") => "WHIP".to_owned(),
        _ => match s["server"].as_str() {
            Some(u) if !u.is_empty() => format!("Personnalisé ({})", host_of(u)),
            _ => "Personnalisé".to_owned(),
        },
    }
}

/// Hôte d'une adresse, sans chemin (ni clé possible).
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?']).next().unwrap_or(rest)
}

impl App {
    /// La fenêtre est-elle voulue avant ce direct ?
    pub(crate) fn golive_wanted(&self) -> bool {
        let off = self
            .dir
            .as_ref()
            .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
            .is_some_and(|c| c.has_user_value("BasicWindow", KEY) && !c.get_bool("BasicWindow", KEY));
        if off {
            return false;
        }
        let dests = self.profile_ini().and_then(|i| i.parent().map(Path::to_path_buf)).map(|d| multistream::load(&d));
        dests.is_some_and(|d| !d.is_empty()) || self.account.profile().is_some()
    }

    pub(crate) fn open_golive(&mut self) {
        let Some(profile_dir) = self.profile_ini().and_then(|i| i.parent().map(Path::to_path_buf)) else { return };
        let dests = multistream::load(&profile_dir);
        let api = self.account.api();
        let load = api.map(|mut api| {
            let (tx, rx) = channel();
            let _ = std::thread::Builder::new().name("passer-en-direct".into()).spawn(move || {
                let r = api.channels();
                let _ = tx.send((r, api));
            });
            rx
        });
        self.golive = Some(GoLive {
            main: main_service(&profile_dir),
            profile_dir,
            dests0: dests.clone(),
            dests,
            linked: load.is_some(),
            channels: Vec::new(),
            load,
            error: None,
            search: None,
            send: None,
            failures: Vec::new(),
            always: true,
        });
    }

    /// Réponses des fils : chaînes lues, catégories trouvées, mises à jour.
    fn golive_poll(&mut self, ctx: &egui::Context) {
        let Some(g) = self.golive.as_mut() else { return };
        let mut adopt = Vec::new();
        if let Some((r, api)) = g.load.as_ref().and_then(|rx| rx.try_recv().ok()) {
            g.load = None;
            adopt.push(api);
            match r {
                Ok(list) => g.channels = list.into_iter().map(Edit::of).collect(),
                Err(e) => g.error = Some(e),
            }
        }
        if let Some((i, q, r, api)) = g.search.as_ref().and_then(|rx| rx.try_recv().ok()) {
            g.search = None;
            adopt.push(api);
            if let Some(e) = g.channels.get_mut(i)
                && e.query == q
            {
                e.results = r.unwrap_or_default();
            }
        }
        // Une recherche à la fois, après une pause dans la frappe.
        if g.search.is_none()
            && let Some(api) = self.account.api()
            && let Some((i, e)) = g.channels.iter().enumerate().find(|(_, e)| {
                e.query != e.asked
                    && e.typed.elapsed() >= SEARCH_DELAY
                    && e.category.as_ref().is_none_or(|c| c.name != e.query)
            })
        {
            let (platform, q) = (e.platform.clone(), e.query.clone());
            g.channels[i].asked = q.clone();
            if q.trim().is_empty() {
                g.channels[i].results.clear();
            } else {
                let (tx, rx) = channel();
                let mut api = api;
                let _ = std::thread::Builder::new().name("categories".into()).spawn(move || {
                    let r = api.categories(&platform, q.trim());
                    let _ = tx.send((i, q, r, api));
                });
                g.search = Some(rx);
            }
        }
        let mut go = false;
        if let Some((results, api)) = g.send.as_ref().and_then(|rx| rx.try_recv().ok()) {
            g.send = None;
            adopt.push(api);
            g.failures = results.into_iter().filter_map(|(p, r)| r.err().map(|e| (p, e))).collect();
            for e in &mut g.channels {
                if !g.failures.iter().any(|(p, _)| *p == e.platform) {
                    e.title0.clone_from(&e.title);
                    e.category0.clone_from(&e.category);
                }
            }
            go = g.failures.is_empty();
        }
        if g.load.is_some() || g.search.is_some() || g.send.is_some() || g.channels.iter().any(|e| e.query != e.asked) {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        for api in &adopt {
            self.account.adopt(api);
        }
        if go {
            log::info!("Go live: channel info updated");
            self.golive_start();
        }
    }

    /// Destinations gardées, puis le stream démarre.
    fn golive_start(&mut self) {
        let Some(g) = self.golive.take() else { return };
        if g.dests != g.dests0
            && let Err(e) = multistream::save(&g.profile_dir, &g.dests)
        {
            self.notify(format!("Destinations non enregistrées : {e}"));
        }
        if !g.always
            && let Some(dir) = self.dir.clone()
        {
            let r = obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Always).and_then(|mut c| {
                c.set_bool("BasicWindow", KEY, false);
                c.save_safe("tmp", None)
            });
            if let Err(e) = r {
                self.notify(format!("user.ini non écrit : {e:?}"));
            }
        }
        self.stream_steps(4);
    }

    pub(crate) fn golive_window(&mut self, ctx: &egui::Context) {
        self.golive_poll(ctx);
        let Some(g) = self.golive.as_mut() else { return };
        let mut cancel = false;
        let mut go = false;
        let mut account_page = false;
        let busy = g.send.is_some();
        // Ancrée en haut : la liste des catégories qui s'ouvre ne déplace pas
        // le reste.
        let id = egui::Id::unique("passer-en-direct");
        let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 90.0));
        egui::Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(RichText::new("Passer en direct").font(medium(18.0)).color(TITLE()));
            ui.add_space(10.0);
            ui.label(RichText::new("Destinations").font(medium(14.0)).color(TITLE()));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::BROADCAST).color(ICON()));
                ui.label(RichText::new(&g.main).color(PARAGRAPH()));
                ui.label(RichText::new("service principal").small().color(ICON()));
            });
            for d in &mut g.dests {
                let label = multistream::label(d);
                ui.horizontal(|ui| {
                    let r = ui.checkbox(&mut d.enabled, &label);
                    r.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::CheckBox,
                            true,
                            d.enabled,
                            format!("Diffuser sur {label}"),
                        )
                    });
                    if d.vertical {
                        ui.label(RichText::new(format!("{}  verticale", icon::DEVICE_MOBILE)).small().color(ICON()));
                    }
                });
            }
            ui.add_space(12.0);
            if !g.linked {
                ui.label(
                    RichText::new(
                        "Titre et catégorie : connectez le compte du site (page Compte) pour les changer d'ici, \
                         sur chaque chaîne liée.",
                    )
                    .small()
                    .color(ICON()),
                );
                if ui.button(format!("{}  Ouvrir la page Compte", icon::USER_CIRCLE)).clicked() {
                    account_page = true;
                }
            } else if g.load.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Lecture des infos des chaînes…").color(PARAGRAPH()));
                });
            } else if let Some(e) = &g.error {
                ui.label(RichText::new(format!("Infos des chaînes illisibles : {e}")).color(WARNING()));
            }
            for e in &mut g.channels {
                let name = platform_label(&e.platform).to_owned();
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("{}  {name}", platform_glyph(&e.platform))).font(medium(14.0)).color(TITLE()),
                );
                egui::Grid::new(("direct", e.platform.as_str())).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("Titre").color(PARAGRAPH()));
                    let t = ui.add(egui::TextEdit::singleline(&mut e.title).desired_width(440.0));
                    t.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("Titre {name}")));
                    ui.end_row();
                    ui.label(RichText::new("Catégorie").color(PARAGRAPH()));
                    let c = ui.add(
                        egui::TextEdit::singleline(&mut e.query)
                            .desired_width(440.0)
                            .hint_text("Chercher une catégorie"),
                    );
                    c.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("Catégorie {name}"))
                    });
                    if c.changed() {
                        e.typed = Instant::now();
                        if e.query.is_empty() {
                            e.category = None;
                        }
                    }
                    ui.end_row();
                });
                if !e.results.is_empty() && e.category.as_ref().is_none_or(|c| c.name != e.query) {
                    let mut pick = None;
                    egui::Frame::new().stroke(egui::Stroke::new(1.0, BORDER())).inner_margin(6).show(ui, |ui| {
                        for k in e.results.iter().take(8) {
                            if ui.selectable_label(false, &k.name).clicked() {
                                pick = Some(k.clone());
                            }
                        }
                    });
                    if let Some(k) = pick {
                        e.query.clone_from(&k.name);
                        e.asked.clone_from(&k.name);
                        e.category = Some(k);
                        e.results.clear();
                    }
                }
                if let Some((_, msg)) = g.failures.iter().find(|(p, _)| *p == e.platform) {
                    ui.label(RichText::new(format!("{}  {msg}", icon::WARNING)).color(WARNING()));
                }
            }
            ui.add_space(14.0);
            let r = ui.checkbox(&mut g.always, "Montrer cette fenêtre avant chaque direct");
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    true,
                    g.always,
                    "Montrer cette fenêtre avant chaque direct",
                )
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let text = if busy {
                    "Mise à jour des chaînes…"
                } else if g.failures.is_empty() {
                    "Passer en direct"
                } else {
                    "Passer en direct quand même"
                };
                let b = ui.add_enabled(!busy, egui::Button::new(RichText::new(text).color(TITLE())));
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !busy, text));
                go = b.clicked();
                if ui.button("Annuler").clicked() {
                    cancel = true;
                }
            });
        });
        if cancel {
            self.golive = None;
            return;
        }
        if account_page {
            self.golive = None;
            self.page = crate::Page::Account;
            return;
        }
        if !go {
            return;
        }
        let Some(g) = self.golive.as_mut() else { return };
        // Déjà essayé et refusé : on part sans réessayer.
        let changed: Vec<(String, String, Option<String>)> = if g.failures.is_empty() {
            g.channels
                .iter()
                .filter(|e| e.changed())
                .map(|e| (e.platform.clone(), e.title.clone(), e.category.as_ref().map(|c| c.id.clone())))
                .collect()
        } else {
            Vec::new()
        };
        match self.account.api().filter(|_| !changed.is_empty()) {
            Some(mut api) => {
                let (tx, rx) = channel();
                let _ = std::thread::Builder::new().name("passer-en-direct".into()).spawn(move || {
                    let r = changed
                        .into_iter()
                        .map(|(p, t, c)| {
                            let r = api.update(&p, &t, c.as_deref());
                            (p, r)
                        })
                        .collect();
                    let _ = tx.send((r, api));
                });
                g.failures.clear();
                g.send = Some(rx);
            }
            None => self.golive_start(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_principal() {
        let dir = std::env::temp_dir().join("obs-rs-golive");
        std::fs::create_dir_all(&dir).unwrap();
        let w = |j: &str| std::fs::write(dir.join("service.json"), j).unwrap();
        w(r#"{"type":"rtmp_common","settings":{"service":"Twitch","key":"secret"}}"#);
        assert_eq!(main_service(&dir), "Twitch");
        w(r#"{"type":"rtmp_custom","settings":{"server":"rtmp://127.0.0.1:1935/live/cle","key":"k"}}"#);
        assert_eq!(main_service(&dir), "Personnalisé (127.0.0.1:1935)");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
