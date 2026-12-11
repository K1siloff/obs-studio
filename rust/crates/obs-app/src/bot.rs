//! Bot de chat : commandes, minuteurs, points de fidélité et demandes de
//! musique (`!sr`, voir [`crate::music`]).
//!
//! Le bot lit les messages des chaînes suivies. Il répond dans le chat par
//! le compte du site quand la plateforme y est liée, sinon à l'écran : sa
//! réponse s'affiche dans le bloc Chat et dans le widget « Chat à
//! l'écran ». Ses réglages sont dans `%APPDATA%\obs-rs-studio\bot.json`, les
//! points dans `points.json`.

use crate::App;
use crate::music::Origin;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_chat::{Message, Platform};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Qui peut se servir d'une commande.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    Everyone,
    Subs,
    Mods,
    Streamer,
}

impl Who {
    pub const ALL: [Who; 4] = [Who::Everyone, Who::Subs, Who::Mods, Who::Streamer];

    pub fn label(self) -> &'static str {
        match self {
            Who::Everyone => "Tout le monde",
            Who::Subs => "Abonnés",
            Who::Mods => "Modérateurs",
            Who::Streamer => "Streamer",
        }
    }

    /// La personne qui a écrit ce message en fait-elle partie ?
    pub fn allows(self, m: &Message) -> bool {
        let has = |list: &[&str]| m.badges.iter().any(|b| list.contains(&b.as_str()));
        let streamer = has(&["broadcaster"]);
        let moderator = streamer || has(&["moderator", "staff", "admin", "global_mod"]);
        match self {
            Who::Everyone => true,
            Who::Subs => moderator || has(&["subscriber", "founder", "vip"]),
            Who::Mods => moderator,
            Who::Streamer => streamer,
        }
    }
}

/// Une commande du chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Command {
    pub enabled: bool,
    /// Ce qu'on tape (`!discord`).
    pub name: String,
    pub reply: String,
    pub who: Who,
    /// Attente entre deux usages, en secondes.
    pub cooldown: u32,
    /// Nombre d'usages (`{nombre}`).
    pub uses: u64,
}

impl Default for Command {
    fn default() -> Self {
        Self { enabled: true, name: String::new(), reply: String::new(), who: Who::Everyone, cooldown: 5, uses: 0 }
    }
}

/// Un message envoyé régulièrement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timer {
    pub enabled: bool,
    pub text: String,
    pub minutes: u32,
    /// Messages du chat nécessaires depuis le dernier envoi.
    pub lines: u32,
}

impl Default for Timer {
    fn default() -> Self {
        Self { enabled: true, text: String::new(), minutes: 15, lines: 5 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// Nom affiché quand le bot répond à l'écran.
    pub name: String,
    pub commands: Vec<Command>,
    pub timers: Vec<Timer>,
    /// Les minuteurs n'envoient que pendant le direct.
    pub timers_live_only: bool,
    pub points: bool,
    pub points_name: String,
    /// Points gagnés par minute de présence active (au moins un message).
    pub points_per_message: u32,
    /// Mises : `!parier`, chance de doubler en pour cent.
    pub bets: bool,
    pub bet_chance: u32,
    pub music: crate::music::Settings,
    pub games: crate::bot_jeux::Settings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            name: "Bot".into(),
            commands: Vec::new(),
            timers: Vec::new(),
            timers_live_only: true,
            points: false,
            points_name: "points".into(),
            points_per_message: 10,
            bets: false,
            bet_chance: 45,
            music: Default::default(),
            games: Default::default(),
        }
    }
}

/// Points d'une personne.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Viewer {
    name: String,
    points: u64,
}

/// Ce que le bot sait du direct.
#[derive(Clone, Copy, Debug, Default)]
pub struct Live {
    /// Durée du direct en cours, en secondes.
    pub uptime: Option<u64>,
    pub viewers: Option<u64>,
}

/// Ce que le bot veut faire.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// Répondre sur cette plateforme et cette chaîne.
    Say { platform: Platform, channel: String, text: String },
    /// Une demande de musique à ajouter à la file.
    Music { platform: Platform, channel: String, user: String, query: String },
    /// Passer la musique en cours.
    Skip,
}

fn path(name: &str) -> Option<PathBuf> {
    Some(crate::journal::data_dir()?.join(name))
}

fn load<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(path(name)?).ok()?).ok()
}

fn save<T: Serialize>(name: &str, v: &T) {
    let Some(p) = path(name) else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let Ok(text) = serde_json::to_string_pretty(v) else { return };
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(tmp, p);
    }
}

/// Nombre au hasard de 0 à `n` exclu.
pub(crate) fn random(n: u64) -> u64 {
    if n == 0 { 0 } else { getrandom::u64().unwrap_or(0) % n }
}

fn duration_text(secs: u64) -> String {
    match (secs / 3600, secs / 60 % 60) {
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m:02}"),
    }
}

/// Nom d'une commande tel que le chat le tape : en minuscules, avec `!`.
fn command_name(s: &str) -> String {
    let s = s.trim().to_lowercase();
    let first = s.split_whitespace().next().unwrap_or("");
    if first.is_empty() || first.starts_with(|c: char| !c.is_alphanumeric()) {
        first.to_owned()
    } else {
        format!("!{first}")
    }
}

/// Onglets de la fenêtre.
const TABS: [&str; 8] =
    ["Commandes", "Minuteurs", "Points", "Musique", "Sondage", "Concours", "Citations", "File d'attente"];

pub struct Bot {
    pub open: bool,
    tab: usize,
    pub settings: Settings,
    saved: Settings,
    viewers: HashMap<String, Viewer>,
    viewers_dirty: bool,
    viewers_at: Instant,
    /// Fichiers lus et écrits (jamais dans les essais).
    persist: bool,
    /// Dernier usage de chaque commande.
    used: HashMap<String, Instant>,
    /// Dernier gain de points de chaque personne.
    earned: HashMap<String, Instant>,
    /// Dernier envoi de chaque minuteur, et messages du chat depuis.
    timers: Vec<(Instant, u32)>,
    /// Réponses récentes : le bot ne se répond pas à lui-même.
    said: VecDeque<(Instant, String)>,
    search: String,
    pub games: crate::bot_jeux::Games,
}

impl Bot {
    pub fn new(persist: bool) -> Self {
        let settings: Settings = if persist { load("bot.json").unwrap_or_default() } else { Settings::default() };
        let viewers = if persist { load("points.json").unwrap_or_default() } else { HashMap::new() };
        let mut games = crate::bot_jeux::Games::default();
        if persist {
            games.quotes = load("citations.json").unwrap_or_default();
        }
        Self {
            games,
            open: false,
            tab: 0,
            saved: settings.clone(),
            settings,
            viewers,
            viewers_dirty: false,
            viewers_at: Instant::now(),
            persist,
            used: HashMap::new(),
            earned: HashMap::new(),
            timers: Vec::new(),
            said: VecDeque::new(),
            search: String::new(),
        }
    }

    /// Enregistre ce qui a changé.
    pub fn commit(&mut self, now: Instant) {
        if !self.persist {
            return;
        }
        if self.settings != self.saved {
            save("bot.json", &self.settings);
            self.saved = self.settings.clone();
        }
        if std::mem::take(&mut self.games.quotes_dirty) {
            save("citations.json", &self.games.quotes);
        }
        if self.viewers_dirty && now.duration_since(self.viewers_at) > Duration::from_secs(10) {
            save("points.json", &self.viewers);
            self.viewers_dirty = false;
            self.viewers_at = now;
        }
    }

    fn key(m: &Message) -> String {
        format!("{}:{}", crate::chat_actions::key(m.platform), m.user_id)
    }

    /// Réponse à un message du chat.
    pub fn message(&mut self, m: &Message, live: Live, now: Instant) -> Vec<Reply> {
        let text = m.text();
        let text = text.trim();
        // Notre propre réponse, relue dans le chat.
        self.said.retain(|(t, _)| now.duration_since(*t) < Duration::from_secs(60));
        if self.said.iter().any(|(_, s)| s == text) {
            return Vec::new();
        }
        // Votes et inscriptions, même si les commandes sont coupées.
        self.games.listen(m, text, self.settings.games.raffle_who);
        if !self.settings.enabled {
            return Vec::new();
        }
        for (_, lines) in &mut self.timers {
            *lines += 1;
        }
        self.earn(m, now);
        let mut words = text.split_whitespace();
        let Some(first) = words.next().map(str::to_lowercase) else { return Vec::new() };
        let args: Vec<&str> = words.collect();
        let say = |text: String| Reply::Say { platform: m.platform, channel: m.channel.clone(), text };
        // Commandes du bot.
        if let Some(r) = self.builtin(&first, &args, m, now) {
            return r.into_iter().map(|r| if let Reply::Say { text, .. } = r { say(text) } else { r }).collect();
        }
        let Some(i) = self.settings.commands.iter().position(|c| c.enabled && command_name(&c.name) == first) else {
            return Vec::new();
        };
        let c = &self.settings.commands[i];
        if !c.who.allows(m) || c.reply.trim().is_empty() {
            return Vec::new();
        }
        let wait = Duration::from_secs(u64::from(c.cooldown));
        let cooled = self.used.get(&first).is_none_or(|t| now.duration_since(*t) >= wait);
        if !cooled && !Who::Mods.allows(m) {
            return Vec::new();
        }
        self.used.insert(first, now);
        self.settings.commands[i].uses += 1;
        let c = self.settings.commands[i].clone();
        vec![say(self.fill(&c.reply, m, &args, c.uses, live))]
    }

    /// Variables d'une réponse.
    fn fill(&self, reply: &str, m: &Message, args: &[&str], uses: u64, live: Live) -> String {
        let mut out = String::new();
        let mut rest = reply;
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            rest = &rest[start..];
            let value = rest.find('}').and_then(|e| Some((e, self.variable(&rest[1..e], m, args, uses, live)?)));
            match value {
                Some((e, v)) => {
                    out.push_str(&v);
                    rest = &rest[e + 1..];
                }
                None => {
                    out.push('{');
                    rest = &rest[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    fn variable(&self, name: &str, m: &Message, args: &[&str], uses: u64, live: Live) -> Option<String> {
        if let Some(range) = name.strip_prefix("hasard:") {
            // `{hasard:1-100}` ou `{hasard:oui|non}`.
            if range.contains('|') {
                let list: Vec<&str> = range.split('|').collect();
                return Some(list[random(list.len() as u64) as usize].to_owned());
            }
            let (a, b) = range.split_once('-')?;
            let (a, b): (u64, u64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            return (a <= b && b - a < u64::MAX).then(|| (a + random(b - a + 1)).to_string());
        }
        Some(match name {
            "nom" => m.user.clone(),
            "nombre" => uses.to_string(),
            "arguments" => args.join(" "),
            "cible" => args.first().map_or(m.user.clone(), |a| a.trim_start_matches('@').to_owned()),
            "points" => self.points_of(m).to_string(),
            "chaine" => m.channel.trim_start_matches('@').to_owned(),
            "spectateurs" => live.viewers.map_or("—".into(), |n| n.to_string()),
            "duree" | "durée" => live.uptime.map_or("hors direct".into(), duration_text),
            "heure" => chrono::Local::now().format("%H:%M").to_string(),
            _ => return None,
        })
    }

    fn points_of(&self, m: &Message) -> u64 {
        self.viewers.get(&Self::key(m)).map_or(0, |v| v.points)
    }

    fn set_points(&mut self, key: String, name: &str, points: u64) {
        self.viewers.insert(key, Viewer { name: name.to_owned(), points });
        self.viewers_dirty = true;
    }

    /// Un message par minute rapporte des points.
    fn earn(&mut self, m: &Message, now: Instant) {
        if !self.settings.points || m.user_id.is_empty() {
            return;
        }
        let key = Self::key(m);
        if self.earned.get(&key).is_some_and(|t| now.duration_since(*t) < Duration::from_secs(60)) {
            return;
        }
        self.earned.insert(key.clone(), now);
        let p = self.points_of(m).saturating_add(u64::from(self.settings.points_per_message));
        self.set_points(key, &m.user, p);
    }

    /// Les plus riches, du premier au dernier.
    fn top(&self, n: usize) -> Vec<(String, u64)> {
        let mut l: Vec<_> = self.viewers.values().map(|v| (v.name.clone(), v.points)).collect();
        l.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        l.truncate(n);
        l
    }

    /// Commandes toutes faites. `None` : ce n'en est pas une.
    fn builtin(&mut self, name: &str, args: &[&str], m: &Message, now: Instant) -> Option<Vec<Reply>> {
        let say = |text: String| vec![Reply::Say { platform: m.platform, channel: m.channel.clone(), text }];
        let unit = self.settings.points_name.clone();
        // Une seule réponse toutes les 3 s par commande, sauf les mises.
        let cooled = self.used.get(name).is_none_or(|t| now.duration_since(*t) >= Duration::from_secs(3));
        let out = match name {
            "!commandes" => {
                let mut l: Vec<String> = self
                    .settings
                    .commands
                    .iter()
                    .filter(|c| c.enabled && c.who.allows(m))
                    .map(|c| command_name(&c.name))
                    .collect();
                if self.settings.points {
                    l.extend(["!points".into(), "!top".into()]);
                }
                if self.settings.points && self.settings.bets {
                    l.push("!parier".into());
                }
                if self.settings.music.enabled {
                    l.push(command_name(&self.settings.music.command));
                }
                l.extend(crate::bot_jeux::Games::names(&self.settings.games));
                say(if l.is_empty() { "Aucune commande.".into() } else { l.join(" ") })
            }
            "!points" if self.settings.points => say(format!("{} : {} {unit}", m.user, self.points_of(m))),
            "!top" if self.settings.points => {
                let l: Vec<String> =
                    self.top(5).iter().enumerate().map(|(i, (n, p))| format!("{}. {n} ({p})", i + 1)).collect();
                say(if l.is_empty() { "Personne n'a encore de points.".into() } else { l.join("  ") })
            }
            "!donner" if self.settings.points && Who::Mods.allows(m) => {
                let (Some(who), Some(n)) = (args.first(), args.get(1).and_then(|n| n.parse::<u64>().ok())) else {
                    return Some(say("!donner pseudo nombre".into()));
                };
                let who = who.trim_start_matches('@');
                let found = self
                    .viewers
                    .iter()
                    .find(|(_, v)| v.name.eq_ignore_ascii_case(who))
                    .map(|(k, v)| (k.clone(), v.clone()));
                match found {
                    Some((k, v)) => {
                        self.set_points(k, &v.name, v.points.saturating_add(n));
                        say(format!("{} reçoit {n} {unit}", v.name))
                    }
                    None => say(format!("{who} n'a pas encore écrit dans le chat")),
                }
            }
            "!parier" if self.settings.points && self.settings.bets => {
                let have = self.points_of(m);
                let bet = match args.first().map(|a| a.to_lowercase()) {
                    Some(a) if a == "tout" => have,
                    Some(a) => a.parse().unwrap_or(0),
                    None => 0,
                };
                if bet == 0 || bet > have {
                    return Some(say(format!("{} : vous avez {have} {unit}", m.user)));
                }
                let won = random(100) < u64::from(self.settings.bet_chance.min(100));
                let left = if won { have.saturating_add(bet) } else { have - bet };
                self.set_points(Self::key(m), &m.user, left);
                let verb = if won { "gagne" } else { "perd" };
                return Some(say(format!("{} {verb} {bet} {unit} (total : {left})", m.user)));
            }
            // Un modérateur crée ou change une commande depuis le chat.
            "!commande" if Who::Mods.allows(m) => {
                let Some(n) = args.first().map(|n| command_name(n)).filter(|n| n.len() > 1) else {
                    return Some(say("!commande nom réponse (sans réponse : la supprime)".into()));
                };
                let reply = args[1..].join(" ");
                let at = self.settings.commands.iter().position(|c| command_name(&c.name) == n);
                match (at, reply.is_empty()) {
                    (Some(i), true) => {
                        self.settings.commands.remove(i);
                        say(format!("{n} supprimée"))
                    }
                    (Some(i), false) => {
                        self.settings.commands[i].reply = reply;
                        say(format!("{n} modifiée"))
                    }
                    (None, true) => say(format!("{n} n'existe pas")),
                    (None, false) => {
                        self.settings.commands.push(Command { name: n.clone(), reply, ..Default::default() });
                        say(format!("{n} ajoutée"))
                    }
                }
            }
            "!passer" if self.settings.music.enabled && Who::Mods.allows(m) => vec![Reply::Skip],
            n if self.settings.music.enabled && n == command_name(&self.settings.music.command) => {
                if !self.settings.music.who.allows(m) {
                    return Some(Vec::new());
                }
                if args.is_empty() {
                    return Some(say(format!("{n} suivi de l'adresse d'une vidéo YouTube")));
                }
                return Some(vec![Reply::Music {
                    platform: m.platform,
                    channel: m.channel.clone(),
                    user: m.user.clone(),
                    query: args.join(" "),
                }]);
            }
            _ => match self.games.command(&self.settings.games, name, args, m, now) {
                Some(t) if t.is_empty() => Vec::new(),
                Some(t) => say(t),
                None => return None,
            },
        };
        // La file parle à chacun : pas d'attente entre deux personnes.
        let personal = matches!(name, "!rejoindre" | "!quitter");
        if !cooled && !personal && !Who::Mods.allows(m) {
            return Some(Vec::new());
        }
        self.used.insert(name.to_owned(), now);
        Some(out)
    }

    /// Minuteurs : ce qu'il faut dire maintenant.
    pub fn tick(&mut self, live: Live, now: Instant) -> Vec<String> {
        let n = self.settings.timers.len();
        if self.timers.len() != n {
            self.timers.resize(n, (now, 0));
        }
        if !self.settings.enabled || (self.settings.timers_live_only && live.uptime.is_none()) {
            // Ils repartent à zéro au début du direct.
            self.timers.fill((now, 0));
            return Vec::new();
        }
        let mut out = Vec::new();
        for (t, state) in self.settings.timers.iter().zip(&mut self.timers) {
            let due = now.duration_since(state.0) >= Duration::from_secs(u64::from(t.minutes.max(1)) * 60);
            if t.enabled && due && state.1 >= t.lines && !t.text.trim().is_empty() {
                out.push(t.text.trim().to_owned());
                *state = (now, 0);
            }
        }
        out
    }

    /// Le bot vient de dire ceci dans le chat.
    pub fn spoke(&mut self, text: &str, now: Instant) {
        self.said.push_back((now, text.trim().to_owned()));
        if self.said.len() > 20 {
            self.said.pop_front();
        }
    }

    /// La fenêtre « Bot de chat ». `linked` : le bot peut écrire dans le
    /// chat ; `url` : l'adresse des overlays.
    pub fn window(&mut self, ctx: &egui::Context, linked: bool, music: &mut crate::music::Player, url: Option<&str>) {
        if !self.open {
            return;
        }
        let mut open = true;
        crate::fenetre::Window::new("Bot de chat")
            .open(&mut open)
            .collapsible(false)
            .default_size([760.0, 600.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.settings.enabled, "Activer le bot");
                    ui.separator();
                    ui.label(
                        RichText::new(if linked {
                            "Il répond dans le chat, avec votre compte."
                        } else {
                            "Sans compte lié (page Compte), il répond à l'écran : bloc Chat et widget « Chat à l'écran »."
                        })
                        .small()
                        .color(ICON()),
                    );
                });
                if !linked {
                    ui.horizontal(|ui| {
                        ui.label("Nom à l'écran");
                        field(ui, &mut self.settings.name, 160.0, "Bot", "Nom du bot");
                    });
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for (i, t) in TABS.into_iter().enumerate() {
                        let r = ui.selectable_label(self.tab == i, t);
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Tab, true, self.tab == i, format!("Onglet {t}"))
                        });
                        if r.clicked() {
                            self.tab = i;
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.tab {
                    0 => self.commands_tab(ui),
                    1 => self.timers_tab(ui),
                    2 => self.points_tab(ui),
                    4 => self.games.poll_tab(ui, &mut self.settings.games),
                    5 => self.games.raffle_tab(ui, &mut self.settings.games),
                    6 => self.games.quotes_tab(ui, &mut self.settings.games),
                    7 => self.games.queue_tab(ui, &mut self.settings.games),
                    _ => music.tab(ui, &mut self.settings.music, url),
                });
            });
        self.open = open;
    }

    fn commands_tab(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for (i, c) in self.settings.commands.iter_mut().enumerate() {
            egui::Frame::new().fill(SECTION()).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let r = ui.checkbox(&mut c.enabled, "");
                    let name = format!("Commande {} active", i + 1);
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, c.enabled, &name));
                    field(ui, &mut c.name, 120.0, "!commande", &format!("Nom de la commande {}", i + 1));
                    egui::ComboBox::from_id_salt(("qui", i)).width(120.0).selected_text(c.who.label()).show_ui(
                        ui,
                        |ui| {
                            for w in Who::ALL {
                                ui.selectable_value(&mut c.who, w, w.label());
                            }
                        },
                    );
                    ui.label(RichText::new("toutes les").small().color(ICON()));
                    ui.add(egui::DragValue::new(&mut c.cooldown).range(0..=3600).suffix(" s"));
                    ui.label(RichText::new(format!("{} fois", c.uses)).small().color(ICON()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::widgets::icon_button(ui, icon::TRASH, ICON(), "Supprimer la commande").clicked() {
                            remove = Some(i);
                        }
                    });
                });
                let w = ui.available_width();
                field(ui, &mut c.reply, w, "Réponse", &format!("Réponse de la commande {}", i + 1));
            });
            ui.add_space(4.0);
        }
        if let Some(i) = remove {
            self.settings.commands.remove(i);
        }
        if ui.button(format!("{}  Ajouter une commande", icon::PLUS)).clicked() {
            self.settings.commands.push(Command { name: "!".into(), ..Default::default() });
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Dans les réponses : {nom}, {cible}, {arguments}, {nombre} (usages), {points}, {spectateurs}, \
                 {durée} (du direct), {heure}, {chaine}, {hasard:1-100}, {hasard:oui|non}.\n\
                 Déjà là : !commandes, et pour les modérateurs « !commande nom réponse ».",
            )
            .small()
            .color(ICON()),
        );
    }

    fn timers_tab(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.settings.timers_live_only, "Seulement pendant le direct");
        ui.add_space(4.0);
        let mut remove = None;
        for (i, t) in self.settings.timers.iter_mut().enumerate() {
            egui::Frame::new().fill(SECTION()).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let r = ui.checkbox(&mut t.enabled, "");
                    let name = format!("Minuteur {} actif", i + 1);
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, t.enabled, &name));
                    ui.label("Toutes les");
                    ui.add(egui::DragValue::new(&mut t.minutes).range(1..=600).suffix(" min"));
                    ui.label("après au moins");
                    ui.add(egui::DragValue::new(&mut t.lines).range(0..=1000).suffix(" messages"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::widgets::icon_button(ui, icon::TRASH, ICON(), "Supprimer le minuteur").clicked() {
                            remove = Some(i);
                        }
                    });
                });
                let w = ui.available_width();
                field(ui, &mut t.text, w, "Message", &format!("Message du minuteur {}", i + 1));
            });
            ui.add_space(4.0);
        }
        if let Some(i) = remove {
            self.settings.timers.remove(i);
        }
        if ui.button(format!("{}  Ajouter un minuteur", icon::PLUS)).clicked() {
            self.settings.timers.push(Timer::default());
        }
    }

    fn points_tab(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        ui.checkbox(&mut s.points, "Points de fidélité");
        ui.add_enabled_ui(s.points, |ui| {
            egui::Grid::new("points").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Nom des points");
                field(ui, &mut s.points_name, 160.0, "points", "Nom des points");
                ui.end_row();
                ui.label("Gain");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut s.points_per_message).range(0..=100_000));
                    ui.label(RichText::new("par minute où la personne écrit").small().color(ICON()));
                });
                ui.end_row();
                ui.label("Mises");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut s.bets, "!parier");
                    ui.add_enabled(
                        s.bets,
                        egui::DragValue::new(&mut s.bet_chance).range(0..=100).suffix(" % de chances de doubler"),
                    );
                });
                ui.end_row();
            });
            ui.label(
                RichText::new("Dans le chat : !points, !top, et pour les modérateurs « !donner pseudo nombre ».")
                    .small()
                    .color(ICON()),
            );
        });
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Classement").font(medium(14.0)).color(TITLE()));
            field(ui, &mut self.search, 180.0, "Rechercher un pseudo", "Rechercher un pseudo");
        });
        let needle = self.search.to_lowercase();
        let list: Vec<_> =
            self.top(usize::MAX).into_iter().filter(|(n, _)| n.to_lowercase().contains(&needle)).take(100).collect();
        if list.is_empty() {
            ui.label(RichText::new("Personne pour l'instant.").color(ICON()));
            return;
        }
        egui::Grid::new("classement").num_columns(3).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
            for (i, (n, p)) in list.iter().enumerate() {
                ui.label(RichText::new(format!("{}", i + 1)).color(ICON()));
                ui.label(RichText::new(n).color(TITLE()));
                ui.label(crate::chat::thousands(*p));
                ui.end_row();
            }
        });
    }
}

/// Texte coupé à ce que le chat d'une plateforme accepte.
fn clip(p: Platform, text: &str) -> String {
    let max = if p == Platform::YouTube { 200 } else { 450 };
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut t: String = text.chars().take(max - 1).collect();
    t.push('…');
    t
}

impl App {
    /// À chaque image, après les messages : réponses du bot, minuteurs et
    /// musiques.
    pub(crate) fn bot_tick(&mut self, replies: Vec<Reply>, live: Live, now: Instant) {
        let mut say: Vec<(Option<Origin>, String)> = Vec::new();
        for r in replies {
            match r {
                Reply::Say { platform, channel, text } => say.push((Some(Origin { platform, channel }), text)),
                Reply::Music { platform, channel, user, query } => {
                    let from = Some(Origin { platform, channel });
                    if let Err(e) = self.music.request(&self.bot.settings.music, &query, &user, from.clone()) {
                        say.push((from, e));
                    }
                }
                Reply::Skip => self.music.skip(),
            }
        }
        say.extend(self.music.poll());
        if let Some(s) = &self.alerts_ui.server {
            say.extend(s.reports().iter().filter_map(|r| self.music.report(r)));
        }
        say.extend(self.bot.tick(live, now).into_iter().map(|t| (None, t)));
        self.bot.games.tick(now);
        say.extend(std::mem::take(&mut self.bot.games.say).into_iter().map(|t| (None, t)));
        for (to, text) in say {
            self.bot_say(to, &text, now);
        }
        let state = self.music.state(&self.bot.settings.music);
        if let Some(s) = &self.alerts_ui.server {
            for (k, v) in self.bot.games.publish(self.music.sent.is_none()) {
                s.publish(k, v);
            }
        }
        if self.music.sent.as_ref() != Some(&state)
            && let Some(s) = &self.alerts_ui.server
        {
            s.publish("musique", state.clone());
            self.music.sent = Some(state);
        }
        self.bot.commit(now);
    }

    /// Le bot parle : dans le chat de la personne s'il est lié à son
    /// compte, sinon à l'écran. Jamais dans le chat de quelqu'un d'autre.
    fn bot_say(&mut self, to: Option<Origin>, text: &str, now: Instant) {
        let mut sent = false;
        for c in self.chat.linked.clone() {
            let here = match &to {
                Some(o) => self.chat.owns(o.platform, &o.channel) && o.platform == c.platform,
                None => true,
            };
            if here {
                let text = clip(c.platform, text);
                self.bot.spoke(&text, now);
                self.chat.actions.push(crate::chat_actions::Action::Send { platform: c.platform, text });
                sent = true;
            }
        }
        if sent {
            return;
        }
        let Some(o) = to.or_else(|| {
            let c = self.chat.settings.channels.first()?;
            Some(Origin { platform: c.platform, channel: c.name.clone() })
        }) else {
            return;
        };
        self.bot.spoke(text, now);
        self.chat.say_local(o.platform, &o.channel, &self.bot.settings.name, text);
    }

    pub(crate) fn bot_window(&mut self, ctx: &egui::Context) {
        let url = self.alerts_ui.server.as_ref().map(|s| s.url("musique"));
        let linked = !self.chat.linked.is_empty();
        self.bot.window(ctx, linked, &mut self.music, url.as_deref());
        if std::mem::take(&mut self.music.add_source)
            && let Some(i) = crate::overlay_widgets::PAGES.iter().position(|p| p.path == "musique")
        {
            self.add_overlay_source(i);
        }
    }
}

impl Drop for Bot {
    fn drop(&mut self) {
        if self.persist && self.viewers_dirty {
            save("points.json", &self.viewers);
        }
    }
}

/// Champ de texte avec un nom accessible.
pub(crate) fn field(ui: &mut egui::Ui, v: &mut String, width: f32, hint: &str, name: &str) -> egui::Response {
    let r = ui.add(egui::TextEdit::singleline(v).hint_text(hint).desired_width(width));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_chat::Part;

    fn msg(user: &str, badges: &[&str], text: &str) -> Message {
        Message {
            platform: Platform::Twitch,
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

    fn bot() -> Bot {
        let mut b = Bot::new(false);
        b.settings.enabled = true;
        b
    }

    fn said(r: &[Reply]) -> Option<&str> {
        match r.first()? {
            Reply::Say { text, .. } => Some(text),
            _ => None,
        }
    }

    #[test]
    fn commandes() {
        let mut b = bot();
        let t = Instant::now();
        let live = Live { uptime: Some(3_900), viewers: Some(42) };
        b.settings.commands = vec![
            Command {
                name: "!Salut".into(),
                reply: "Salut {cible}, {nombre}e fois ({durée})".into(),
                ..Default::default()
            },
            Command { name: "prive".into(), reply: "ok {inconnu}".into(), who: Who::Mods, ..Default::default() },
        ];
        assert_eq!(said(&b.message(&msg("Léa", &[], "!SALUT @Max"), live, t)), Some("Salut Max, 1e fois (1 h 05)"));
        // Attente entre deux usages, sauf pour les modérateurs.
        assert!(b.message(&msg("Léa", &[], "!salut"), live, t + Duration::from_secs(2)).is_empty());
        let m = msg("Mod", &["moderator"], "!salut");
        assert_eq!(said(&b.message(&m, live, t + Duration::from_secs(2))), Some("Salut Mod, 2e fois (1 h 05)"));
        assert!(b.message(&msg("Léa", &["subscriber"], "!prive"), live, t).is_empty());
        assert_eq!(said(&b.message(&msg("Moi", &["broadcaster"], "!prive"), live, t)), Some("ok {inconnu}"));
        // Pas de réponse à sa propre réponse, ni quand il est coupé.
        b.spoke("!prive", t);
        assert!(b.message(&msg("Moi", &["broadcaster"], "!prive"), live, t).is_empty());
        b.settings.enabled = false;
        assert!(b.message(&msg("Léa", &[], "!salut"), live, t + Duration::from_secs(90)).is_empty());
    }

    #[test]
    fn commandes_depuis_le_chat() {
        let mut b = bot();
        let t = Instant::now();
        let run = |b: &mut Bot, who: &str, badges: &[&str], s: &str| {
            b.message(&msg(who, badges, s), Live::default(), t).first().cloned()
        };
        assert!(run(&mut b, "Léa", &[], "!commande discord lien").is_none(), "modérateurs seulement");
        run(&mut b, "Mod", &["moderator"], "!commande Discord rejoins nous");
        assert_eq!(b.settings.commands[0].name, "!discord");
        assert!(matches!(run(&mut b, "Léa", &[], "!discord"), Some(Reply::Say { text, .. }) if text == "rejoins nous"));
        run(&mut b, "Mod", &["moderator"], "!commande !discord");
        assert!(b.settings.commands.is_empty());
    }

    #[test]
    fn hasard() {
        let b = bot();
        let m = msg("a", &[], "");
        for _ in 0..200 {
            let n: u64 = b.variable("hasard:3-5", &m, &[], 0, Live::default()).unwrap().parse().unwrap();
            assert!((3..=5).contains(&n));
            let w = b.variable("hasard:oui|non", &m, &[], 0, Live::default()).unwrap();
            assert!(w == "oui" || w == "non");
        }
        assert!(b.variable("hasard:5-3", &m, &[], 0, Live::default()).is_none());
        assert!(b.variable("hasard:x", &m, &[], 0, Live::default()).is_none());
    }

    #[test]
    fn points() {
        let mut b = bot();
        b.settings.points = true;
        b.settings.bets = true;
        let t = Instant::now();
        let at = |n| t + Duration::from_secs(n);
        let l = Live::default();
        b.message(&msg("Léa", &[], "salut"), l, at(0));
        b.message(&msg("Léa", &[], "encore"), l, at(5));
        assert_eq!(b.points_of(&msg("Léa", &[], "")), 10, "un gain par minute");
        b.message(&msg("Léa", &[], "et voilà"), l, at(61));
        assert_eq!(said(&b.message(&msg("Léa", &[], "!points"), l, at(62))), Some("Léa : 20 points"));
        b.message(&msg("Mod", &["moderator"], "!donner @léa 5"), l, at(63));
        b.message(&msg("Mod", &["moderator"], "!donner Léa 5"), l, at(63));
        assert_eq!(b.points_of(&msg("Léa", &[], "")), 30);
        assert_eq!(b.top(1), [("Léa".to_owned(), 30)]);
        // Mises : jamais plus que ce qu'on a.
        assert_eq!(said(&b.message(&msg("Léa", &[], "!parier 31"), l, at(64))), Some("Léa : vous avez 30 points"));
        b.settings.bet_chance = 100;
        b.message(&msg("Léa", &[], "!parier tout"), l, at(65));
        assert_eq!(b.points_of(&msg("Léa", &[], "")), 60);
        b.settings.bet_chance = 0;
        b.message(&msg("Léa", &[], "!parier 20"), l, at(66));
        assert_eq!(b.points_of(&msg("Léa", &[], "")), 40);
    }

    #[test]
    fn minuteurs() {
        let mut b = bot();
        b.settings.timers =
            vec![Timer { text: "Pensez au follow".into(), minutes: 10, lines: 2, ..Default::default() }];
        let t = Instant::now();
        let at = |m: u64| t + Duration::from_secs(m * 60);
        let live = Live { uptime: Some(1), viewers: None };
        assert!(b.tick(Live::default(), at(0)).is_empty());
        assert!(b.tick(Live::default(), at(20)).is_empty(), "hors direct");
        assert!(b.tick(live, at(29)).is_empty());
        b.message(&msg("a", &[], "un"), live, at(29));
        assert!(b.tick(live, at(31)).is_empty(), "un seul message");
        b.message(&msg("a", &[], "deux"), live, at(31));
        assert_eq!(b.tick(live, at(31)), ["Pensez au follow"]);
        assert!(b.tick(live, at(32)).is_empty());
    }

    #[test]
    fn musique() {
        let mut b = bot();
        let t = Instant::now();
        let m = msg("Léa", &[], "!sr https://youtu.be/4t4AQ15yj1M");
        assert!(b.message(&m, Live::default(), t).is_empty(), "coupée");
        b.settings.music.enabled = true;
        assert!(
            matches!(&b.message(&m, Live::default(), t)[0], Reply::Music { query, .. } if query.contains("youtu.be"))
        );
        assert!(b.message(&msg("Léa", &[], "!passer"), Live::default(), t).is_empty());
        assert_eq!(b.message(&msg("M", &["moderator"], "!passer"), Live::default(), t), [Reply::Skip]);
    }
}
