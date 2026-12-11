//! Collab Cam, comme celui de Streamlabs : des invités à distance, chacun
//! avec son lien. L'invité ouvre le lien dans son navigateur (ordinateur ou
//! téléphone), choisit sa caméra et son micro, et arrive dans les scènes
//! comme une source Navigateur qui montre sa vidéo et passe son son par le
//! mélangeur. La vidéo va en direct de navigateur à navigateur (WebRTC)
//! par VDO.Ninja, logiciel libre qu'on peut aussi héberger soi-même : le
//! serveur est réglable. Chaque invité a son identifiant et son mot de
//! passe tirés au hasard ; « Nouveau lien » coupe l'ancien et met à jour
//! ses sources. Les invités sont gardés dans `%APPDATA%\obs-rs-studio\collab.json`.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};

pub const DEFAULT_SERVER: &str = "https://vdo.ninja/";
pub const MAX_GUESTS: usize = 10;
/// Taille de la source d'un invité (720p, celle que VDO.Ninja envoie).
const SIZE: (i64, i64) = (1280, 720);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Guest {
    pub name: String,
    pub id: String,
    pub password: String,
}

/// Lettres et chiffres tirés au hasard.
fn token(n: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut out = String::with_capacity(n);
    while out.len() < n {
        let Ok(mut r) = getrandom::u64() else { break };
        for _ in 0..8 {
            if out.len() == n {
                break;
            }
            out.push(ALPHABET[(r % ALPHABET.len() as u64) as usize] as char);
            r /= ALPHABET.len() as u64;
        }
    }
    out
}

/// Adresse de base du serveur, sans barre finale.
fn base(server: &str) -> String {
    let s = server.trim().trim_end_matches('/');
    if s.is_empty() { DEFAULT_SERVER.trim_end_matches('/').to_owned() } else { s.to_owned() }
}

impl Guest {
    pub fn new(name: &str) -> Self {
        Self { name: name.trim().to_owned(), id: token(12), password: token(12) }
    }

    /// Lien envoyé à l'invité : il choisit sa caméra et son micro, puis
    /// envoie.
    pub fn invite(&self, server: &str) -> String {
        format!(
            "{}/?push={}&password={}&label={}&webcam",
            base(server),
            self.id,
            self.password,
            crate::overlay_themes::encode(&self.name)
        )
    }

    /// Page de la source : la vidéo de l'invité seule, sans habillage.
    pub fn view(&self, server: &str) -> String {
        format!("{}/?view={}&password={}&cleanoutput", base(server), self.id, self.password)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Collab {
    pub server: String,
    pub guests: Vec<Guest>,
}

impl Default for Collab {
    fn default() -> Self {
        Self { server: DEFAULT_SERVER.into(), guests: Vec::new() }
    }
}

impl Collab {
    fn path() -> Option<std::path::PathBuf> {
        Some(crate::journal::data_dir()?.join("collab.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self) -> std::io::Result<()> {
        let p = Self::path().ok_or_else(|| std::io::Error::other("dossier de données introuvable"))?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, p)
    }
}

pub(crate) struct CollabUi {
    pub open: bool,
    pub settings: Collab,
    saved: Collab,
    /// Gardé dans `collab.json` (jamais dans les essais).
    persist: bool,
    pub new_name: String,
    /// Invité dont le lien vient d'être copié.
    copied: Option<String>,
}

impl CollabUi {
    pub fn new(persist: bool) -> Self {
        let settings = if persist { Collab::load() } else { Collab::default() };
        Self { open: false, saved: settings.clone(), settings, persist, new_name: String::new(), copied: None }
    }

    fn save_if_changed(&mut self) {
        if self.persist && self.settings != self.saved {
            if let Err(e) = self.settings.save() {
                log::warn!("collab.json: {e}");
            }
            self.saved = self.settings.clone();
        }
    }
}

enum Ask {
    Invite,
    Copy(usize),
    Add(usize),
    Renew(usize),
    Remove(usize),
}

impl App {
    /// Sources Navigateur qui montrent cette page.
    fn sources_showing(&self, url: &str) -> Vec<String> {
        let Some(doc) = self.doc.as_ref() else { return Vec::new() };
        doc.coll
            .sources()
            .into_iter()
            .filter(|s| s.id == "browser_source" && s.settings.get_string("url") == url)
            .map(|s| s.uuid)
            .collect()
    }

    /// Source Navigateur de l'invité dans la scène affichée.
    fn add_guest_source(&mut self, i: usize) {
        let Some(g) = self.collab.settings.guests.get(i).cloned() else { return };
        let url = g.view(&self.collab.settings.server);
        let scene = self.scene.clone();
        let Some(doc) = self.doc.as_mut() else { return };
        let Some((uuid, _)) = doc.add_new_source(&scene, "browser_source", &format!("Invité : {}", g.name), true)
        else {
            return;
        };
        let name = doc.coll.sources().into_iter().find(|s| s.uuid == uuid).map(|s| s.name).unwrap_or_default();
        doc.edit_source(&format!("Ajouter '{name}'"), &uuid, |s| {
            s.settings.set_bool("is_local_file", false);
            s.settings.set_string("url", &url);
            s.settings.set_int("width", SIZE.0);
            s.settings.set_int("height", SIZE.1);
            s.settings.set_bool("reroute_audio", true);
        });
        log::info!("User added guest '{}' to scene '{scene}'", g.name);
        self.refresh();
        self.selected = Some(uuid);
    }

    /// Nouveau lien : l'ancien ne mène plus à rien, ses sources suivent.
    fn renew_guest(&mut self, i: usize) {
        let server = self.collab.settings.server.clone();
        let Some(g) = self.collab.settings.guests.get_mut(i) else { return };
        let old = g.view(&server);
        let fresh = Guest::new(&g.name);
        (g.id, g.password) = (fresh.id, fresh.password);
        let url = g.view(&server);
        let name = g.name.clone();
        let uuids = self.sources_showing(&old);
        if let Some(doc) = self.doc.as_mut()
            && !uuids.is_empty()
        {
            doc.batch(&format!("Nouveau lien de {name}"), |doc| {
                for u in &uuids {
                    doc.edit_source_quiet(u, |s| s.settings.set_string("url", &url));
                }
            });
            self.refresh();
        }
        log::info!("Guest '{name}' got a new link ({} source(s) updated)", uuids.len());
    }

    /// Serveur changé : les sources des invités suivent.
    fn move_guests(&mut self, from: &str) {
        let to = self.collab.settings.server.clone();
        let mut changes = Vec::new();
        for g in &self.collab.settings.guests {
            let url = g.view(&to);
            for u in self.sources_showing(&g.view(from)) {
                changes.push((u, url.clone()));
            }
        }
        if changes.is_empty() {
            return;
        }
        if let Some(doc) = self.doc.as_mut() {
            doc.batch("Changer le serveur des invités", |doc| {
                for (u, url) in &changes {
                    doc.edit_source_quiet(u, |s| s.settings.set_string("url", url));
                }
            });
        }
        self.refresh();
    }

    pub(crate) fn collab_window(&mut self, ctx: &egui::Context) {
        if !self.collab.open {
            return;
        }
        let mut open = true;
        let mut ask = None;
        let server_before = self.collab.settings.server.clone();
        let editable = self.can_edit();
        let scene = self.scene.clone();
        let counts: Vec<usize> = self
            .collab
            .settings
            .guests
            .iter()
            .map(|g| self.sources_showing(&g.view(&self.collab.settings.server)).len())
            .collect();
        let c = &mut self.collab;
        crate::fenetre::Window::new("Collab Cam").open(&mut open).default_width(620.0).collapsible(false).show(
            ctx,
            |ui| {
                ui.label(
                    RichText::new(
                        "Invitez jusqu'à 10 personnes. Chacune ouvre son lien dans son navigateur, sur ordinateur ou \
                     téléphone, choisit sa caméra et son micro, et arrive dans vos scènes comme une source : sa \
                     vidéo, et son son dans le mélangeur. La vidéo passe en direct de navigateur à navigateur \
                     (WebRTC), par le service libre VDO.Ninja.",
                    )
                    .color(PARAGRAPH()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("Serveur");
                    ui.add(egui::TextEdit::singleline(&mut c.settings.server).desired_width(320.0))
                        .on_hover_text("VDO.Ninja, ou votre propre serveur VDO.Ninja");
                    if c.settings.server != DEFAULT_SERVER && ui.button("Par défaut").clicked() {
                        c.settings.server = DEFAULT_SERVER.into();
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let full = c.settings.guests.len() >= MAX_GUESTS;
                    let r = ui.add_enabled(
                        !full,
                        egui::TextEdit::singleline(&mut c.new_name).hint_text("Nom de l'invité").desired_width(240.0),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let ok = !full && !c.new_name.trim().is_empty();
                    let b = ui.add_enabled(ok, egui::Button::new(format!("{}  Inviter", icon::USER_PLUS)));
                    if ok && (b.clicked() || enter) {
                        ask = Some(Ask::Invite);
                    }
                    if full {
                        ui.label(RichText::new("10 invités au plus").color(ICON()));
                    }
                });
                ui.add_space(6.0);
                if c.settings.guests.is_empty() {
                    ui.label(RichText::new("Aucun invité pour l'instant.").color(ICON()));
                }
                for (i, g) in c.settings.guests.iter().enumerate() {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon::VIDEO_CAMERA).color(ICON()));
                            ui.label(RichText::new(&g.name).strong().color(TITLE()));
                            let n = counts.get(i).copied().unwrap_or(0);
                            let text = match n {
                                0 => "Dans aucune source".to_owned(),
                                1 => "Dans 1 source".to_owned(),
                                n => format!("Dans {n} sources"),
                            };
                            ui.label(RichText::new(text).small().color(ICON()));
                        });
                        let mut link = g.invite(&c.settings.server);
                        ui.add(
                            egui::TextEdit::singleline(&mut link)
                                .desired_width(f32::INFINITY)
                                .font(egui::TextStyle::Monospace)
                                .interactive(true),
                        )
                        .on_hover_text("Lien à envoyer à l'invité");
                        ui.horizontal(|ui| {
                            let copied = c.copied.as_deref() == Some(g.id.as_str());
                            let label = if copied {
                                format!("{}  Copié", icon::CHECK)
                            } else {
                                format!("{}  Copier le lien", icon::COPY)
                            };
                            let r = ui.button(label);
                            let r = r.on_hover_text("Copier le lien d'invitation");
                            let a11y = format!("Copier le lien de {}", g.name);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &a11y));
                            if r.clicked() {
                                ask = Some(Ask::Copy(i));
                            }
                            let r = ui.add_enabled(
                                editable,
                                egui::Button::new(format!("{}  Ajouter à la scène", icon::PLUS)),
                            );
                            let r = r.on_hover_text(format!("Ajouter une source à « {scene} »"));
                            let a11y = format!("Ajouter {} à la scène", g.name);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, editable, &a11y));
                            if r.clicked() {
                                ask = Some(Ask::Add(i));
                            }
                            let r = ui.button(format!("{}  Nouveau lien", icon::ARROWS_CLOCKWISE));
                            let r = r.on_hover_text("L'ancien lien ne marche plus ; les sources de l'invité suivent");
                            let a11y = format!("Nouveau lien pour {}", g.name);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &a11y));
                            if r.clicked() {
                                ask = Some(Ask::Renew(i));
                            }
                            let r = ui.button(format!("{}  Retirer", icon::X));
                            let r = r.on_hover_text("Retire l'invité de la liste (ses sources restent)");
                            let a11y = format!("Retirer {}", g.name);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &a11y));
                            if r.clicked() {
                                ask = Some(Ask::Remove(i));
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            },
        );
        if !open {
            self.collab.open = false;
        }
        if self.collab.settings.server != server_before {
            self.move_guests(&server_before);
        }
        match ask {
            Some(Ask::Invite) => {
                let g = Guest::new(&self.collab.new_name);
                log::info!("Guest '{}' invited", g.name);
                self.collab.settings.guests.push(g);
                self.collab.new_name.clear();
            }
            Some(Ask::Copy(i)) => {
                if let Some(g) = self.collab.settings.guests.get(i) {
                    ctx.copy_text(g.invite(&self.collab.settings.server));
                    self.collab.copied = Some(g.id.clone());
                }
            }
            Some(Ask::Add(i)) => self.add_guest_source(i),
            Some(Ask::Renew(i)) => self.renew_guest(i),
            Some(Ask::Remove(i)) if i < self.collab.settings.guests.len() => {
                let g = self.collab.settings.guests.remove(i);
                log::info!("Guest '{}' removed", g.name);
            }
            Some(Ask::Remove(_)) | None => {}
        }
        self.collab.save_if_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liens_des_invites() {
        let g = Guest::new("  Léa B ");
        assert_eq!(g.name, "Léa B");
        assert_eq!((g.id.len(), g.password.len()), (12, 12));
        assert!(g.id.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(g.id, Guest::new("Léa B").id, "identifiants tirés au hasard");
        assert_eq!(
            g.invite("https://vdo.ninja/"),
            format!("https://vdo.ninja/?push={}&password={}&label=L%C3%A9a%20B&webcam", g.id, g.password)
        );
        assert_eq!(
            g.view("https://moi.exemple/vdo"),
            format!("https://moi.exemple/vdo/?view={}&password={}&cleanoutput", g.id, g.password)
        );
        assert_eq!(g.view("  "), format!("https://vdo.ninja/?view={}&password={}&cleanoutput", g.id, g.password));
    }
}
