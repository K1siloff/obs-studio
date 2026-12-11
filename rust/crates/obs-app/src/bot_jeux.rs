//! Jeux du bot avec le chat : sondage, concours (tirage au sort), citations
//! et file d'attente. Les votes et les inscriptions arrivent de toutes les
//! plateformes suivies, une voix par personne.
//!
//! Le sondage et le concours lancés ici comptent même si les commandes du
//! bot sont coupées ; citations et file d'attente sont des commandes.

use crate::bot::{Who, field, random};
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_chat::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Réglages gardés dans `bot.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub question: String,
    /// Réponses proposées.
    pub options: Vec<String>,
    /// Durée du sondage, en secondes (0 : jusqu'à ce qu'on l'arrête).
    pub poll_seconds: u32,
    pub keyword: String,
    pub prize: String,
    pub raffle_who: Who,
    pub quotes_on: bool,
    pub queue_on: bool,
    pub queue_max: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            question: String::new(),
            options: vec![String::new(); 2],
            poll_seconds: 60,
            keyword: "!participer".into(),
            prize: String::new(),
            raffle_who: Who::Everyone,
            quotes_on: false,
            queue_on: false,
            queue_max: 50,
        }
    }
}

/// Une phrase mémorable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub text: String,
    /// Jour où elle a été ajoutée (`2026-12-11`).
    #[serde(default)]
    pub day: String,
}

/// Sondage en cours ou terminé.
#[derive(Clone, Debug, PartialEq)]
pub struct Poll {
    pub question: String,
    pub options: Vec<String>,
    /// Voix de chaque personne ; voter encore la change.
    votes: HashMap<String, usize>,
    pub open: bool,
    ends: Option<Instant>,
}

impl Poll {
    /// Voix de chaque réponse.
    pub fn counts(&self) -> Vec<u32> {
        let mut n = vec![0; self.options.len()];
        for v in self.votes.values() {
            n[*v] += 1;
        }
        n
    }

    fn json(&self) -> Value {
        let options: Vec<Value> =
            self.options.iter().zip(self.counts()).map(|(t, n)| json!({"text": t, "votes": n})).collect();
        json!({"question": self.question, "options": options, "total": self.votes.len(), "open": self.open})
    }

    /// Ce que le bot annonce à la fin.
    pub fn result(&self) -> String {
        let n = self.counts();
        let best = n.iter().copied().max().unwrap_or(0);
        if best == 0 {
            return format!("{} : aucun vote", self.question);
        }
        let win: Vec<&str> =
            self.options.iter().zip(&n).filter(|(_, v)| **v == best).map(|(o, _)| o.as_str()).collect();
        format!("{} : {} ({best} voix sur {})", self.question, win.join(" et "), self.votes.len())
    }
}

/// Concours en cours ou tiré.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raffle {
    pub keyword: String,
    pub prize: String,
    pub open: bool,
    /// Clé et nom de chaque inscrit.
    pub entries: Vec<(String, String)>,
    /// Clé et nom du gagnant.
    pub winner: Option<(String, String)>,
    /// Numéro du tirage : la page ne rejoue pas le même.
    pub draw: u64,
}

impl Raffle {
    fn json(&self) -> Value {
        // Quelques noms suffisent à l'animation du tirage.
        let names: Vec<&str> = match self.winner {
            Some(_) => self.entries.iter().take(60).map(|(_, n)| n.as_str()).collect(),
            None => Vec::new(),
        };
        json!({
            "keyword": self.keyword, "prize": self.prize, "open": self.open, "entries": self.entries.len(),
            "names": names, "winner": self.winner.as_ref().map(|(_, n)| n), "draw": self.draw,
        })
    }
}

/// L'état des jeux.
#[derive(Default)]
pub struct Games {
    pub poll: Option<Poll>,
    pub raffle: Option<Raffle>,
    pub quotes: Vec<Quote>,
    pub quotes_dirty: bool,
    pub queue: Vec<(String, String)>,
    pub queue_open: bool,
    quote_edit: String,
    /// Ce que le bot doit annoncer partout.
    pub say: Vec<String>,
    /// Dernier état donné aux pages.
    sent: Option<(Value, Value)>,
}

fn key(m: &Message) -> String {
    let who = if m.user_id.is_empty() { &m.user } else { &m.user_id };
    format!("{}:{who}", crate::chat_actions::key(m.platform))
}

/// Réponses remplies (dix au plus).
fn filled(options: &[String]) -> Vec<String> {
    options.iter().map(|o| o.trim().to_owned()).filter(|o| !o.is_empty()).take(10).collect()
}

impl Games {
    /// Lance un sondage ; faux sans question ni deux réponses.
    pub fn start_poll(&mut self, question: &str, options: &[String], seconds: u32, now: Instant) -> bool {
        let (question, options) = (question.trim().to_owned(), filled(options));
        if question.is_empty() || options.len() < 2 {
            return false;
        }
        let list: Vec<String> = options.iter().enumerate().map(|(i, o)| format!("{} {o}", i + 1)).collect();
        self.say.push(format!("Sondage : {question} — tapez {}", list.join(" / ")));
        let ends = (seconds > 0).then(|| now + Duration::from_secs(u64::from(seconds)));
        self.poll = Some(Poll { question, options, votes: HashMap::new(), open: true, ends });
        true
    }

    pub fn end_poll(&mut self) {
        if let Some(p) = self.poll.as_mut().filter(|p| p.open) {
            p.open = false;
            self.say.push(p.result());
        }
    }

    pub fn start_raffle(&mut self, keyword: &str, prize: &str) -> bool {
        let keyword = keyword.trim().to_owned();
        if keyword.is_empty() || keyword.contains(char::is_whitespace) {
            return false;
        }
        let prize = prize.trim().to_owned();
        let what = if prize.is_empty() { "Concours".to_owned() } else { format!("Concours : {prize}") };
        self.say.push(format!("{what} — tapez {keyword} pour participer"));
        let draw = self.raffle.as_ref().map_or(0, |r| r.draw);
        self.raffle = Some(Raffle { keyword, prize, open: true, draw, ..Default::default() });
        true
    }

    /// Tire un gagnant parmi les inscrits ; un nouveau tirage retire le
    /// précédent.
    pub fn draw(&mut self) -> Option<String> {
        let r = self.raffle.as_mut()?;
        r.open = false;
        if let Some((old, _)) = r.winner.take() {
            r.entries.retain(|(k, _)| *k != old);
        }
        if r.entries.is_empty() {
            return None;
        }
        let one = r.entries[random(r.entries.len() as u64) as usize].clone();
        let name = one.1.clone();
        r.winner = Some(one);
        r.draw += 1;
        self.say.push(format!("Le gagnant est {name} !"));
        Some(name)
    }

    /// Vote ou inscription ; à faire pour chaque message du chat.
    pub fn listen(&mut self, m: &Message, text: &str, who: Who) {
        let mut words = text.split_whitespace();
        let first = words.next().unwrap_or("");
        if let Some(p) = self.poll.as_mut().filter(|p| p.open) {
            let n = match (first.eq_ignore_ascii_case("!vote"), words.next()) {
                (true, Some(n)) => n.parse::<usize>().ok(),
                (false, None) => first.parse::<usize>().ok(),
                _ => None,
            };
            if let Some(n) = n.filter(|n| (1..=p.options.len()).contains(n)) {
                p.votes.insert(key(m), n - 1);
            }
        }
        if let Some(r) = self.raffle.as_mut().filter(|r| r.open)
            && first.eq_ignore_ascii_case(&r.keyword)
            && who.allows(m)
        {
            let k = key(m);
            if !r.entries.iter().any(|(e, _)| *e == k) {
                r.entries.push((k, m.user.clone()));
            }
        }
    }

    /// Fin d'un sondage chronométré.
    pub fn tick(&mut self, now: Instant) {
        if self.poll.as_ref().is_some_and(|p| p.open && p.ends.is_some_and(|e| now >= e)) {
            self.end_poll();
        }
    }

    /// Ce qui a changé pour les pages (`sondage`, `concours`) ; `again` :
    /// tout redonner (serveur relancé).
    pub fn publish(&mut self, again: bool) -> Vec<(&'static str, Value)> {
        let now = (
            self.poll.as_ref().map_or(Value::Null, Poll::json),
            self.raffle.as_ref().map_or(Value::Null, Raffle::json),
        );
        let old = self.sent.replace(now.clone()).filter(|_| !again);
        let mut out = Vec::new();
        if old.as_ref().is_none_or(|o| o.0 != now.0) {
            out.push(("sondage", now.0));
        }
        if old.as_ref().is_none_or(|o| o.1 != now.1) {
            out.push(("concours", now.1));
        }
        out
    }

    /// Commande d'un jeu ; la réponse du bot (vide : rien à dire), `None`
    /// si ce n'en est pas une.
    pub fn command(&mut self, s: &Settings, name: &str, args: &[&str], m: &Message, now: Instant) -> Option<String> {
        let moderator = Who::Mods.allows(m);
        Some(match name {
            "!sondage" if moderator => {
                if args == ["fin"] {
                    self.end_poll();
                    return Some(String::new());
                }
                let line = args.join(" ");
                let mut parts = line.split('|').map(|p| p.trim().to_owned());
                let q = parts.next().unwrap_or_default();
                let options: Vec<String> = parts.collect();
                if self.start_poll(&q, &options, s.poll_seconds, now) {
                    String::new()
                } else {
                    "!sondage question | réponse 1 | réponse 2 (« !sondage fin » l'arrête)".into()
                }
            }
            "!tirage" if moderator && self.raffle.is_some() => match self.draw() {
                Some(_) => String::new(),
                None => "Personne ne participe.".into(),
            },
            "!citation" if s.quotes_on => self.quote(args, moderator),
            "!file" | "!rejoindre" | "!quitter" | "!suivant" if s.queue_on => {
                self.queue_command(s, name, args, m, moderator)
            }
            _ => return None,
        })
    }

    fn quote(&mut self, args: &[&str], moderator: bool) -> String {
        let show = |i: usize, q: &Quote| {
            let day = if q.day.is_empty() { String::new() } else { format!(" ({})", q.day) };
            format!("#{} « {} »{day}", i + 1, q.text)
        };
        let number = |n: &str| n.trim_start_matches('#').parse::<usize>().ok();
        match args {
            ["ajouter", rest @ ..] if moderator && !rest.is_empty() => {
                self.add_quote(&rest.join(" "));
                format!("Citation #{} ajoutée", self.quotes.len())
            }
            ["supprimer", n] if moderator => match number(n) {
                Some(n) if (1..=self.quotes.len()).contains(&n) => {
                    self.quotes.remove(n - 1);
                    self.quotes_dirty = true;
                    format!("Citation #{n} supprimée")
                }
                _ => "Cette citation n'existe pas".into(),
            },
            _ if self.quotes.is_empty() => "Aucune citation pour l'instant".into(),
            [n] if number(n).is_some() => {
                let i = number(n).and_then(|n| n.checked_sub(1));
                match i.and_then(|i| Some((i, self.quotes.get(i)?))) {
                    Some((i, q)) => show(i, q),
                    None => "Cette citation n'existe pas".into(),
                }
            }
            _ => {
                let i = random(self.quotes.len() as u64) as usize;
                show(i, &self.quotes[i])
            }
        }
    }

    pub fn add_quote(&mut self, text: &str) {
        let text = text.trim().trim_matches(|c| matches!(c, '"' | '«' | '»')).trim().to_owned();
        if !text.is_empty() {
            self.quotes.push(Quote { text, day: chrono::Local::now().format("%Y-%m-%d").to_string() });
            self.quotes_dirty = true;
        }
    }

    fn queue_command(&mut self, s: &Settings, name: &str, args: &[&str], m: &Message, moderator: bool) -> String {
        let at = self.queue.iter().position(|(k, _)| *k == key(m));
        match (name, args) {
            ("!rejoindre", _) => match at {
                Some(i) => format!("{} : déjà dans la file, place {}", m.user, i + 1),
                None if !self.queue_open => "La file d'attente est fermée".into(),
                None if self.queue.len() >= s.queue_max as usize => "La file d'attente est pleine".into(),
                None => {
                    self.queue.push((key(m), m.user.clone()));
                    format!("{} : place {}", m.user, self.queue.len())
                }
            },
            ("!quitter", _) => match at {
                Some(i) => {
                    self.queue.remove(i);
                    format!("{} quitte la file", m.user)
                }
                None => String::new(),
            },
            ("!suivant", _) if moderator => self.next_in_queue(),
            ("!suivant", _) => String::new(),
            ("!file", ["ouvrir"]) if moderator => {
                self.queue_open = true;
                "File d'attente ouverte : tapez !rejoindre".into()
            }
            ("!file", ["fermer"]) if moderator => {
                self.queue_open = false;
                "File d'attente fermée".into()
            }
            ("!file", ["vider"]) if moderator => {
                self.queue.clear();
                "File d'attente vidée".into()
            }
            _ if self.queue.is_empty() => "La file d'attente est vide".into(),
            _ => {
                let l: Vec<String> =
                    self.queue.iter().take(8).enumerate().map(|(i, (_, n))| format!("{}. {n}", i + 1)).collect();
                let more = self.queue.len().saturating_sub(8);
                let tail = if more > 0 { format!("  +{more}") } else { String::new() };
                format!("{}{tail}", l.join("  "))
            }
        }
    }

    /// Le prochain sort de la file.
    pub fn next_in_queue(&mut self) -> String {
        if self.queue.is_empty() {
            return "La file d'attente est vide".into();
        }
        format!("Au tour de {} !", self.queue.remove(0).1)
    }

    /// Commandes annoncées par `!commandes`.
    pub fn names(s: &Settings) -> Vec<String> {
        let mut l = Vec::new();
        if s.quotes_on {
            l.push("!citation".into());
        }
        if s.queue_on {
            l.extend(["!file".into(), "!rejoindre".into(), "!quitter".into()]);
        }
        l
    }

    // ------------------------------------------------------- fenêtre

    pub fn poll_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let now = Instant::now();
        hint(
            ui,
            "Tout le chat vote en tapant le numéro de la réponse, sur Twitch, YouTube, TikTok ou Kick. Montrez-le à \
             l'écran avec le widget « Sondage ».",
        );
        egui::Grid::new("sondage").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Question");
            field(ui, &mut s.question, 420.0, "Quel jeu ce soir ?", "Question du sondage");
            ui.end_row();
            let mut remove = None;
            let n = s.options.len();
            for (i, o) in s.options.iter_mut().enumerate() {
                ui.label(format!("Réponse {}", i + 1));
                ui.horizontal(|ui| {
                    field(ui, o, 380.0, "", &format!("Réponse {} du sondage", i + 1));
                    if n > 2 && crate::widgets::icon_button(ui, icon::X, ICON(), "Retirer la réponse").clicked() {
                        remove = Some(i);
                    }
                });
                ui.end_row();
            }
            if let Some(i) = remove {
                s.options.remove(i);
            }
            ui.label("");
            let add = egui::Button::new(format!("{}  Ajouter une réponse", icon::PLUS));
            if ui.add_enabled(s.options.len() < 10, add).clicked() {
                s.options.push(String::new());
            }
            ui.end_row();
            ui.label("Durée");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut s.poll_seconds).range(0..=3600).suffix(" s"));
                ui.label(RichText::new("0 : jusqu'à ce que vous l'arrêtiez").small().color(ICON()));
            });
            ui.end_row();
        });
        ui.add_space(6.0);
        let ready = !s.question.trim().is_empty() && filled(&s.options).len() >= 2;
        let open = self.poll.as_ref().is_some_and(|p| p.open);
        ui.horizontal(|ui| {
            if ui.add_enabled(ready, egui::Button::new(format!("{}  Lancer le sondage", icon::PLAY))).clicked() {
                self.start_poll(&s.question, &s.options, s.poll_seconds, now);
            }
            if ui.add_enabled(open, egui::Button::new(format!("{}  Terminer le sondage", icon::STOP))).clicked() {
                self.end_poll();
            }
            if ui.add_enabled(self.poll.is_some(), egui::Button::new("Retirer de l'écran")).clicked() {
                self.poll = None;
            }
        });
        let Some(p) = &self.poll else { return };
        ui.add_space(10.0);
        let total = p.votes.len();
        let left = p.ends.filter(|_| p.open).map(|e| e.saturating_duration_since(now).as_secs());
        let state = match (p.open, left) {
            (true, Some(n)) => format!("{total} votes · encore {n} s"),
            (true, None) => format!("{total} votes · en cours"),
            _ => format!("{total} votes · terminé"),
        };
        egui::translate::untranslated(|| {
            ui.label(RichText::new(&p.question).font(medium(15.0)).color(TITLE()));
        });
        ui.label(RichText::new(state).small().color(ICON()));
        for (o, n) in p.options.iter().zip(p.counts()) {
            let part = if total > 0 { n as f32 / total as f32 } else { 0.0 };
            let w = ui.available_width().min(520.0);
            let (r, _) = ui.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 5.0, BUTTON());
            let fill = egui::Rect::from_min_size(r.min, egui::vec2(r.width() * part, r.height()));
            ui.painter().rect_filled(fill, 5.0, PRIMARY().gamma_multiply(0.8));
            let font = egui::FontId::proportional(13.0);
            let (a, b) = (r.left_center() + egui::vec2(10.0, 0.0), r.right_center() - egui::vec2(10.0, 0.0));
            ui.painter().text(a, egui::Align2::LEFT_CENTER, o, font.clone(), TITLE());
            let t = format!("{n} · {:.0} %", part * 100.0);
            ui.painter().text(b, egui::Align2::RIGHT_CENTER, t, font, TITLE());
            ui.add_space(4.0);
        }
        if p.open {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }

    pub fn raffle_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        hint(
            ui,
            "Chacun tape le mot une fois pour participer ; le gagnant est tiré au hasard parmi les inscrits. \
             Montrez-le à l'écran avec le widget « Concours ».",
        );
        egui::Grid::new("concours").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Lot");
            field(ui, &mut s.prize, 320.0, "Une clé du jeu", "Lot du concours");
            ui.end_row();
            ui.label("Mot à taper");
            field(ui, &mut s.keyword, 160.0, "!participer", "Mot du concours");
            ui.end_row();
            ui.label("Qui participe");
            let combo = egui::ComboBox::from_id_salt("concours-qui").width(160.0);
            combo.selected_text(s.raffle_who.label()).show_ui(ui, |ui| {
                for w in [Who::Everyone, Who::Subs, Who::Mods] {
                    ui.selectable_value(&mut s.raffle_who, w, w.label());
                }
            });
            ui.end_row();
        });
        ui.add_space(6.0);
        let n = self.raffle.as_ref().map_or(0, |r| r.entries.len());
        let drawn = self.raffle.as_ref().is_some_and(|r| r.winner.is_some());
        ui.horizontal(|ui| {
            if ui.button(format!("{}  Ouvrir les inscriptions", icon::PLAY)).clicked() {
                self.start_raffle(&s.keyword, &s.prize);
            }
            let label = if drawn { "Tirer un autre gagnant" } else { "Tirer un gagnant" };
            let b = egui::Button::new(format!("{}  {}", icon::CONFETTI, crate::langue::tr(label)));
            if ui.add_enabled(n > 0, b).clicked() {
                self.draw();
            }
            if ui.add_enabled(self.raffle.is_some(), egui::Button::new("Retirer de l'écran")).clicked() {
                self.raffle = None;
            }
        });
        let Some(r) = &self.raffle else { return };
        ui.add_space(10.0);
        if let Some((_, w)) = &r.winner {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::TROPHY).size(20.0).color(ACCENT()));
                egui::translate::untranslated(|| ui.label(RichText::new(w).font(medium(18.0)).color(TITLE())));
            });
        }
        let state = if r.open {
            format!("{n} participants · inscriptions ouvertes")
        } else {
            format!("{n} participants · inscriptions fermées")
        };
        ui.label(RichText::new(state).small().color(ICON()));
        egui::translate::untranslated(|| {
            ui.horizontal_wrapped(|ui| {
                for (_, n) in r.entries.iter().rev().take(80) {
                    ui.label(RichText::new(n).color(PARAGRAPH()));
                }
            });
        });
    }

    pub fn quotes_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        ui.checkbox(&mut s.quotes_on, "Commande !citation");
        hint(
            ui,
            "« !citation » en dit une au hasard, « !citation 3 » la troisième ; un modérateur tape « !citation ajouter \
             texte » ou « !citation supprimer 3 ».",
        );
        ui.horizontal(|ui| {
            let r = field(ui, &mut self.quote_edit, 440.0, "Nouvelle citation", "Nouvelle citation");
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button(format!("{}  Ajouter", icon::PLUS)).clicked() || enter {
                let t = std::mem::take(&mut self.quote_edit);
                self.add_quote(&t);
            }
        });
        ui.add_space(6.0);
        let mut remove = None;
        for (i, q) in self.quotes.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("#{}", i + 1)).color(ICON()));
                egui::translate::untranslated(|| ui.label(RichText::new(&q.text).color(TITLE())));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::widgets::icon_button(ui, icon::TRASH, ICON(), "Supprimer la citation").clicked() {
                        remove = Some(i);
                    }
                    ui.label(RichText::new(&q.day).small().color(ICON()));
                });
            });
        }
        if let Some(i) = remove {
            self.quotes.remove(i);
            self.quotes_dirty = true;
        }
    }

    pub fn queue_tab(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        ui.checkbox(&mut s.queue_on, "File d'attente (jouer avec les spectateurs)");
        hint(
            ui,
            "Dans le chat : !rejoindre, !quitter, !file ; pour les modérateurs !suivant et « !file ouvrir / fermer / \
             vider ».",
        );
        ui.horizontal(|ui| {
            let (g, t) =
                if self.queue_open { (icon::LOCK, "Fermer la file") } else { (icon::LOCK_OPEN, "Ouvrir la file") };
            let b = ui.add_enabled(s.queue_on, egui::Button::new(format!("{g}  {}", crate::langue::tr(t))));
            if b.clicked() {
                self.queue_open = !self.queue_open;
                if self.queue_open {
                    self.say.push("File d'attente ouverte : tapez !rejoindre".into());
                }
            }
            let some = !self.queue.is_empty();
            if ui.add_enabled(some, egui::Button::new(format!("{}  Suivant", icon::SKIP_FORWARD))).clicked() {
                let t = self.next_in_queue();
                self.say.push(t);
            }
            if ui.add_enabled(some, egui::Button::new("Vider la file")).clicked() {
                self.queue.clear();
            }
            ui.label("Places");
            ui.add(egui::DragValue::new(&mut s.queue_max).range(1..=1000));
        });
        ui.add_space(6.0);
        if self.queue.is_empty() {
            ui.label(RichText::new("Personne pour l'instant.").color(ICON()));
        }
        let mut remove = None;
        for (i, (_, n)) in self.queue.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}", i + 1)).color(ICON()));
                egui::translate::untranslated(|| ui.label(RichText::new(n).color(TITLE())));
                if crate::widgets::icon_button(ui, icon::X, ICON(), "Retirer de la file").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.queue.remove(i);
        }
    }
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(ICON()));
    ui.add_space(6.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_chat::{Part, Platform};

    fn msg(p: Platform, user: &str, badges: &[&str], text: &str) -> Message {
        Message {
            platform: p,
            channel: "moi".into(),
            id: "1".into(),
            user_id: user.into(),
            user: user.into(),
            color: None,
            badges: badges.iter().map(|b| (*b).to_owned()).collect(),
            parts: vec![Part::Text(text.into())],
            bits: 0,
            time: std::time::SystemTime::now(),
        }
    }

    #[test]
    fn sondage() {
        let (mut g, t) = (Games::default(), Instant::now());
        let o = ["Oui", " ", "Non"].map(str::to_owned);
        assert!(!g.start_poll("", &o, 60, t));
        assert!(g.start_poll("On joue ?", &o, 60, t));
        let vote = |g: &mut Games, p, u: &str, s: &str| g.listen(&msg(p, u, &[], s), s, Who::Everyone);
        vote(&mut g, Platform::Twitch, "a", "1");
        vote(&mut g, Platform::Twitch, "a", "2");
        // Le même pseudo sur une autre plateforme est une autre personne.
        vote(&mut g, Platform::TikTok, "a", "!vote 2");
        vote(&mut g, Platform::Twitch, "b", "1 chance");
        vote(&mut g, Platform::Twitch, "c", "3");
        assert_eq!(g.poll.as_ref().unwrap().counts(), [0, 2]);
        g.tick(t + Duration::from_secs(61));
        assert!(!g.poll.as_ref().unwrap().open);
        assert_eq!(g.say.last().unwrap(), "On joue ? : Non (2 voix sur 2)");
        vote(&mut g, Platform::Twitch, "d", "1");
        assert_eq!(g.poll.as_ref().unwrap().counts(), [0, 2], "terminé");
        let p = g.publish(false);
        assert_eq!(p[0].1["options"][1]["votes"], 2);
        assert!(g.publish(false).is_empty(), "rien de neuf");
        assert_eq!(g.publish(true).len(), 2);
    }

    #[test]
    fn concours() {
        let mut g = Games::default();
        assert!(!g.start_raffle("deux mots", ""));
        assert!(g.start_raffle("!go", "Une clé"));
        for u in ["a", "b", "a"] {
            g.listen(&msg(Platform::Twitch, u, &[], "!GO"), "!GO", Who::Everyone);
        }
        g.listen(&msg(Platform::Twitch, "c", &[], "!go"), "!go", Who::Subs);
        assert_eq!(g.raffle.as_ref().unwrap().entries.len(), 2);
        let one = g.draw().unwrap();
        let two = g.draw().unwrap();
        assert_ne!(one, two, "le premier gagnant est retiré");
        assert!(g.draw().is_none());
    }

    #[test]
    fn citations_et_file() {
        let (mut g, t) = (Games::default(), Instant::now());
        let s = Settings { quotes_on: true, queue_on: true, queue_max: 2, ..Default::default() };
        let run = |g: &mut Games, u: &str, b: &[&str], line: &str| {
            let m = msg(Platform::Twitch, u, b, line);
            let mut w = line.split_whitespace();
            let name = w.next().unwrap();
            g.command(&s, name, &w.collect::<Vec<_>>(), &m, t).unwrap_or_default()
        };
        let m = ["moderator"];
        assert_eq!(run(&mut g, "x", &[], "!citation"), "Aucune citation pour l'instant");
        run(&mut g, "x", &[], "!citation ajouter bonjour");
        assert!(g.quotes.is_empty(), "modérateurs seulement");
        assert_eq!(run(&mut g, "x", &m, "!citation ajouter « bonjour »"), "Citation #1 ajoutée");
        assert!(run(&mut g, "x", &[], "!citation 1").starts_with("#1 « bonjour »"));
        assert_eq!(run(&mut g, "x", &[], "!citation 4"), "Cette citation n'existe pas");
        run(&mut g, "x", &m, "!citation supprimer 1");
        assert!(g.quotes.is_empty());

        assert_eq!(run(&mut g, "a", &[], "!rejoindre"), "La file d'attente est fermée");
        run(&mut g, "x", &m, "!file ouvrir");
        assert_eq!(run(&mut g, "a", &[], "!rejoindre"), "a : place 1");
        assert_eq!(run(&mut g, "b", &[], "!rejoindre"), "b : place 2");
        assert_eq!(run(&mut g, "c", &[], "!rejoindre"), "La file d'attente est pleine");
        assert_eq!(run(&mut g, "x", &[], "!file"), "1. a  2. b");
        assert_eq!(run(&mut g, "a", &[], "!suivant"), "", "modérateurs seulement");
        assert_eq!(run(&mut g, "x", &m, "!suivant"), "Au tour de a !");
        assert_eq!(run(&mut g, "b", &[], "!quitter"), "b quitte la file");
        assert_eq!(run(&mut g, "x", &[], "!file"), "La file d'attente est vide");
    }
}
