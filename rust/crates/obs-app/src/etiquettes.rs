//! Étiquettes, comme les « Stream Labels » de Streamlabs : de petits
//! fichiers texte tenus à jour (dernier follow, meilleur don, spectateurs,
//! durée du direct…) qu'une source Texte lit et affiche dans la scène.
//!
//! Les fichiers sont dans `%APPDATA%\obs-rs-studio\etiquettes` et ne sont
//! écrits que si leur texte change.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_chat::{Event, EventKind};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

/// Fichier et nom de chaque étiquette.
pub const LABELS: [(&str, &str); 15] = [
    ("dernier_follow", "Dernier follow"),
    ("dernier_abonne", "Dernier abonné"),
    ("dernier_don", "Dernier don"),
    ("meilleur_don", "Meilleur don du direct"),
    ("derniers_bits", "Derniers bits"),
    ("dernier_cadeau", "Dernier cadeau TikTok"),
    ("dernier_raid", "Dernier raid"),
    ("follows_direct", "Follows du direct"),
    ("abonnes_direct", "Abonnés du direct"),
    ("bits_direct", "Bits du direct"),
    ("spectateurs", "Spectateurs"),
    ("follows_total", "Follows de la chaîne"),
    ("duree", "Durée du direct"),
    ("objectif", "Objectif"),
    ("compteur", "Compteur"),
];

/// Ce que dit chaque étiquette maintenant.
pub fn values<'a>(
    events: impl DoubleEndedIterator<Item = &'a Event> + Clone,
    since: SystemTime,
    live: Option<u64>,
    viewers: Option<u64>,
    followers: Option<u64>,
    w: &crate::overlay_widgets::Widgets,
) -> HashMap<&'static str, String> {
    let last = |f: &dyn Fn(&EventKind) -> Option<String>| {
        events.clone().rev().find_map(|e| f(&e.kind).map(|d| if d.is_empty() { e.user.clone() } else { d }))
    };
    let mut v = HashMap::new();
    let mut put = |k: &'static str, s: Option<String>| {
        v.insert(k, s.unwrap_or_default());
    };
    put("dernier_follow", last(&|k| matches!(k, EventKind::Follow).then(String::new)));
    put("dernier_abonne", last(&|k| matches!(k, EventKind::Sub { .. } | EventKind::Resub { .. }).then(String::new)));
    let user_and = |e: &Event, d: &str| format!("{} ({d})", e.user);
    let find =
        |f: &dyn Fn(&EventKind) -> Option<String>| events.clone().rev().find_map(|e| Some(user_and(e, &f(&e.kind)?)));
    put("dernier_don", find(&|k| if let EventKind::Tip { amount } = k { Some(amount.clone()) } else { None }));
    put("derniers_bits", find(&|k| if let EventKind::Bits { amount } = k { Some(amount.to_string()) } else { None }));
    put(
        "dernier_cadeau",
        find(&|k| {
            if let EventKind::Present { name, count, .. } = k { Some(format!("{count} × {name}")) } else { None }
        }),
    );
    put("dernier_raid", find(&|k| if let EventKind::Raid { viewers } = k { Some(viewers.to_string()) } else { None }));
    let session = || events.clone().filter(|e| e.time >= since);
    let best = session()
        .filter_map(|e| if let EventKind::Tip { amount } = &e.kind { Some((e, amount)) } else { None })
        .max_by_key(|(_, a)| obs_chat::socket::cents(a))
        .map(|(e, a)| user_and(e, a));
    put("meilleur_don", best);
    let t = crate::dashboard::tally(session(), since);
    put("follows_direct", Some(t.follows.to_string()));
    put("abonnes_direct", Some((t.subs + t.resubs + t.gifts).to_string()));
    put("bits_direct", Some(t.bits.to_string()));
    put("spectateurs", viewers.map(|n| n.to_string()));
    put("follows_total", followers.map(|n| n.to_string()));
    put("duree", live.map(|s| format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)));
    put("objectif", Some(format!("{} / {}{}", w.goal_current, w.goal_target, w.goal_kind.unit())));
    put("compteur", Some(w.counter_value.to_string()));
    v
}

pub fn dir() -> Option<PathBuf> {
    Some(crate::journal::data_dir()?.join("etiquettes"))
}

/// Les étiquettes écrites sur le disque.
#[derive(Default)]
pub struct Labels {
    /// Dossier des fichiers ; `None` : rien n'est écrit (essais).
    pub dir: Option<PathBuf>,
    written: HashMap<&'static str, String>,
    at: Option<Instant>,
    pub shown: HashMap<&'static str, String>,
}

impl Labels {
    pub fn new(persist: bool) -> Self {
        Self { dir: if persist { dir() } else { None }, ..Default::default() }
    }

    /// Chemin du fichier d'une étiquette.
    pub fn path(&self, key: &str) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("{key}.txt")))
    }
}

impl App {
    /// Toutes les secondes : les étiquettes changées sont réécrites.
    pub(crate) fn labels_tick(&mut self) {
        if self.labels.at.is_some_and(|t| t.elapsed().as_millis() < 1000) {
            return;
        }
        self.labels.at = Some(Instant::now());
        let since = self.alerts_ui.session_start();
        let live = self.stream_ui.stream.as_ref().map(|s| s.elapsed().as_secs());
        let events: Vec<&Event> = self.chat.events().collect();
        let v = values(
            events.iter().copied(),
            since,
            live,
            self.chat.viewers(),
            self.chat.followers(),
            &self.alerts_ui.settings.widgets,
        );
        let l = &mut self.labels;
        l.shown.clone_from(&v);
        if !self.alerts_ui.settings.labels {
            return;
        }
        let Some(dir) = l.dir.clone() else { return };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        for (k, text) in v {
            if l.written.get(k) == Some(&text) {
                continue;
            }
            match std::fs::write(dir.join(format!("{k}.txt")), &text) {
                Ok(()) => {
                    l.written.insert(k, text);
                }
                Err(e) => log::warn!("Étiquette {k} : {e}"),
            }
        }
    }

    /// Source Texte qui lit une étiquette, dans la scène affichée.
    pub(crate) fn add_label_source(&mut self, key: &str, title: &str) {
        let Some(file) = self.labels.path(key) else { return };
        self.alerts_ui.settings.labels = true;
        self.labels.written.clear();
        self.labels.at = None;
        self.labels_tick();
        let scene = self.scene.clone();
        let Some(doc) = self.doc.as_mut() else { return };
        let Some((uuid, _)) = doc.add_new_source(&scene, "text_gdiplus", title, true) else { return };
        let name = doc.coll.sources().into_iter().find(|s| s.uuid == uuid).map(|s| s.name).unwrap_or_default();
        let file = file.to_string_lossy().replace('\\', "/");
        doc.edit_source(&format!("Ajouter '{name}'"), &uuid, |s| {
            s.settings.set_bool("read_from_file", true);
            s.settings.set_string("file", &file);
        });
        log::info!("User added label '{key}' to scene '{scene}'");
        self.refresh();
        self.selected = Some(uuid);
    }
}

/// L'onglet « Étiquettes » de la fenêtre Alertes et widgets ; la clé et le
/// nom de l'étiquette à ajouter à la scène.
pub fn labels_tab(
    ui: &mut egui::Ui,
    on: &mut bool,
    shown: &HashMap<&'static str, String>,
    folder: Option<&std::path::Path>,
    editable: bool,
) -> Option<(&'static str, &'static str)> {
    ui.label(
        RichText::new(
            "Des fichiers texte tenus à jour, qu'une source Texte affiche : dernier follow, meilleur don, \
             spectateurs… Ajoutez-en une à la scène, puis réglez sa police dans ses propriétés.",
        )
        .small()
        .color(ICON()),
    );
    ui.add_space(6.0);
    ui.checkbox(on, "Écrire les étiquettes");
    if let Some(d) = folder {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::FOLDER_OPEN).color(ICON()));
            egui::translate::untranslated(|| ui.label(RichText::new(d.to_string_lossy()).small().color(PARAGRAPH())));
            if ui.button("Ouvrir le dossier").clicked() {
                let _ = std::fs::create_dir_all(d);
                let _ = std::process::Command::new("explorer").arg(d).spawn();
            }
        });
    }
    ui.add_space(6.0);
    let mut add = None;
    egui::Grid::new("etiquettes").num_columns(3).spacing([14.0, 6.0]).striped(true).show(ui, |ui| {
        for (key, title) in LABELS {
            ui.label(RichText::new(title).color(TITLE()));
            let v = shown.get(key).filter(|v| !v.is_empty()).map_or("—", String::as_str);
            egui::translate::untranslated(|| ui.label(RichText::new(v).color(PARAGRAPH())));
            let b = ui.add_enabled(editable, egui::Button::new(format!("{}  Ajouter à la scène", icon::PLUS)));
            b.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, b.enabled(), format!("Ajouter l'étiquette {title}"))
            });
            if b.clicked() {
                add = Some((key, title));
            }
            ui.end_row();
        }
    });
    add
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_chat::Platform;
    use std::time::Duration;

    #[test]
    fn valeurs() {
        let t0 = SystemTime::now();
        let ev = |user: &str, kind, t| Event {
            platform: Platform::Twitch,
            channel: "c".into(),
            user: user.into(),
            kind,
            message: String::new(),
            time: t,
        };
        let old = t0 - Duration::from_secs(600);
        let l = [
            ev("Ancien", EventKind::Tip { amount: "50 €".into() }, old),
            ev("Léa", EventKind::Follow, t0),
            ev("Max", EventKind::Tip { amount: "5,50 €".into() }, t0),
            ev("Zoé", EventKind::Tip { amount: "2 €".into() }, t0),
            ev("Bob", EventKind::Sub { tier: 1 }, t0),
            ev("Eve", EventKind::Bits { amount: 300 }, t0),
        ];
        let w = crate::overlay_widgets::Widgets { goal_current: 3, ..Default::default() };
        let v = values(l.iter(), t0, Some(3725), Some(42), None, &w);
        assert_eq!(v["dernier_follow"], "Léa");
        assert_eq!(v["dernier_abonne"], "Bob");
        assert_eq!(v["dernier_don"], "Zoé (2 €)");
        assert_eq!(v["meilleur_don"], "Max (5,50 €)", "seulement depuis le début du direct");
        assert_eq!(v["derniers_bits"], "Eve (300)");
        assert_eq!(v["dernier_raid"], "");
        assert_eq!((v["follows_direct"].as_str(), v["abonnes_direct"].as_str()), ("1", "1"));
        assert_eq!(v["spectateurs"], "42");
        assert_eq!(v["follows_total"], "");
        assert_eq!(v["duree"], "01:02:05");
        assert_eq!(v["objectif"], "3 / 10");
        assert_eq!(v.len(), LABELS.len());
    }
}
