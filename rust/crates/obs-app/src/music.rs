//! Demandes de musique (« media request » de StreamElements et de
//! Streamlabs) : le chat tape `!sr` suivi d'une adresse YouTube, la vidéo
//! rejoint la file, et la page « Musique » des overlays la joue avec le
//! lecteur officiel de YouTube.
//!
//! Le titre vient de l'adresse publique oEmbed de YouTube, qui dit aussi si
//! la vidéo peut être lue hors de son site. La page dit au logiciel où elle
//! en est (lecture, fin, refus) par [`crate::overlay::Server::reports`].

use crate::bot::Who;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_chat::Platform;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub command: String,
    pub who: Who,
    /// Durée la plus longue acceptée, en minutes (0 : sans limite).
    pub max_minutes: u32,
    /// Demandes en attente par personne.
    pub per_user: u32,
    /// Demandes en attente en tout.
    pub max_queue: u32,
    pub volume: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            command: "!sr".into(),
            who: Who::Everyone,
            max_minutes: 8,
            per_user: 2,
            max_queue: 30,
            volume: 40,
        }
    }
}

/// D'où vient une demande, pour y répondre.
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub platform: Platform,
    pub channel: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: u64,
    pub video: String,
    pub title: String,
    pub user: String,
    /// `None` : ajoutée par le streamer dans la fenêtre.
    pub from: Option<Origin>,
    /// Durée en secondes, connue à la lecture.
    pub secs: u64,
}

/// Identifiant de la vidéo d'une adresse YouTube.
pub fn video_id(s: &str) -> Option<String> {
    let s = s.split_whitespace().find(|w| w.contains("youtu"))?;
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let id = match host.as_str() {
        "youtu.be" | "www.youtu.be" => path,
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => {
            match ["shorts/", "live/", "embed/"].iter().find_map(|p| path.strip_prefix(p)) {
                Some(r) => r,
                None => path.strip_prefix("watch?")?.split('&').find_map(|kv| kv.strip_prefix("v="))?,
            }
        }
        _ => return None,
    };
    let id: String = id.chars().take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c)).collect();
    (id.len() == 11).then_some(id)
}

/// Titre d'une vidéo ; l'erreur dit pourquoi elle est refusée.
fn title_of(video: &str) -> Result<String, &'static str> {
    let a: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent("obs-rs-studio")
        .build()
        .into();
    let url = format!("https://www.youtube.com/oembed?format=json&url=https://www.youtube.com/watch?v={video}");
    let mut r = a.get(url).call().map_err(|_| "YouTube ne répond pas")?;
    match r.status().as_u16() {
        200 => {
            let body = r.body_mut().read_to_string().map_err(|_| "YouTube ne répond pas")?;
            let v: Value = serde_json::from_str(&body).map_err(|_| "YouTube ne répond pas")?;
            Ok(v["title"].as_str().unwrap_or("Sans titre").to_owned())
        }
        401 | 403 => Err("cette vidéo ne peut pas être lue hors de YouTube"),
        400 | 404 => Err("cette vidéo n'existe pas"),
        _ => Err("YouTube ne répond pas"),
    }
}

type Found = (Request, Result<String, &'static str>);

/// Ce que le lecteur a à dire dans le chat.
pub type Answer = (Option<Origin>, String);

pub struct Player {
    pub current: Option<Request>,
    pub queue: VecDeque<Request>,
    pub paused: bool,
    next_id: u64,
    /// Demandes dont le titre est attendu.
    waiting: Vec<(u64, String)>,
    tx: Sender<Found>,
    rx: Receiver<Found>,
    add_edit: String,
    pub error: Option<String>,
    /// La source Navigateur est demandée.
    pub add_source: bool,
    /// Dernier état donné aux pages.
    pub sent: Option<Value>,
}

impl Default for Player {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            current: None,
            queue: VecDeque::new(),
            paused: false,
            next_id: 1,
            waiting: Vec::new(),
            tx,
            rx,
            add_edit: String::new(),
            error: None,
            add_source: false,
            sent: None,
        }
    }
}

impl Player {
    /// Demande d'une musique. `Err` : pourquoi elle est refusée tout de
    /// suite ; sinon la réponse vient par [`Player::poll`].
    pub fn request(&mut self, s: &Settings, query: &str, user: &str, from: Option<Origin>) -> Result<(), String> {
        let req = self.check(s, query, user, from)?;
        self.waiting.push((req.id, req.user.clone()));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let t = title_of(&req.video);
            let _ = tx.send((req, t));
        });
        Ok(())
    }

    fn check(&mut self, s: &Settings, query: &str, user: &str, from: Option<Origin>) -> Result<Request, String> {
        let video = video_id(query).ok_or("il faut l'adresse d'une vidéo YouTube")?;
        if from.is_some() {
            let mine =
                self.queue.iter().map(|r| &r.user).chain(self.waiting.iter().map(|w| &w.1)).filter(|u| *u == user);
            if mine.count() >= s.per_user.max(1) as usize {
                return Err(format!("{user} a déjà {} demande(s) en attente", s.per_user.max(1)));
            }
            if self.queue.len() + self.waiting.len() >= s.max_queue as usize {
                return Err("la file est pleine".into());
            }
        }
        if self.queue.iter().chain(&self.current).any(|r| r.video == video) {
            return Err("cette vidéo est déjà dans la file".into());
        }
        let id = self.next_id;
        self.next_id += 1;
        Ok(Request { id, video, title: String::new(), user: user.to_owned(), from, secs: 0 })
    }

    /// Titres arrivés : les demandes rejoignent la file.
    pub fn poll(&mut self) -> Vec<Answer> {
        let found: Vec<Found> = self.rx.try_iter().collect();
        found.into_iter().filter_map(|(r, t)| self.found(r, t)).collect()
    }

    fn found(&mut self, mut r: Request, title: Result<String, &'static str>) -> Option<Answer> {
        self.waiting.retain(|w| w.0 != r.id);
        let from = r.from.clone();
        match title {
            Ok(t) => {
                let text = format!("{t} : ajoutée à la file");
                r.title = t;
                self.queue.push_back(r);
                if self.current.is_none() {
                    self.skip();
                }
                from.map(|f| (Some(f), text))
            }
            Err(e) => {
                if from.is_none() {
                    self.error = Some(e.to_owned());
                }
                from.map(|f| (Some(f), e.to_owned()))
            }
        }
    }

    /// Passe à la suivante.
    pub fn skip(&mut self) {
        self.current = self.queue.pop_front();
        self.paused = false;
    }

    /// Ce que la page a dit (`12/fini`, `12/joue/215`).
    pub fn report(&mut self, text: &str) -> Option<Answer> {
        let mut it = text.split('/');
        let id: u64 = it.next()?.parse().ok()?;
        let what = it.next()?;
        let cur = self.current.as_mut().filter(|c| c.id == id)?;
        let from = cur.from.clone();
        let title = cur.title.clone();
        match what {
            "joue" => {
                cur.secs = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                None
            }
            "fini" => {
                self.skip();
                None
            }
            "long" => {
                self.skip();
                from.map(|f| (Some(f), format!("{title} : trop longue, passée")))
            }
            "erreur" => {
                self.skip();
                let text = format!("{title} : YouTube refuse de la lire ici, passée");
                if from.is_none() {
                    self.error = Some(text.clone());
                }
                from.map(|f| (Some(f), text))
            }
            _ => None,
        }
    }

    /// État donné à la page.
    pub fn state(&self, s: &Settings) -> Value {
        match &self.current {
            Some(c) => json!({
                "id": c.id, "video": c.video, "title": c.title, "user": c.user,
                "paused": self.paused, "volume": s.volume.min(100),
                // Ce que le streamer ajoute lui-même n'a pas de limite.
                "max": if c.from.is_some() { s.max_minutes * 60 } else { 0 },
            }),
            None => Value::Null,
        }
    }

    /// Onglet « Musique » de la fenêtre du bot.
    pub fn tab(&mut self, ui: &mut egui::Ui, s: &mut Settings, url: Option<&str>) {
        ui.checkbox(&mut s.enabled, "Demandes de musique du chat");
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("La musique est jouée par la page « Musique » des overlays : ajoutez-la à une scène.")
                    .small()
                    .color(ICON()),
            );
            let b = ui.add_enabled(url.is_some(), egui::Button::new(format!("{}  Ajouter la source", icon::PLUS)));
            if b.clicked() {
                self.add_source = true;
            }
        });
        ui.add_space(6.0);
        egui::Grid::new("musique").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Commande");
            crate::bot::field(ui, &mut s.command, 100.0, "!sr", "Commande de musique");
            ui.label("Pour");
            egui::ComboBox::from_id_salt("musique-qui").selected_text(s.who.label()).show_ui(ui, |ui| {
                for w in Who::ALL {
                    ui.selectable_value(&mut s.who, w, w.label());
                }
            });
            ui.end_row();
            ui.label("Durée au plus");
            ui.add(egui::DragValue::new(&mut s.max_minutes).range(0..=600).suffix(" min"))
                .on_hover_text("0 : sans limite");
            ui.label("Par personne");
            ui.add(egui::DragValue::new(&mut s.per_user).range(1..=20).suffix(" en attente"));
            ui.end_row();
            ui.label("Volume");
            ui.add(egui::Slider::new(&mut s.volume, 0..=100).suffix(" %"));
            ui.label("File");
            ui.add(egui::DragValue::new(&mut s.max_queue).range(1..=200).suffix(" au plus"));
            ui.end_row();
        });
        ui.add_space(8.0);
        egui::Frame::new().fill(SECTION()).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| match &self.current {
                Some(c) => {
                    let glyph = if self.paused { icon::PLAY } else { icon::PAUSE };
                    let tip = if self.paused { "Reprendre" } else { "Mettre en pause" };
                    if crate::widgets::icon_button(ui, glyph, TITLE(), tip).clicked() {
                        self.paused = !self.paused;
                    }
                    let (title, by) = (c.title.clone(), detail(c));
                    if crate::widgets::icon_button(ui, icon::SKIP_FORWARD, TITLE(), "Passer").clicked() {
                        self.skip();
                    }
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new(title).color(TITLE())).truncate());
                        ui.label(RichText::new(by).small().color(ICON()));
                    });
                }
                None => {
                    ui.label(RichText::new(icon::MUSIC_NOTES).color(ICON()));
                    ui.label(RichText::new("Rien en cours").color(ICON()));
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let r = crate::bot::field(ui, &mut self.add_edit, 360.0, "https://youtu.be/…", "Adresse YouTube à ajouter");
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let b = ui.add_enabled(!self.add_edit.trim().is_empty(), egui::Button::new("Ajouter à la file"));
            if b.clicked() || (enter && !self.add_edit.trim().is_empty()) {
                let q = std::mem::take(&mut self.add_edit);
                self.error = self.request(s, &q, "Vous", None).err();
            }
        });
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).small().color(WARNING()));
        }
        if !self.waiting.is_empty() {
            ui.label(RichText::new("Recherche du titre…").small().color(ICON()));
        }
        let mut remove = None;
        let mut first = None;
        for (i, r) in self.queue.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}.", i + 1)).color(ICON()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::widgets::icon_button(ui, icon::TRASH, ICON(), "Retirer de la file").clicked() {
                        remove = Some(i);
                    }
                    if i > 0 && crate::widgets::icon_button(ui, icon::ARROW_LINE_UP, ICON(), "Jouer ensuite").clicked()
                    {
                        first = Some(i);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&r.title).color(TITLE())).truncate())
                            .on_hover_text(detail(r));
                    });
                });
            });
        }
        if let Some(i) = remove {
            self.queue.remove(i);
        }
        if let Some(r) = first.and_then(|i| self.queue.remove(i)) {
            self.queue.push_front(r);
        }
        if !self.queue.is_empty() && ui.button("Vider la file").clicked() {
            self.queue.clear();
        }
    }
}

fn detail(r: &Request) -> String {
    match r.secs {
        0 => format!("demandée par {}", r.user),
        s => format!("{}:{:02} · demandée par {}", s / 60, s % 60, r.user),
    }
}

/// Page « Musique » : style, corps, script.
pub const PAGE: (&str, &str, &str) = (
    r#"
#tout { position: absolute; inset: 0; display: none; flex-direction: column; gap: 10px; }
#tout.vu { display: flex; animation: entree .4s ease-out; }
#cadre { flex: 1; min-height: 200px; border-radius: 10px; overflow: hidden; background: #000; }
#cadre iframe { width: 100%; height: 100%; border: 0; }
#titre { font-weight: 800; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
#par { font-weight: 600; font-size: .75em; color: var(--accent); }
"#,
    r#"<div id="tout"><div id="cadre"><div id="lecteur"></div></div>
<div class="ombre"><div id="titre"></div><div id="par"></div></div></div>"#,
    r#"
const tout = document.getElementById('tout'), titre = document.getElementById('titre');
const par = document.getElementById('par');
let lecteur = null, pret = false, joue = null, voulu = null;
function dire(quoi) { if (joue) fetch('/musique/' + joue + '/' + quoi).catch(() => {}); }
function appliquer() {
  tout.classList.toggle('vu', !!voulu);
  if (voulu) { titre.textContent = voulu.title; par.textContent = 'demandée par ' + voulu.user; }
  if (!pret) {
    if (voulu && !window.YT) {
      const s = document.createElement('script');
      s.src = 'https://www.youtube.com/iframe_api';
      s.onerror = () => { window.YT = undefined; s.remove(); setTimeout(appliquer, 5000); };
      document.head.appendChild(s);
    }
    return;
  }
  if (!voulu) { if (joue) { joue = null; lecteur.stopVideo(); } return; }
  lecteur.setVolume(voulu.volume);
  if (joue !== voulu.id) { joue = voulu.id; lecteur.loadVideoById(voulu.video); return; }
  const st = lecteur.getPlayerState();
  if (voulu.paused && st === 1) lecteur.pauseVideo();
  else if (!voulu.paused && st === 2) lecteur.playVideo();
}
function duree(essais) {
  const d = Math.round(lecteur.getDuration() || 0);
  if (!d && essais > 0) { setTimeout(() => duree(essais - 1), 1000); return; }
  if (voulu && voulu.max && (!d || d > voulu.max)) dire('long');
  else dire('joue/' + d);
}
window.onYouTubeIframeAPIReady = () => {
  lecteur = new YT.Player('lecteur', {
    width: '100%', height: '100%',
    playerVars: { autoplay: 1, controls: 0, disablekb: 1, rel: 0, playsinline: 1, origin: location.origin },
    events: {
      onReady: () => { pret = true; appliquer(); },
      onStateChange: e => {
        if (e.data === 0) dire('fini');
        else if (e.data === 1) { if (voulu && voulu.paused) lecteur.pauseVideo(); duree(3); }
      },
      onError: () => dire('erreur'),
    },
  });
};
onReglages(r => { document.body.style.fontSize = Math.round(r.font_size * 0.6) + 'px'; });
onEtat('musique', v => { voulu = v; appliquer(); });
ecouter();
"#,
);

#[cfg(test)]
mod tests {
    use super::*;

    fn from() -> Option<Origin> {
        Some(Origin { platform: Platform::Twitch, channel: "moi".into() })
    }

    #[test]
    fn adresses() {
        let id = Some("4t4AQ15yj1M".to_owned());
        for s in [
            "https://www.youtube.com/watch?v=4t4AQ15yj1M",
            "https://www.youtube.com/watch?list=x&v=4t4AQ15yj1M&t=3",
            "regarde https://youtu.be/4t4AQ15yj1M?si=abc",
            "youtube.com/shorts/4t4AQ15yj1M",
            "https://music.youtube.com/watch?v=4t4AQ15yj1M",
        ] {
            assert_eq!(video_id(s), id, "{s}");
        }
        for s in ["", "4t4AQ15yj1M", "https://youtube.com.evil.fr/watch?v=4t4AQ15yj1M", "https://youtu.be/court"] {
            assert_eq!(video_id(s), None, "{s}");
        }
    }

    #[test]
    fn file_d_attente() {
        let s = Settings { per_user: 1, max_queue: 2, ..Default::default() };
        let mut p = Player::default();
        let url = |c: char| format!("https://youtu.be/{}", c.to_string().repeat(11));
        let a = p.check(&s, &url('a'), "Léa", from()).unwrap();
        assert_eq!(p.found(a, Ok("Chanson A".into())).unwrap().1, "Chanson A : ajoutée à la file");
        assert_eq!(p.current.as_ref().unwrap().title, "Chanson A", "la première joue tout de suite");
        let b = p.check(&s, &url('b'), "Léa", from()).unwrap();
        p.found(b, Ok("Chanson B".into()));
        assert!(p.check(&s, &url('c'), "Léa", from()).unwrap_err().contains("déjà 1"));
        assert!(p.check(&s, &url('b'), "Max", from()).unwrap_err().contains("déjà dans la file"));
        let c = p.check(&s, &url('c'), "Max", from()).unwrap();
        p.found(c, Ok("Chanson C".into()));
        assert_eq!(p.check(&s, &url('d'), "Zoé", from()).unwrap_err(), "la file est pleine");
        // Le streamer, lui, n'a pas de limite.
        let d = p.check(&s, &url('d'), "Vous", None).unwrap();
        assert!(p.found(d, Err("cette vidéo n'existe pas")).is_none());
        assert_eq!(p.error.as_deref(), Some("cette vidéo n'existe pas"));
        // La page : durée, puis fin ; une annonce en retard ne passe rien.
        let id = p.current.as_ref().unwrap().id;
        assert!(p.report(&format!("{id}/joue/215")).is_none());
        assert_eq!(p.current.as_ref().unwrap().secs, 215);
        assert_eq!(p.state(&s)["max"], 480);
        p.report(&format!("{id}/fini"));
        assert_eq!(p.current.as_ref().unwrap().title, "Chanson B");
        p.report(&format!("{id}/fini"));
        assert_eq!(p.current.as_ref().unwrap().title, "Chanson B");
        let id = p.current.as_ref().unwrap().id;
        assert!(p.report(&format!("{id}/long")).unwrap().1.contains("trop longue"));
        p.skip();
        assert_eq!(p.state(&s), Value::Null);
    }
}
