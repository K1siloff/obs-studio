//! Multi-chat et activité : les blocs « Chat » et « Activité ».
//!
//! Les connexions viennent d'`obs-chat`. Les chaînes suivies et les
//! réglages sont gardés dans `%APPDATA%\obs-rs-studio\chat.json`, les 500
//! derniers événements dans `activite.json` (jamais dans les fichiers
//! d'OBS). Rien n'est envoyé aux plateformes : le chat est lu sans compte.
//! Les follows et les dons viennent de StreamElements ou de Streamlabs, avec
//! le jeton de la personne, chiffré pour sa session Windows (DPAPI).

use crate::chat_actions::{Action, Mode};
use crate::theme::*;
use crate::widgets::icon_button;
use base64::Engine as _;
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, FontId, Layout, RichText, Sense, Stroke, TextureHandle, TextureOptions,
    Vec2,
};
use egui_phosphor::regular as icon;
use obs_chat::socket::Service;
use obs_chat::{Channel, Event, EventFamily, EventKind, Hub, Item, Message, Part, Platform, Status};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const MAX_MESSAGES: usize = 500;
const MAX_EVENTS: usize = 500;

const TWITCH: Color32 = Color32::from_rgb(0x91, 0x46, 0xff);
const KICK: Color32 = Color32::from_rgb(0x53, 0xfc, 0x18);
const YOUTUBE: Color32 = Color32::from_rgb(0xff, 0x33, 0x33);
const TIKTOK: Color32 = Color32::from_rgb(0xfe, 0x2c, 0x55);

/// Plateformes dont la connexion marche vraiment (voir `obs-chat`).
fn available(p: Platform) -> Result<(), &'static str> {
    match p {
        Platform::Twitch => Ok(()),
        Platform::YouTube | Platform::TikTok if cfg!(windows) => Ok(()),
        Platform::YouTube | Platform::TikTok => Err("lu par le navigateur intégré de Windows"),
        Platform::StreamElements | Platform::Streamlabs => Err("service de dons : pas de chat"),
        Platform::Kick => Err("Kick n'ouvre son chat qu'aux comptes : liez votre chaîne à votre compte du site"),
    }
}

/// Ce qui est gardé entre deux lancements.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatSettings {
    pub channels: Vec<Channel>,
    pub show_time: bool,
    pub show_badges: bool,
    pub show_platform: bool,
    pub show_emotes: bool,
    pub text_size: f32,
    /// Familles d'événements masquées dans « Activité ».
    pub hidden: Vec<EventFamily>,
    /// Spectateurs et follows de Twitch, par `decapi.me` (public, sans compte).
    pub twitch_stats: bool,
    /// Jetons des services de dons, chiffrés (DPAPI) en base64.
    pub streamelements: String,
    pub streamlabs: String,
}

impl ChatSettings {
    fn token_field(&mut self, s: Service) -> &mut String {
        match s {
            Service::StreamElements => &mut self.streamelements,
            Service::Streamlabs => &mut self.streamlabs,
        }
    }

    /// Le jeton en clair, s'il y en a un.
    fn token(&mut self, s: Service) -> Option<String> {
        let c = base64::engine::general_purpose::STANDARD.decode(self.token_field(s).as_bytes()).ok()?;
        let t = String::from_utf8(obs_platform::system::unprotect(&c)?).ok()?;
        (!t.is_empty()).then_some(t)
    }

    /// Garde un jeton (vide : l'oublie). Faux si Windows n'a pas pu le
    /// chiffrer.
    fn set_token(&mut self, s: Service, token: &str) -> bool {
        let c = match token {
            "" => Some(String::new()),
            t => {
                obs_platform::system::protect(t.as_bytes()).map(|c| base64::engine::general_purpose::STANDARD.encode(c))
            }
        };
        let ok = c.is_some();
        *self.token_field(s) = c.unwrap_or_default();
        ok
    }
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            channels: Vec::new(),
            show_time: true,
            show_badges: true,
            show_platform: true,
            show_emotes: true,
            text_size: 13.0,
            hidden: Vec::new(),
            twitch_stats: true,
            streamelements: String::new(),
            streamlabs: String::new(),
        }
    }
}

fn file(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("obs-rs-studio").join(name))
}

fn load_json<T: DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(file(name)?).ok()?).ok()
}

fn save_json<T: Serialize + ?Sized>(name: &str, value: &T) {
    let Some(path) = file(name) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(value) {
        let _ = std::fs::write(path, text);
    }
}

/// `twitch:zerator,twitch:xqc` (variable `OBS_RS_CHAT`, pour les captures).
fn parse_channels(list: &str) -> Vec<Channel> {
    list.split(',')
        .filter_map(|c| {
            let (p, name) = c.trim().split_once(':')?;
            let platform = Platform::ALL.into_iter().find(|x| x.label().eq_ignore_ascii_case(p))?;
            Some(Channel { platform, name: normalize(platform, name).ok()? })
        })
        .collect()
}

/// Plateforme d'une adresse collée.
fn platform_of(input: &str) -> Option<Platform> {
    let s = input.to_ascii_lowercase();
    [
        ("twitch.tv/", Platform::Twitch),
        ("youtube.com/", Platform::YouTube),
        ("youtu.be/", Platform::YouTube),
        ("tiktok.com/", Platform::TikTok),
        ("kick.com/", Platform::Kick),
    ]
    .into_iter()
    .find(|(d, _)| s.contains(d))
    .map(|(_, p)| p)
}

/// Nom de chaîne tel que la plateforme l'attend, depuis un nom, `#nom` ou
/// une adresse de chaîne.
fn normalize(p: Platform, input: &str) -> Result<String, &'static str> {
    if p == Platform::YouTube {
        return obs_chat::youtube::normalize(input);
    }
    if p == Platform::TikTok {
        let s = input.trim();
        let s = s.rsplit_once('@').map_or(s, |(_, n)| n);
        let s = s.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
        let ok = !s.is_empty() && s.len() <= 24 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._".contains(c));
        return ok.then_some(s).ok_or("un pseudo TikTok (@nom) ou l'adresse du profil");
    }
    let mut s = input.trim().trim_end_matches('/');
    if let Some(i) = s.rfind('/') {
        s = &s[i + 1..];
    }
    let s = s.trim_start_matches(['#', '@']).to_ascii_lowercase();
    if s.is_empty() {
        return Err("nom vide");
    }
    if s.len() > 25 || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("un nom de chaîne n'a que des lettres, des chiffres et _ (25 au plus)");
    }
    Ok(s)
}

struct Line {
    msg: Message,
    deleted: bool,
    /// Arrivée pendant la session (la ligne glisse en place).
    at: Option<Instant>,
}

/// Images des emotes, téléchargées une fois par session.
struct Emotes {
    tex: HashMap<String, Option<TextureHandle>>,
    jobs: Option<Sender<String>>,
    done_tx: Sender<(String, Option<ColorImage>)>,
    done_rx: Receiver<(String, Option<ColorImage>)>,
}

impl Default for Emotes {
    fn default() -> Self {
        let (done_tx, done_rx) = channel();
        Self { tex: HashMap::new(), jobs: None, done_tx, done_rx }
    }
}

fn fetch_image(url: &str) -> Option<ColorImage> {
    let mut resp = ureq::get(url).header("User-Agent", "obs-rs-studio").call().ok()?;
    let bytes = resp.body_mut().with_config().limit(4 << 20).read_to_vec().ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

impl Emotes {
    fn get(&mut self, ctx: &egui::Context, url: String) -> Option<&TextureHandle> {
        if !self.tex.contains_key(&url) {
            let jobs = self.jobs.get_or_insert_with(|| {
                // Trois fils de téléchargement : une rafale d'emotes ne bloque
                // jamais l'interface.
                let (tx, rx) = channel::<String>();
                let rx = Arc::new(Mutex::new(rx));
                for _ in 0..3 {
                    let (rx, done, ctx) = (rx.clone(), self.done_tx.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        loop {
                            let next = rx.lock().map(|r| r.recv());
                            let Ok(Ok(url)) = next else { break };
                            let img = fetch_image(&url);
                            if done.send((url, img)).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                    });
                }
                tx
            });
            let _ = jobs.send(url.clone());
            self.tex.insert(url.clone(), None);
        }
        self.tex.get(&url).and_then(|t| t.as_ref())
    }

    fn poll(&mut self, ctx: &egui::Context) {
        for (url, img) in self.done_rx.try_iter() {
            if let Some(img) = img {
                let t = ctx.load_texture(&url, img, TextureOptions::LINEAR);
                self.tex.insert(url, Some(t));
            }
        }
    }
}

/// Le multi-chat : connexions, messages, événements.
pub struct Chat {
    pub settings: ChatSettings,
    saved: ChatSettings,
    hub: Hub,
    lines: VecDeque<Line>,
    events: VecDeque<Event>,
    /// Arrivée de chaque événement pendant la session (mis en valeur),
    /// alignée sur `events`.
    events_at: VecDeque<Option<Instant>>,
    events_dirty: bool,
    last_save: Instant,
    status: HashMap<Channel, Status>,
    emotes: Emotes,
    ephemeral: bool,
    add_platform: Platform,
    add_name: String,
    add_error: Option<String>,
    search: String,
    event_search: String,
    /// Emotes tierces (7TV, BTTV, FFZ) : globales, puis par chaîne.
    third_global: HashMap<String, String>,
    third_rooms: HashMap<String, HashMap<String, String>>,
    /// Numéro Twitch déjà demandé pour chaque chaîne.
    /// Emotes tierces globales demandées pour les chaînes du site.
    third_asked: bool,
    rooms_asked: HashMap<String, String>,
    third_tx: Sender<(Option<String>, obs_chat::extra::EmoteSet)>,
    third_rx: Receiver<(Option<String>, obs_chat::extra::EmoteSet)>,
    /// Ce qui est arrivé depuis le dernier [`Chat::take_fresh`] (overlays).
    fresh: Vec<Fresh>,
    #[cfg(windows)]
    pages: crate::chat_pages::Pages,
    stats: HashMap<Channel, Stats>,
    stats_at: Option<Instant>,
    /// Services de dons suivis.
    services: Vec<(Service, Arc<AtomicBool>)>,
    /// Fenêtre « Follows et dons » et ses jetons en cours de saisie.
    pub(crate) services_open: bool,
    token_edit: [String; 2],
    /// Chaînes de la personne, liées à son compte du site : on peut y
    /// écrire et y modérer.
    pub(crate) linked: Vec<Channel>,
    /// Connexion au site qui lit ces chaînes ; `None` : pas de compte.
    pub(crate) site_status: Option<Status>,
    pub(crate) actions: crate::chat_actions::Actions,
    write: String,
    /// Où écrire (`None` : sur toutes les chaînes liées).
    write_to: Option<Platform>,
    /// Message dont le menu est ouvert, et où.
    menu: Option<(Message, egui::Pos2)>,
    /// Boîte d'alertes : son état, et ce que l'Activité lui demande.
    pub(crate) alerts: AlertsState,
    pub(crate) alert_ask: Option<AlertAsk>,
}

/// État de la boîte d'alertes, montré dans l'Activité.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct AlertsState {
    /// Le serveur des overlays tourne.
    pub on: bool,
    pub paused: bool,
    pub muted: bool,
}

/// Ce que l'Activité demande à la boîte d'alertes.
#[derive(Clone, Debug)]
pub(crate) enum AlertAsk {
    Replay(Event),
    Pause,
    Skip,
    Mute,
}

/// Chiffres d'une chaîne.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stats {
    pub viewers: Option<u64>,
    pub likes: Option<u64>,
    pub followers: Option<u64>,
}

/// Spectateurs (`None` : hors direct) ou follows d'une chaîne Twitch.
fn twitch_number(what: &str, login: &str) -> Option<u64> {
    let url = format!("https://decapi.me/twitch/{what}/{login}");
    let mut r = ureq::get(url).header("User-Agent", "obs-rs-studio").call().ok()?;
    r.body_mut().with_config().limit(4096).read_to_string().ok()?.trim().parse().ok()
}

/// Ce que le chat envoie aux overlays (alertes et widgets).
#[derive(Clone, Debug)]
pub(crate) enum Fresh {
    Event(Event),
    /// Message, avec ses emotes (Twitch, Kick, 7TV, BTTV, FFZ) en adresses.
    Message {
        msg: Message,
        parts: Vec<Piece>,
    },
    /// Messages supprimés : ceux d'une personne, ou un seul.
    Deleted {
        user_id: Option<String>,
        message_id: Option<String>,
    },
    /// Chat d'une chaîne vidé.
    Cleared {
        channel: String,
    },
}

/// Morceau d'un message pour les overlays.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Piece {
    Text(String),
    Emote { code: String, url: String },
}

/// Emotes tierces connues pour un message.
struct Extra<'a> {
    room: Option<&'a HashMap<String, String>>,
    global: &'a HashMap<String, String>,
}

impl Extra<'_> {
    fn url(&self, word: &str) -> Option<&String> {
        self.room.and_then(|r| r.get(word)).or_else(|| self.global.get(word))
    }
}

impl Chat {
    /// `ephemeral` : rien n'est lu ni écrit sur le disque (captures).
    /// `env` : chaînes imposées (`OBS_RS_CHAT`).
    pub fn new(ephemeral: bool, env: Option<String>) -> Self {
        let mut settings: ChatSettings =
            if ephemeral { ChatSettings::default() } else { load_json("chat.json").unwrap_or_default() };
        if let Some(list) = env {
            settings.channels = parse_channels(&list);
        }
        let events: VecDeque<Event> = if ephemeral {
            VecDeque::new()
        } else {
            load_json::<Vec<Event>>("activite.json").unwrap_or_default().into()
        };
        let (third_tx, third_rx) = channel();
        let mut chat = Self {
            third_global: HashMap::new(),
            third_rooms: HashMap::new(),
            rooms_asked: HashMap::new(),
            third_asked: false,
            third_tx,
            third_rx,
            fresh: Vec::new(),
            #[cfg(windows)]
            pages: Default::default(),
            stats: HashMap::new(),
            stats_at: None,
            services: Vec::new(),
            services_open: false,
            token_edit: Default::default(),
            linked: Vec::new(),
            site_status: None,
            actions: Default::default(),
            write: String::new(),
            write_to: None,
            menu: None,
            alerts: AlertsState::default(),
            alert_ask: None,
            saved: settings.clone(),
            settings,
            hub: Hub::default(),
            lines: VecDeque::new(),
            events_at: events.iter().map(|_| None).collect(),
            events,
            events_dirty: false,
            last_save: Instant::now(),
            status: HashMap::new(),
            emotes: Emotes::default(),
            ephemeral,
            add_platform: Platform::Twitch,
            add_name: String::new(),
            add_error: None,
            search: String::new(),
            event_search: String::new(),
        };
        if !chat.settings.channels.is_empty() {
            chat.fetch_third(None);
        }
        chat.connect();
        for s in Service::ALL {
            chat.connect_service(s);
        }
        chat
    }

    /// Lance le suivi d'un service de dons, s'il a un jeton.
    fn connect_service(&mut self, s: Service) {
        self.stop_service(s);
        let Some(token) = self.settings.token(s) else { return };
        let stop = Arc::new(AtomicBool::new(false));
        obs_chat::socket::spawn(s, token, self.hub.sender(), stop.clone());
        self.services.push((s, stop));
    }

    fn stop_service(&mut self, s: Service) {
        self.services.retain(|(x, stop)| {
            if *x == s {
                stop.store(true, Ordering::Release);
            }
            *x != s
        });
        self.status.remove(&service_channel(s));
    }

    /// Pages des chats YouTube et TikTok, fenêtre « Follows et dons ».
    /// `hwnd` : la fenêtre principale, 0 dans les essais (aucune page).
    pub fn windows(&mut self, ctx: &egui::Context, hwnd: isize) {
        #[cfg(windows)]
        if hwnd != 0 {
            let wanted: Vec<Channel> = self.settings.channels.clone();
            let tx = self.hub.sender();
            self.pages.tick(ctx, &wanted, hwnd, &tx);
            self.pages.window(ctx, &tx);
        }
        #[cfg(not(windows))]
        let _ = hwnd;
        self.services_window(ctx);
    }

    /// Spectateurs de toutes les chaînes suivies en direct.
    pub(crate) fn viewers(&self) -> Option<u64> {
        self.stats.values().filter_map(|s| s.viewers).reduce(|a, b| a + b)
    }

    /// Follows, toutes chaînes confondues.
    pub(crate) fn followers(&self) -> Option<u64> {
        self.stats.values().filter_map(|s| s.followers).reduce(|a, b| a + b)
    }

    /// Chiffres de Twitch, toutes les minutes.
    fn stats_tick(&mut self) {
        if self.ephemeral
            || !self.settings.twitch_stats
            || self.stats_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        self.stats_at = Some(Instant::now());
        let names: Vec<String> =
            self.settings.channels.iter().filter(|c| c.platform == Platform::Twitch).map(|c| c.name.clone()).collect();
        if names.is_empty() {
            return;
        }
        let tx = self.hub.sender();
        std::thread::spawn(move || {
            for n in names {
                let viewers = twitch_number("viewercount", &n);
                let followers = twitch_number("followcount", &n);
                let _ =
                    tx.send(Item::Stats { platform: Platform::Twitch, channel: n, viewers, likes: None, followers });
            }
        });
    }

    /// Télécharge les emotes tierces globales (`None`) ou d'une chaîne.
    fn fetch_third(&mut self, room: Option<(String, String)>) {
        let tx = self.third_tx.clone();
        std::thread::spawn(move || {
            let (key, set) = match room {
                None => (None, obs_chat::extra::global()),
                Some((channel, id)) => (Some(channel), obs_chat::extra::twitch_channel(&id)),
            };
            let _ = tx.send((key, set));
        });
    }

    /// Événements arrivés depuis l'appel précédent.
    pub(crate) fn take_fresh(&mut self) -> Vec<Fresh> {
        std::mem::take(&mut self.fresh)
    }

    /// Cette chaîne est-elle celle de la personne, liée à son compte ?
    pub(crate) fn owns(&self, p: Platform, channel: &str) -> bool {
        let name = channel.trim_start_matches('@').to_lowercase();
        self.linked.iter().any(|c| c.platform == p && c.name == name)
    }

    /// Chaînes liées qui ne sont lues que par le site.
    fn site_only(&self) -> Vec<Channel> {
        if self.site_status.is_none() {
            return Vec::new();
        }
        let read = |c: &Channel| self.settings.channels.iter().any(|f| same(f, c));
        self.linked.iter().filter(|c| !read(c)).cloned().collect()
    }

    fn site_live(&self) -> bool {
        self.site_status == Some(Status::Connected)
    }

    /// Y a-t-il un chat à montrer ?
    fn has_sources(&self) -> bool {
        !self.settings.channels.is_empty()
            || !self.linked.is_empty() && self.site_status.is_some() && (self.site_live() || !self.lines.is_empty())
    }

    /// Ce que le site envoie. Une chaîne que le logiciel lit déjà
    /// lui-même n'est pas montrée deux fois : le site n'ajoute que ses
    /// follows (Twitch ne les annonce pas dans son chat) et ses chiffres.
    pub(crate) fn apply_site(&mut self, item: Item) {
        let c = match &item {
            Item::Message(m) => Channel { platform: m.platform, name: m.channel.clone() },
            Item::Event(e) => Channel { platform: e.platform, name: e.channel.clone() },
            Item::Deleted { platform, channel, .. }
            | Item::Cleared { platform, channel }
            | Item::Stats { platform, channel, .. } => Channel { platform: *platform, name: channel.clone() },
            Item::Status { .. } | Item::Room { .. } => return,
        };
        let here = self.settings.channels.iter().find(|f| same(f, &c));
        let read = here.is_some_and(|f| self.status.get(f) == Some(&Status::Connected));
        match item {
            Item::Event(e) if !read || e.kind == EventKind::Follow => self.apply(Item::Event(e)),
            Item::Stats { platform, viewers, likes, followers, .. } => {
                let channel = here.map_or(c.name, |f| f.name.clone());
                self.apply(Item::Stats { platform, channel, viewers, likes, followers });
            }
            i if !read => {
                // Emotes 7TV, BTTV et FFZ, si aucune chaîne suivie ne les
                // a déjà fait charger.
                if self.third_global.is_empty() && self.settings.channels.is_empty() && !self.third_asked {
                    self.third_asked = true;
                    if !self.ephemeral {
                        self.fetch_third(None);
                    }
                }
                self.apply(i);
            }
            _ => {}
        }
    }

    /// Message qui n'est affiché qu'ici et sur les overlays (le bot).
    pub(crate) fn say_local(&mut self, platform: Platform, channel: &str, user: &str, text: &str) {
        self.apply(Item::Message(Message {
            platform,
            channel: channel.to_owned(),
            id: String::new(),
            user_id: String::new(),
            user: user.to_owned(),
            color: None,
            badges: Vec::new(),
            parts: vec![Part::Text(text.to_owned())],
            bits: 0,
            time: SystemTime::now(),
        }));
    }

    /// Tests : une chaîne suivie, sans connexion (le hub n'est pas prévenu).
    #[cfg(test)]
    pub(crate) fn follow_offline(&mut self, name: &str) {
        self.settings.channels.push(Channel { platform: Platform::Twitch, name: name.into() });
    }

    /// Suit une chaîne, si ce n'est pas déjà fait ; faux si son nom ne va
    /// pas ou si sa plateforme ne se lit pas.
    pub(crate) fn follow(&mut self, platform: Platform, name: &str) -> bool {
        let Ok(name) = normalize(platform, name) else { return false };
        if available(platform).is_err() {
            return false;
        }
        let c = Channel { platform, name };
        if !self.settings.channels.contains(&c) {
            if self.settings.channels.is_empty() {
                self.fetch_third(None);
            }
            self.settings.channels.push(c);
            self.connect();
        }
        true
    }

    fn connect(&mut self) {
        let wanted: Vec<Channel> =
            self.settings.channels.iter().filter(|c| available(c.platform).is_ok()).cloned().collect();
        let services = Service::ALL.map(service_channel);
        self.status.retain(|c, _| wanted.contains(c) || services.contains(c));
        self.stats.retain(|c, _| wanted.contains(c));
        self.stats_at = None;
        self.hub.set_channels(&wanted);
    }

    /// À chaque image : ce qui est arrivé, puis l'enregistrement.
    pub fn poll(&mut self, ctx: &egui::Context) {
        for item in self.hub.drain() {
            self.apply(item);
        }
        self.stats_tick();
        self.emotes.poll(ctx);
        for (key, set) in self.third_rx.try_iter() {
            let map = match key {
                None => &mut self.third_global,
                Some(c) => self.third_rooms.entry(c).or_default(),
            };
            map.extend(set);
        }
        if self.ephemeral {
            return;
        }
        if self.settings != self.saved {
            save_json("chat.json", &self.settings);
            self.saved = self.settings.clone();
        }
        if self.events_dirty && self.last_save.elapsed() > Duration::from_secs(2) {
            self.save_events();
        }
    }

    fn save_events(&mut self) {
        let list: Vec<&Event> = self.events.iter().collect();
        save_json("activite.json", &list);
        self.events_dirty = false;
        self.last_save = Instant::now();
    }

    /// Le message en texte et emotes : celles de la plateforme, puis les
    /// mots qui sont des emotes 7TV, BTTV ou FFZ de la chaîne ou globales.
    fn pieces(&self, m: &Message) -> Vec<Piece> {
        let extra = Extra { room: self.third_rooms.get(&m.channel), global: &self.third_global };
        let mut out = Vec::new();
        let mut run = String::new();
        let flush = |run: &mut String, out: &mut Vec<Piece>| {
            if !run.is_empty() {
                out.push(Piece::Text(std::mem::take(run)));
            }
        };
        for part in &m.parts {
            match part {
                Part::Text(t) => {
                    for (i, word) in t.split(' ').enumerate() {
                        if i > 0 {
                            run.push(' ');
                        }
                        match extra.url(word) {
                            Some(u) if !word.is_empty() => {
                                flush(&mut run, &mut out);
                                out.push(Piece::Emote { code: word.to_owned(), url: u.clone() });
                            }
                            _ => run.push_str(word),
                        }
                    }
                }
                Part::Emote { id, code } => {
                    flush(&mut run, &mut out);
                    out.push(Piece::Emote { code: code.clone(), url: m.platform.emote_url(id) });
                }
            }
        }
        flush(&mut run, &mut out);
        out
    }

    /// Les événements gardés (activité), du plus ancien au plus récent.
    pub(crate) fn events(&self) -> impl DoubleEndedIterator<Item = &Event> {
        self.events.iter()
    }

    pub(crate) fn apply(&mut self, item: Item) {
        match item {
            Item::Message(msg) => {
                let parts = self.pieces(&msg);
                self.fresh.push(Fresh::Message { msg: msg.clone(), parts });
                self.lines.push_back(Line { msg, deleted: false, at: Some(Instant::now()) });
                while self.lines.len() > MAX_MESSAGES {
                    self.lines.pop_front();
                }
            }
            Item::Event(e) => {
                // Le site suit déjà la chaîne Kick : StreamElements, qui ne
                // dit pas laquelle, répéterait.
                if e.platform == Platform::Kick
                    && e.channel == Platform::Kick.label()
                    && self.site_live()
                    && self.linked.iter().any(|c| c.platform == Platform::Kick)
                {
                    return;
                }
                // StreamElements et Streamlabs annoncent le même follow.
                if e.kind == EventKind::Follow
                    && self.events.iter().rev().take(30).any(|x| {
                        x.kind == EventKind::Follow
                            && x.user.eq_ignore_ascii_case(&e.user)
                            && e.time.duration_since(x.time).is_ok_and(|d| d < Duration::from_secs(300))
                    })
                {
                    return;
                }
                self.fresh.push(Fresh::Event(e.clone()));
                self.events.push_back(e);
                self.events_at.push_back(Some(Instant::now()));
                while self.events.len() > MAX_EVENTS {
                    self.events.pop_front();
                    self.events_at.pop_front();
                }
                self.events_dirty = true;
            }
            Item::Deleted { platform, channel, user_id, message_id } => {
                self.fresh.push(Fresh::Deleted { user_id: user_id.clone(), message_id: message_id.clone() });
                for l in &mut self.lines {
                    let m = &l.msg;
                    if m.platform == platform
                        && m.channel == channel
                        && (user_id.as_deref() == Some(m.user_id.as_str())
                            || message_id.as_deref() == Some(m.id.as_str()))
                    {
                        l.deleted = true;
                    }
                }
            }
            Item::Cleared { platform, channel } => {
                self.fresh.push(Fresh::Cleared { channel: channel.clone() });
                for l in &mut self.lines {
                    if l.msg.platform == platform && l.msg.channel == channel {
                        l.deleted = true;
                    }
                }
            }
            Item::Status { platform, channel, status } => {
                let c = Channel { platform, name: channel };
                if self.status.get(&c) != Some(&status) {
                    log::info!("Chat {} '{}': {}", platform.label(), c.name, short_status(Some(&status)));
                }
                if platform.by_page() && status != Status::Connected {
                    self.stats.remove(&c);
                }
                self.status.insert(c, status);
            }
            Item::Stats { platform, channel, viewers, likes, followers } => {
                let s = self.stats.entry(Channel { platform, name: channel }).or_default();
                // Twitch rend tout à la fois : pas de spectateurs, pas de direct.
                s.viewers = if platform == Platform::Twitch { viewers } else { viewers.or(s.viewers) };
                s.likes = likes.or(s.likes);
                s.followers = followers.or(s.followers);
            }
            Item::Room { platform: Platform::Twitch, channel, id } => {
                if self.rooms_asked.get(&channel) != Some(&id) {
                    self.rooms_asked.insert(channel.clone(), id.clone());
                    self.fetch_third(Some((channel, id)));
                }
            }
            Item::Room { .. } => {}
        }
    }

    fn add_channel(&mut self) {
        if let Some(p) = platform_of(&self.add_name) {
            self.add_platform = p;
        }
        if let Err(e) = available(self.add_platform) {
            self.add_error = Some(e.to_owned());
            return;
        }
        let name = match normalize(self.add_platform, &self.add_name) {
            Ok(n) => n,
            Err(e) => {
                self.add_error = Some(e.to_owned());
                return;
            }
        };
        let c = Channel { platform: self.add_platform, name };
        if self.settings.channels.contains(&c) {
            self.add_error = Some("cette chaîne est déjà suivie".into());
            return;
        }
        if self.settings.channels.is_empty() {
            self.fetch_third(None);
        }
        self.settings.channels.push(c);
        self.add_name.clear();
        self.add_error = None;
        self.connect();
    }

    fn remove_channel(&mut self, c: &Channel) {
        self.settings.channels.retain(|x| x != c);
        self.connect();
    }

    // ---------------------------------------------------------------- Chat

    pub fn chat_ui(&mut self, ui: &mut egui::Ui) {
        let (mut body, mut bar, full) = split_toolbar(ui, "chat");
        // Chaînes liées : une ligne pour écrire, au-dessus de la barre.
        let sources = self.has_sources();
        if !self.linked.is_empty() && sources {
            let r = body.max_rect();
            let (top, bottom) = r.split_top_bottom_at_y(r.bottom() - 28.0);
            let mut row = body.new_child(
                egui::UiBuilder::new()
                    .id_salt("chat-ecrire")
                    .max_rect(bottom)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            self.write_row(&mut row);
            body = body.new_child(
                egui::UiBuilder::new().id_salt("chat-messages").max_rect(top.with_max_y(top.bottom() - 4.0)),
            );
        }
        if !sources {
            // Le formulaire d'ajout directement dans le bloc vide : pas de
            // menu à trouver pour commencer.
            egui::ScrollArea::vertical().id_salt("chat-vide").auto_shrink(false).show(&mut body, |ui| {
                empty(
                    ui,
                    icon::CHATS_CIRCLE,
                    "Aucune chaîne suivie",
                    "Suivez une chaîne : son chat s'affiche ici en direct, sans compte.",
                );
                ui.add_space(12.0);
                // Colonne centrée de 300 px au plus.
                let w = ui.available_width().min(300.0);
                let pad = ((ui.available_width() - w) / 2.0).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        egui::Frame::new().fill(SECTION()).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
                            ui.set_width(w - 20.0);
                            self.add_form(ui);
                        });
                    });
                });
            });
        } else {
            body.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text(format!("{}  Rechercher un pseudo ou un message", icon::MAGNIFYING_GLASS))
                    .desired_width(f32::INFINITY),
            );
            body.add_space(4.0);
            self.page_notice(&mut body);
            self.refusal(&mut body);
            let many = self.settings.channels.len() + self.site_only().len() > 1;
            let Chat { lines, settings, emotes, search, third_global, third_rooms, .. } = self;
            let needle = search.trim().to_lowercase();
            // Clic droit sur un message : son menu.
            let click = body
                .input(|i| i.pointer.secondary_clicked().then(|| i.pointer.interact_pos()).flatten())
                .filter(|p| body.ctx().layer_id_at(*p) == Some(body.layer_id()));
            let mut menu = None;
            let mut shown = 0;
            egui::ScrollArea::vertical().id_salt("chat").stick_to_bottom(true).auto_shrink(false).show(
                &mut body,
                |ui| {
                    for l in lines.iter().filter(|l| {
                        needle.is_empty()
                            || l.msg.user.to_lowercase().contains(&needle)
                            || l.msg.text().to_lowercase().contains(&needle)
                    }) {
                        let extra = Extra { room: third_rooms.get(&l.msg.channel), global: third_global };
                        let (offset, opacity) = crate::motion::arrival(l.at.map(|t| t.elapsed().as_secs_f32()));
                        let (_, rect) = crate::motion::shifted_rect(ui, offset, opacity, |ui| {
                            // Ce que les gens écrivent n'est jamais traduit.
                            egui::translate::untranslated(|| message_row(ui, l, settings, emotes, &extra, many))
                        });
                        if let Some(p) = click
                            && rect.y_range().contains(p.y)
                            && ui.clip_rect().contains(p)
                        {
                            menu = Some((l.msg.clone(), p));
                        }
                        shown += 1;
                    }
                    if shown == 0 {
                        let text = if needle.is_empty() {
                            "En attente de messages…"
                        } else {
                            "Aucun message ne correspond."
                        };
                        ui.label(RichText::new(text).font(chat_font(13.0)).color(CHAT_MUTED()));
                    }
                },
            );
            if menu.is_some() {
                self.menu = menu;
            }
            self.message_menu(&body);
        }

        // Barre d'outils du bas, comme celle du mixeur : état des connexions,
        // menus Chaînes et Options.
        let by_site = self.site_only();
        let total = self.settings.channels.len() + by_site.len();
        let states = || {
            let here = self.settings.channels.iter().filter_map(|c| self.status.get(c));
            here.chain(by_site.iter().filter_map(|_| self.site_status.as_ref()))
        };
        let live = states().filter(|s| **s == Status::Connected).count();
        let broken = states().any(|s| matches!(s, Status::Retrying(_) | Status::Refused(_)));
        let (dot, text) = match total {
            0 => (ICON(), "aucune chaîne".to_owned()),
            n => (
                if broken {
                    WARNING()
                } else if live == n {
                    METER_GREEN()
                } else {
                    INFO()
                },
                // Court : le bloc est étroit, et les spectateurs suivent.
                if live == n {
                    format!("{n} chaîne{}", if n > 1 { "s" } else { "" })
                } else {
                    format!("{live} sur {n} en ligne")
                },
            ),
        };
        let (r, _) = bar.allocate_exact_size(Vec2::new(8.0, 8.0), Sense::hover());
        bar.painter().circle_filled(r.center(), 3.5, dot);
        // Le bloc est étroit : les spectateurs remplacent le compte des
        // chaînes quand tout va bien.
        let (shown, tip) = match self.viewers() {
            Some(n) if live == total => {
                (format!("{}  {}", icon::EYE, thousands(n)), format!("Spectateurs, toutes plateformes · {text}"))
            }
            _ => (text.clone(), text),
        };
        bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let opts = ui.add(egui::Button::new(RichText::new(format!("Options  {}", icon::CARET_DOWN)).small()));
            egui::Popup::menu(&opts)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| self.chat_options(ui));
            let chans = ui.add(egui::Button::new(RichText::new(format!("Chaînes  {}", icon::CARET_DOWN)).small()));
            egui::Popup::menu(&chans)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| self.channels_menu(ui));
            // Le texte prend la place qui reste entre le point et les menus.
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let l = egui::Label::new(RichText::new(shown).small().color(ICON())).truncate();
                ui.add(l).on_hover_text(tip);
            });
        });
        ui.allocate_rect(full, Sense::hover());
    }

    /// Les derniers messages, sans barre ni champ (affichage en jeu).
    pub(crate) fn compact_ui(&mut self, ui: &mut egui::Ui, size: f32) {
        let mut s = self.settings.clone();
        s.text_size = size;
        let many = self.settings.channels.len() + self.site_only().len() > 1;
        let Chat { lines, emotes, third_global, third_rooms, .. } = self;
        egui::ScrollArea::vertical()
            .id_salt("chat-compact")
            .stick_to_bottom(true)
            .auto_shrink(false)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                let skip = lines.len().saturating_sub(80);
                let mut any = false;
                for l in lines.iter().skip(skip).filter(|l| !l.deleted) {
                    any = true;
                    let extra = Extra { room: third_rooms.get(&l.msg.channel), global: third_global };
                    egui::translate::untranslated(|| message_row(ui, l, &s, emotes, &extra, many));
                }
                if !any {
                    ui.label(RichText::new("En attente de messages…").font(chat_font(size)).color(CHAT_MUTED()));
                }
            });
    }

    /// Ligne pour écrire dans le chat.
    fn write_row(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 4.0;
        if self.linked.len() > 1 {
            let text = self.write_to.map_or("Partout", Platform::label);
            let r = egui::ComboBox::from_id_salt("chat-vers").width(80.0).selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.write_to, None, "Partout");
                for c in &self.linked {
                    ui.selectable_value(&mut self.write_to, Some(c.platform), c.platform.label());
                }
            });
            r.response.on_hover_text("Où envoyer le message");
        }
        let w = (ui.available_width() - 32.0).max(40.0);
        let te = ui.add(
            egui::TextEdit::singleline(&mut self.write)
                .hint_text("Écrire dans le chat")
                .char_limit(450)
                .desired_width(w),
        );
        te.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Écrire dans le chat"));
        let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let b = icon_button(ui, icon::PAPER_PLANE_RIGHT, ICON(), "Envoyer");
        let text = self.write.trim().to_owned();
        if (enter || b.clicked()) && !text.is_empty() {
            for c in self.linked.iter().filter(|c| self.write_to.is_none_or(|p| p == c.platform)) {
                self.actions.push(Action::Send { platform: c.platform, text: text.clone() });
            }
            self.write.clear();
            te.request_focus();
        }
    }

    /// Dernier refus du site, jusqu'à ce qu'on le ferme.
    fn refusal(&mut self, ui: &mut egui::Ui) {
        let Some(e) = self.actions.error.clone() else { return };
        ui.horizontal(|ui| {
            if icon_button(ui, icon::X, ICON(), "Fermer").clicked() {
                self.actions.error = None;
            }
            ui.add(egui::Label::new(RichText::new(e).small().color(WARNING())).wrap());
        });
    }

    /// Menu d'un message : copier, et modérer sur sa propre chaîne.
    fn message_menu(&mut self, ui: &egui::Ui) {
        let Some((m, pos)) = self.menu.clone() else { return };
        let mut open = true;
        let own = self.owns(m.platform, &m.channel);
        let mut act = None;
        egui::Popup::new(ui.scope_id().with("menu-message"), ui.ctx().clone(), pos, ui.layer_id())
            .kind(egui::PopupKind::Menu)
            .layout(Layout::top_down_justified(Align::Min))
            .style(egui::containers::menu::menu_style)
            .open_bool(&mut open)
            .show(|ui| {
                ui.set_min_width(190.0);
                ui.label(RichText::new(&m.user).small().color(ICON()));
                if ui.button("Copier le message").clicked() {
                    ui.ctx().copy_text(m.text());
                }
                if ui.button("Copier le pseudo").clicked() {
                    ui.ctx().copy_text(m.user.clone());
                }
                ui.separator();
                if !own || m.user_id.is_empty() {
                    ui.label(RichText::new("Modérer : seulement sur vos chaînes liées").small().color(ICON()));
                    return;
                }
                let platform = m.platform;
                let user = || m.user_id.clone();
                if ui.button("Supprimer le message").clicked() {
                    act = Some(Action::Delete { platform, message_id: m.id.clone() });
                }
                for (label, secs) in [("1 minute", 60), ("10 minutes", 600), ("1 heure", 3600)] {
                    if ui.button(format!("Sourdine {label}")).clicked() {
                        act = Some(Action::Ban { platform, user_id: user(), seconds: Some(secs) });
                    }
                }
                if ui.button(RichText::new("Bannir").color(WARNING())).clicked() {
                    act = Some(Action::Ban { platform, user_id: user(), seconds: None });
                }
                if ui.button("Lever la sanction").clicked() {
                    act = Some(Action::Unban { platform, user_id: user() });
                }
            });
        if let Some(a) = act {
            self.actions.push(a);
        }
        if !open {
            self.menu = None;
        }
    }

    /// Modes du chat d'une chaîne liée (Options du bloc).
    fn modes_menu(&mut self, ui: &mut egui::Ui) {
        if self.linked.is_empty() {
            return;
        }
        ui.separator();
        ui.label(RichText::new("Modération").small().color(ICON()));
        let mut act = None;
        for c in &self.linked {
            let platform = c.platform;
            ui.menu_button(format!("{}  {}", platform_glyph(platform), platform.label()), |ui| {
                let mut set = |mode, value| act = Some(Action::Mode { platform, mode, value });
                ui.menu_button("Mode lent", |ui| {
                    for s in [5, 10, 30, 60, 120] {
                        if ui.button(format!("{s} secondes")).clicked() {
                            set(Mode::Slow, s);
                        }
                    }
                    if ui.button("Désactiver").clicked() {
                        set(Mode::Slow, 0);
                    }
                });
                for (label, mode) in [
                    ("Follows seulement", Mode::Followers),
                    ("Abonnés seulement", Mode::Subs),
                    ("Emotes seulement", Mode::Emotes),
                ] {
                    ui.menu_button(label, |ui| {
                        if ui.button("Activer").clicked() {
                            set(mode, 1);
                        }
                        if ui.button("Désactiver").clicked() {
                            set(mode, 0);
                        }
                    });
                }
                ui.separator();
                if ui.button("Vider le chat pour tout le monde").clicked() {
                    act = Some(Action::Clear { platform });
                }
            });
        }
        if let Some(a) = act {
            self.actions.push(a);
        }
    }

    /// Bandeau d'une page qui attend une réponse (cookies de YouTube,
    /// vérification de TikTok), avec le bouton qui l'ouvre.
    fn page_notice(&mut self, ui: &mut egui::Ui) {
        let Some((c, why)) = self.settings.channels.iter().find_map(|c| match self.status.get(c) {
            Some(Status::Refused(why)) if c.platform.by_page() => Some((c.clone(), why.clone())),
            _ => None,
        }) else {
            return;
        };
        egui::Frame::new().fill(SECTION()).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(platform_glyph(c.platform)).color(platform_color(c.platform)));
                ui.label(RichText::new(format!("{} : {why}", c.name)).small().color(CHAT_TEXT()));
            });
            if ui.button(format!("{}  Ouvrir la page", icon::APP_WINDOW)).clicked() {
                #[cfg(windows)]
                {
                    self.pages.open = Some(c.clone());
                }
            }
        });
        ui.add_space(4.0);
    }

    /// Les chaînes suivies, avec leur état, puis l'ajout d'une chaîne.
    fn channels_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(300.0);
        let mut remove = None;
        let mut page = None;
        if !self.settings.channels.is_empty() {
            ui.label(RichText::new("Chaînes suivies").small().color(ICON()));
            for c in &self.settings.channels {
                let (dot, text) = status_text(self.status.get(c));
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, dot);
                    ui.label(RichText::new(platform_glyph(c.platform)).color(platform_color(c.platform)));
                    ui.label(RichText::new(&c.name).color(TITLE())).on_hover_text(&text);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::TRASH, ICON(), "Ne plus suivre").clicked() {
                            remove = Some(c.clone());
                        }
                        if c.platform.by_page()
                            && icon_button(ui, icon::APP_WINDOW, ICON(), "Ouvrir la page lue par le Chat").clicked()
                        {
                            page = Some(c.clone());
                            ui.close();
                        }
                        if let Some(n) = self.stats.get(c).and_then(|s| s.viewers) {
                            ui.label(RichText::new(format!("{}  {}", icon::EYE, thousands(n))).small().color(ICON()))
                                .on_hover_text(stats_text(&self.stats[c]));
                        }
                        ui.label(RichText::new(short_status(self.status.get(c))).small().color(dot))
                            .on_hover_text(&text);
                    });
                });
            }
            ui.separator();
        }
        if let Some(c) = remove {
            self.remove_channel(&c);
        }
        #[cfg(windows)]
        if page.is_some() {
            self.pages.open = page;
        }
        #[cfg(not(windows))]
        let _ = page;
        let by_site = self.site_only();
        if !by_site.is_empty() {
            let (dot, text) = status_text(self.site_status.as_ref());
            ui.label(RichText::new("Par votre compte du site").small().color(ICON()));
            for c in &by_site {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, dot);
                    ui.label(RichText::new(platform_glyph(c.platform)).color(platform_color(c.platform)));
                    egui::translate::untranslated(|| ui.label(RichText::new(&c.name).color(TITLE())))
                        .on_hover_text(&text);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(short_status(self.site_status.as_ref())).small().color(dot))
                            .on_hover_text(&text);
                    });
                });
            }
            ui.separator();
        }
        self.add_form(ui);
        ui.separator();
        self.services_button(ui);
    }

    /// Bouton qui ouvre « Follows et dons ».
    fn services_button(&mut self, ui: &mut egui::Ui) {
        if ui.button(format!("{}  Follows et dons…", icon::HAND_HEART)).clicked() {
            self.services_open = true;
            ui.close();
        }
    }

    /// Fenêtre « Follows et dons » : jetons de StreamElements et de
    /// Streamlabs.
    fn services_window(&mut self, ctx: &egui::Context) {
        if !self.services_open {
            return;
        }
        let mut open = true;
        crate::fenetre::Window::new("Follows et dons")
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Reliez le service que vous utilisez déjà : vos follows et vos dons arrivent dans l'Activité, \
                     les alertes et les widgets. Le jeton est chiffré pour votre session Windows.",
                    )
                    .small()
                    .color(ICON()),
                );
                for (i, s) in Service::ALL.into_iter().enumerate() {
                    ui.add_space(10.0);
                    egui::Frame::new().fill(SECTION()).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let linked = !self.settings.token_field(s).is_empty();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(s.label()).font(medium(14.0)).color(TITLE()));
                            if linked {
                                let st = self.status.get(&service_channel(s));
                                let (dot, text) = status_text(st);
                                ui.label(RichText::new(short_status(st)).small().color(dot)).on_hover_text(text);
                            }
                        });
                        let (page, help) = match s {
                            Service::StreamElements => (
                                "https://streamelements.com/dashboard/account/channels",
                                "Sur cette page, « Show secrets » affiche le « JWT Token » de votre chaîne.",
                            ),
                            Service::Streamlabs => (
                                "https://streamlabs.com/dashboard#/settings/api-settings",
                                "Sur cette page, onglet « API Tokens », « Your Socket API Token ».",
                            ),
                        };
                        if linked {
                            if ui.button("Déconnecter").clicked() {
                                self.settings.set_token(s, "");
                                self.stop_service(s);
                            }
                            return;
                        }
                        ui.label(RichText::new(help).small().color(ICON()));
                        ui.hyperlink_to(
                            RichText::new(format!("{}  Ouvrir cette page", icon::ARROW_SQUARE_OUT)).small(),
                            page,
                        );
                        ui.horizontal(|ui| {
                            let te = ui.add(
                                egui::TextEdit::singleline(&mut self.token_edit[i])
                                    .password(true)
                                    .hint_text("Jeton")
                                    .desired_width(280.0),
                            );
                            te.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::PasswordInput,
                                    true,
                                    format!("Jeton {}", s.label()),
                                )
                            });
                            let token = self.token_edit[i].trim().to_owned();
                            let b = ui.add_enabled(!token.is_empty(), egui::Button::new("Connecter"));
                            if b.clicked() {
                                self.settings.set_token(s, &token);
                                self.token_edit[i].clear();
                                self.connect_service(s);
                            }
                        });
                    });
                }
            });
        if !open {
            self.services_open = false;
            self.token_edit = Default::default();
        }
    }

    fn add_form(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Suivre une chaîne").small().color(ICON()));
        ui.horizontal_wrapped(|ui| {
            for p in Platform::ALL {
                let ok = available(p);
                let r = ui.add_enabled(
                    ok.is_ok(),
                    egui::Button::selectable(self.add_platform == p, format!("{}  {}", platform_glyph(p), p.label())),
                );
                match ok {
                    Err(why) => {
                        r.on_disabled_hover_text(why);
                    }
                    Ok(()) => {
                        if r.clicked() {
                            self.add_platform = p;
                        }
                    }
                }
            }
        });
        ui.add_space(4.0);
        let hint = match self.add_platform {
            Platform::YouTube => "@zerator ou l'adresse du direct",
            Platform::TikTok => "@pseudo",
            _ => "zerator",
        };
        let lbl = ui.label(RichText::new("Chaîne (nom ou adresse)").small().color(ICON()));
        let te = ui
            .add(
                egui::TextEdit::singleline(&mut self.add_name)
                    .hint_text(hint)
                    .desired_width(ui.available_width().min(260.0)),
            )
            .labelled_by(lbl.id);
        let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let b = ui.add_enabled(!self.add_name.trim().is_empty(), egui::Button::new("Suivre cette chaîne"));
        if b.clicked() || enter {
            self.add_channel();
        }
        if let Some(e) = &self.add_error {
            ui.label(RichText::new(e).small().color(WARNING()));
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Lecture sans compte : messages, abonnements, Super Chats, cadeaux, raids et bits. Les follows \
                 Twitch et les dons viennent de StreamElements ou de Streamlabs.",
            )
            .small()
            .color(ICON()),
        );
    }

    fn chat_options(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(230.0);
        let s = &mut self.settings;
        ui.checkbox(&mut s.show_time, "Heure des messages");
        ui.checkbox(&mut s.show_platform, "Plateforme et chaîne");
        ui.checkbox(&mut s.show_badges, "Badges");
        ui.checkbox(&mut s.show_emotes, "Emotes en images");
        ui.checkbox(&mut s.twitch_stats, "Spectateurs et follows Twitch").on_hover_text(
            "Lus chaque minute sur decapi.me, un service public : seul le nom de la chaîne y est envoyé",
        );
        ui.horizontal(|ui| {
            ui.label("Taille du texte");
            ui.add(egui::Slider::new(&mut s.text_size, 11.0..=20.0).step_by(1.0).suffix(" px"));
        });
        ui.separator();
        if ui.add(egui::Button::new(format!("{}  Vider le chat", icon::TRASH)).frame(false)).clicked() {
            self.lines.clear();
            ui.close();
        }
        self.modes_menu(ui);
    }

    // ------------------------------------------------------------ Activité

    pub fn events_ui(&mut self, ui: &mut egui::Ui) {
        let (mut body, mut bar, full) = split_toolbar(ui, "activite");
        // La recherche n'apparaît que s'il y a quelque chose à chercher.
        if !self.events.is_empty() {
            body.add(
                egui::TextEdit::singleline(&mut self.event_search)
                    .hint_text(format!("{}  Rechercher un pseudo ou un message", icon::MAGNIFYING_GLASS))
                    .desired_width(f32::INFINITY),
            );
            body.add_space(4.0);
        }
        let needle = self.event_search.trim().to_lowercase();
        let hidden = &self.settings.hidden;
        let list: Vec<(&Event, Option<f32>)> = self
            .events
            .iter()
            .zip(self.events_at.iter().map(|t| t.map(|t| t.elapsed().as_secs_f32())))
            .rev()
            .filter(|(e, _)| !hidden.contains(&e.kind.family()))
            .filter(|(e, _)| {
                needle.is_empty()
                    || e.user.to_lowercase().contains(&needle)
                    || e.message.to_lowercase().contains(&needle)
                    || describe(&e.kind).to_lowercase().contains(&needle)
                    || {
                        let (l, d) = event_label(e);
                        format!("{l} {}", d.unwrap_or_default()).to_lowercase().contains(&needle)
                    }
            })
            .collect();
        let shown = list.len();
        let alerts = self.alerts;
        let mut ask = None;
        if list.is_empty() {
            let (title, text) = if self.events.is_empty() {
                (
                    "Aucun événement pour l'instant",
                    "Follows, abonnements, dons, cadeaux, bits et raids des chaînes suivies dans le bloc Chat \
                     arrivent ici en direct et restent d'une session à l'autre.",
                )
            } else {
                ("Aucun événement ne correspond", "Les filtres ou la recherche masquent tout.")
            };
            empty(&mut body, icon::BELL_RINGING, title, text);
        } else {
            egui::ScrollArea::vertical().id_salt("activite").auto_shrink(false).show(&mut body, |ui| {
                for (e, age) in list {
                    let (offset, opacity) = crate::motion::arrival(age);
                    crate::motion::shifted(ui, offset, opacity, |ui| {
                        if event_row(ui, e, age, alerts.on) {
                            ask = Some(AlertAsk::Replay(e.clone()));
                        }
                    });
                }
            });
        }

        // Barre d'outils du bas : compte, menu Filtres, corbeille.
        let total = self.events.len();
        let count = if shown == total {
            format!("{total} événement{}", if total > 1 { "s" } else { "" })
        } else {
            format!("{shown} sur {total} événements")
        };
        let mut clear = false;
        bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = ui.add_enabled_ui(total > 0, |ui| icon_button(ui, icon::TRASH, ICON(), "Effacer l'historique"));
            clear = r.inner.clicked();
            let hidden_n = self.settings.hidden.len();
            let label = if hidden_n == 0 {
                format!("Filtres  {}", icon::CARET_DOWN)
            } else {
                format!("Filtres ({})  {}", EventFamily::ALL.len() - hidden_n, icon::CARET_DOWN)
            };
            let f = ui.add(egui::Button::new(RichText::new(label).small()));
            egui::Popup::menu(&f)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| self.events_filters(ui));
            if alerts.on {
                let (g, c, tip) = if alerts.muted {
                    (icon::SPEAKER_SLASH, WARNING(), "Remettre le son des alertes")
                } else {
                    (icon::SPEAKER_HIGH, ICON(), "Couper le son des alertes")
                };
                if icon_button(ui, g, c, tip).clicked() {
                    ask = Some(AlertAsk::Mute);
                }
                if icon_button(ui, icon::SKIP_FORWARD, ICON(), "Passer l'alerte en cours").clicked() {
                    ask = Some(AlertAsk::Skip);
                }
                let (g, c, tip) = if alerts.paused {
                    (icon::PLAY, WARNING(), "Reprendre les alertes")
                } else {
                    (icon::PAUSE, ICON(), "Mettre les alertes en pause")
                };
                if icon_button(ui, g, c, tip).clicked() {
                    ask = Some(AlertAsk::Pause);
                }
            }
            // Le compte prend la place qui reste.
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(count).small().color(ICON())).truncate());
            });
        });
        if ask.is_some() {
            self.alert_ask = ask;
        }
        if clear {
            self.events.clear();
            self.events_at.clear();
            self.events_dirty = true;
        }
        ui.allocate_rect(full, Sense::hover());
    }

    fn events_filters(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(240.0);
        ui.label(RichText::new("Afficher").small().color(ICON()));
        for f in EventFamily::ALL {
            let n = self.events.iter().filter(|e| e.kind.family() == f).count();
            let mut on = !self.settings.hidden.contains(&f);
            ui.horizontal(|ui| {
                if ui.checkbox(&mut on, format!("{}  {}", family_glyph(f), f.label())).changed() {
                    if on {
                        self.settings.hidden.retain(|x| *x != f);
                    } else {
                        self.settings.hidden.push(f);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(n.to_string()).small().color(ICON()));
                });
            });
        }
        ui.separator();
        if ui.add_enabled(!self.settings.hidden.is_empty(), egui::Button::new("Tout afficher").frame(false)).clicked() {
            self.settings.hidden.clear();
        }
        ui.separator();
        self.services_button(ui);
    }
}

/// Corps du bloc et barre d'outils du bas (30 px, liseré au-dessus), comme
/// le mixeur d'OBS.
fn split_toolbar(ui: &mut egui::Ui, id: &str) -> (egui::Ui, egui::Ui, egui::Rect) {
    let bar_h = 30.0;
    let full = ui.available_rect_before_wrap();
    let body_rect = egui::Rect::from_min_max(full.min, egui::pos2(full.right(), full.bottom() - bar_h));
    // Fond noir du chat de Twitch : le texte et les emotes ressortent mieux.
    ui.painter().rect_filled(body_rect, 0.0, CHAT_BG());
    let body = ui.new_child(egui::UiBuilder::new().id_salt((id, "corps")).max_rect(body_rect.shrink(6.0)));
    let bar_rect = egui::Rect::from_min_max(egui::pos2(full.left(), body_rect.bottom()), full.max);
    ui.painter().line_segment([bar_rect.left_top(), bar_rect.right_top()], Stroke::new(1.0, BORDER()));
    let bar = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((id, "outils"))
            .max_rect(bar_rect.shrink2(Vec2::new(6.0, 2.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    (body, bar, full)
}

/// Même chaîne ? Une chaîne YouTube peut être suivie par l'adresse d'un
/// direct ou son identifiant, sans que son nom soit connu.
fn same(followed: &Channel, linked: &Channel) -> bool {
    let name = |c: &Channel| c.name.trim_start_matches('@').to_lowercase();
    followed.platform == linked.platform
        && (name(followed) == name(linked) || followed.platform == Platform::YouTube && !followed.name.starts_with('@'))
}

impl Drop for Chat {
    fn drop(&mut self) {
        for (_, stop) in &self.services {
            stop.store(true, Ordering::Release);
        }
        if self.events_dirty && !self.ephemeral {
            self.save_events();
        }
    }
}

/// Nom sous lequel un service de dons donne son état.
fn service_channel(s: Service) -> Channel {
    Channel { platform: s.platform(), name: s.label().to_owned() }
}

/// `12 345`, espaces insécables.
pub(crate) fn thousands(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

fn stats_text(s: &Stats) -> String {
    [(s.viewers, "spectateurs"), (s.likes, "j'aime"), (s.followers, "follows")]
        .into_iter()
        .filter_map(|(n, what)| n.map(|n| format!("{} {what}", thousands(n))))
        .collect::<Vec<_>>()
        .join(" · ")
}

// ------------------------------------------------------------------ Rendu

fn empty(ui: &mut egui::Ui, glyph: &str, title: &str, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        ui.label(RichText::new(glyph).font(FontId::proportional(32.0)).color(ICON()));
        ui.add_space(6.0);
        ui.label(RichText::new(title).font(medium(14.0)).color(TITLE()));
        ui.add_space(2.0);
        ui.label(RichText::new(text).small().color(ICON()));
    });
}

fn platform_glyph(p: Platform) -> &'static str {
    match p {
        Platform::Twitch => icon::TWITCH_LOGO,
        Platform::YouTube => icon::YOUTUBE_LOGO,
        Platform::TikTok => icon::TIKTOK_LOGO,
        Platform::Kick => "K",
        Platform::StreamElements | Platform::Streamlabs => icon::HAND_HEART,
    }
}

/// Couleur d'une plateforme, par son identifiant (`twitch`…).
pub(crate) fn color_of(id: &str) -> Color32 {
    match id {
        "twitch" => TWITCH,
        "youtube" => YOUTUBE,
        "kick" => KICK,
        "tiktok" => TIKTOK,
        _ => INFO(),
    }
}

fn platform_color(p: Platform) -> Color32 {
    match p {
        Platform::Twitch => TWITCH,
        Platform::YouTube => YOUTUBE,
        Platform::TikTok => TIKTOK,
        Platform::Kick => KICK,
        Platform::StreamElements | Platform::Streamlabs => INFO(),
    }
}

pub(crate) fn status_text(s: Option<&Status>) -> (Color32, String) {
    match s {
        None | Some(Status::Connecting) => (INFO(), "connexion…".into()),
        Some(Status::Connected) => (METER_GREEN(), "connecté, lu en direct".into()),
        Some(Status::Retrying(e)) => (WARNING(), format!("coupé ({e}), nouvelle tentative bientôt")),
        Some(Status::Offline) => (ICON(), "pas en direct : la page est revue chaque minute".into()),
        Some(Status::Refused(e)) => (WARNING(), e.clone()),
        Some(Status::Stopped) => (ICON(), "arrêté".into()),
    }
}

fn short_status(s: Option<&Status>) -> &'static str {
    match s {
        None | Some(Status::Connecting) => "connexion…",
        Some(Status::Connected) => "connectée",
        Some(Status::Retrying(_)) => "coupée",
        Some(Status::Offline) => "hors direct",
        Some(Status::Refused(_)) => "à vérifier",
        Some(Status::Stopped) => "arrêtée",
    }
}

/// Couleurs par défaut de Twitch pour les pseudos sans couleur choisie.
const DEFAULT_COLORS: [[u8; 3]; 15] = [
    [0xff, 0x00, 0x00],
    [0x00, 0x00, 0xff],
    [0x00, 0x80, 0x00],
    [0xb2, 0x22, 0x22],
    [0xff, 0x7f, 0x50],
    [0x9a, 0xcd, 0x32],
    [0xff, 0x45, 0x00],
    [0x2e, 0x8b, 0x57],
    [0xda, 0xa5, 0x20],
    [0xd2, 0x69, 0x1e],
    [0x5f, 0x9e, 0xa0],
    [0x1e, 0x90, 0xff],
    [0xff, 0x69, 0xb4],
    [0x8a, 0x2b, 0xe2],
    [0x00, 0xff, 0x7f],
];

pub(crate) fn default_color(name: &str) -> [u8; 3] {
    let h = name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    DEFAULT_COLORS[h as usize % DEFAULT_COLORS.len()]
}

fn luminance([r, g, b]: [u8; 3]) -> f32 {
    let f = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
}

/// Éclaircit une couleur de pseudo trop sombre pour le fond du chat.
pub(crate) fn readable(mut c: [u8; 3]) -> [u8; 3] {
    for _ in 0..10 {
        if luminance(c) >= 0.18 {
            break;
        }
        c = c.map(|v| v + ((255 - v) as f32 * 0.25) as u8);
    }
    c
}

fn badge(name: &str) -> Option<(&'static str, Color32, &'static str)> {
    Some(match name {
        "broadcaster" => (icon::VIDEO_CAMERA, Color32::from_rgb(0xe9, 0x19, 0x16), "Streamer"),
        "moderator" => (icon::SWORD, Color32::from_rgb(0x00, 0xc8, 0x05), "Modérateur"),
        "vip" => (icon::DIAMOND, Color32::from_rgb(0xe0, 0x05, 0xb9), "VIP"),
        "subscriber" => (icon::STAR, Color32::from_rgb(0xa9, 0x70, 0xff), "Abonné"),
        "founder" => (icon::STAR, Color32::from_rgb(0xff, 0xb3, 0x1a), "Fondateur"),
        "partner" | "verified" => (icon::SEAL_CHECK, TWITCH, "Partenaire"),
        "staff" | "admin" | "global_mod" => {
            (icon::CROWN, Color32::from_rgb(0xff, 0xb3, 0x1a), "Équipe de la plateforme")
        }
        "og" => (icon::CROWN, KICK, "OG"),
        _ => return None,
    })
}

fn local(t: SystemTime) -> chrono::DateTime<chrono::Local> {
    chrono::DateTime::<chrono::Local>::from(t)
}

fn message_row(ui: &mut egui::Ui, l: &Line, s: &ChatSettings, emotes: &mut Emotes, extra: &Extra<'_>, many: bool) {
    let m = &l.msg;
    let size = s.text_size;
    // Une ligne de texte, pas la hauteur d'un bouton.
    ui.spacing_mut().interact_size.y = size + 6.0;
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        if s.show_time {
            ui.label(
                RichText::new(local(m.time).format("%H:%M").to_string())
                    .font(chat_font(size - 1.0))
                    .color(CHAT_MUTED()),
            );
        }
        if s.show_platform {
            let r = ui.label(RichText::new(platform_glyph(m.platform)).size(size).color(platform_color(m.platform)));
            r.on_hover_text(format!("{} · {}", m.platform.label(), m.channel));
            if many {
                ui.label(RichText::new(&m.channel).font(chat_font(size - 1.0)).color(CHAT_MUTED()));
            }
        }
        if s.show_badges {
            for b in &m.badges {
                if let Some((g, c, tip)) = badge(b) {
                    ui.label(RichText::new(g).size(size).color(c)).on_hover_text(tip);
                }
            }
        }
        let [r, g, b] = readable(m.color.unwrap_or_else(|| default_color(&m.user)));
        ui.label(RichText::new(format!("{}:", m.user)).font(chat_bold(size)).color(Color32::from_rgb(r, g, b)));
        if l.deleted {
            ui.label(RichText::new("<message supprimé>").font(chat_font(size)).color(CHAT_MUTED()));
            return;
        }
        if m.bits > 0 {
            ui.label(RichText::new(format!("{} {}", icon::DIAMOND, m.bits)).font(chat_bold(size)).color(BITS));
        }
        for part in &m.parts {
            match part {
                Part::Text(t) => {
                    // Les mots qui sont des emotes 7TV, BTTV ou FFZ deviennent
                    // des images ; le reste est groupé en un seul texte.
                    let mut run = String::new();
                    for word in t.split_whitespace() {
                        let url = if s.show_emotes { extra.url(word) } else { None };
                        let tex = url.and_then(|u| emotes.get(ui.ctx(), u.clone()));
                        match tex {
                            Some(t) => {
                                text_run(ui, &mut run, size);
                                emote_image(ui, t, word, size);
                            }
                            None => {
                                if !run.is_empty() {
                                    run.push(' ');
                                }
                                run.push_str(word);
                            }
                        }
                    }
                    text_run(ui, &mut run, size);
                }
                Part::Emote { id, code } => {
                    let tex = if s.show_emotes { emotes.get(ui.ctx(), m.platform.emote_url(id)) } else { None };
                    match tex {
                        Some(t) => emote_image(ui, t, code, size),
                        None => {
                            ui.label(RichText::new(code).font(chat_font(size)).color(CHAT_TEXT()));
                        }
                    }
                }
            }
        }
    });
    ui.add_space(3.0);
}

fn text_run(ui: &mut egui::Ui, run: &mut String, size: f32) {
    if !run.is_empty() {
        ui.label(RichText::new(std::mem::take(run)).font(chat_font(size)).color(CHAT_TEXT()));
    }
}

fn emote_image(ui: &mut egui::Ui, t: &TextureHandle, code: &str, size: f32) {
    let h = (size * 2.0).round();
    let w = h * t.aspect_ratio();
    ui.add(egui::Image::new((t.id(), Vec2::new(w, h)))).on_hover_text(code);
}

const BITS: Color32 = Color32::from_rgb(0x3f, 0xd3, 0xe8);

fn family_glyph(f: EventFamily) -> &'static str {
    match f {
        EventFamily::Subs => icon::STAR,
        EventFamily::Gifts => icon::GIFT,
        EventFamily::Raids => icon::USERS_THREE,
        EventFamily::Bits => icon::DIAMOND,
        EventFamily::Announcements => icon::MEGAPHONE,
        EventFamily::Follows => icon::HEART,
        EventFamily::Tips => icon::COINS,
        EventFamily::Presents => icon::CONFETTI,
        EventFamily::Shares => icon::SHARE_FAT,
    }
}

fn family_color(f: EventFamily) -> Color32 {
    match f {
        EventFamily::Subs => Color32::from_rgb(0xa9, 0x70, 0xff),
        EventFamily::Gifts => Color32::from_rgb(0xff, 0x69, 0xb4),
        EventFamily::Raids => INFO(),
        EventFamily::Bits => BITS,
        EventFamily::Announcements => ACCENT_LIGHT(),
        EventFamily::Follows => Color32::from_rgb(0xff, 0x5c, 0x7a),
        EventFamily::Tips => Color32::from_rgb(0x4a, 0xd9, 0x8b),
        EventFamily::Presents => Color32::from_rgb(0xff, 0xb3, 0x47),
        EventFamily::Shares => INFO(),
    }
}

fn tier_text(tier: u8) -> String {
    match tier {
        0 => " avec Prime".into(),
        t => format!(" (niveau {t})"),
    }
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}

/// Ce que l'événement dit, après le pseudo.
pub(crate) fn describe(k: &EventKind) -> String {
    match k {
        EventKind::Sub { tier } => format!("s'abonne{}", tier_text(*tier)),
        EventKind::Resub { tier, months } => format!("se réabonne{} : {months} mois", tier_text(*tier)),
        EventKind::GiftBomb { tier, count } => {
            format!("offre {} à la communauté{}", plural(*count, "abonnement", "abonnements"), tier_text(*tier))
        }
        EventKind::Gift { tier, recipient } => format!("offre un abonnement à {recipient}{}", tier_text(*tier)),
        EventKind::Raid { viewers } => format!("lance un raid avec {}", plural(*viewers, "spectateur", "spectateurs")),
        EventKind::Bits { amount } => format!("envoie {}", plural(*amount, "bit", "bits")),
        EventKind::Announcement => "fait une annonce".into(),
        EventKind::Follow => "suit la chaîne".into(),
        EventKind::Tip { amount } => format!("donne {amount}"),
        EventKind::Present { name, count, coins } => {
            format!("offre {count} × {name} ({})", plural(*coins, "pièce", "pièces"))
        }
        EventKind::Share => "partage le direct".into(),
    }
}

/// Une ligne de l'activité, séparée de la suivante par un liseré, comme
/// les listes d'OBS.
/// Durée de la mise en valeur d'un nouvel événement.
const FRESH_SECS: f32 = 4.0;

/// L'événement en libellé court, et son détail (niveau, mois, nombre…),
/// comme les fils d'activité de Twitch et de StreamElements.
pub(crate) fn event_label(e: &Event) -> (String, Option<String>) {
    let tier = |t: u8| if t == 0 { "Prime".to_owned() } else { format!("niveau {t}") };
    // Les mots de YouTube et de TikTok ; leurs abonnements n'ont pas de niveau.
    if e.platform == Platform::YouTube {
        match &e.kind {
            EventKind::Sub { .. } => return ("Nouveau membre".into(), None),
            EventKind::Resub { months, .. } => return ("Membre".into(), Some(format!("{months} mois"))),
            EventKind::GiftBomb { count, .. } => {
                return (plural(*count, "adhésion offerte", "adhésions offertes"), None);
            }
            EventKind::Tip { amount } => return ("Super Chat".into(), Some(amount.clone())),
            _ => {}
        }
    }
    if e.platform == Platform::TikTok {
        match &e.kind {
            EventKind::Sub { .. } => return ("Abonnement".into(), None),
            EventKind::Resub { months, .. } => return ("Réabonnement".into(), Some(format!("{months} mois"))),
            _ => {}
        }
    }
    match &e.kind {
        EventKind::Sub { tier: t } => ("Abonnement".into(), Some(tier(*t))),
        EventKind::Resub { tier: t, months } => ("Réabonnement".into(), Some(format!("{months} mois · {}", tier(*t)))),
        EventKind::GiftBomb { tier: t, count } => {
            (plural(*count, "abonnement offert", "abonnements offerts"), Some(tier(*t)))
        }
        EventKind::Gift { tier: t, recipient } => (format!("Abonnement offert à {recipient}"), Some(tier(*t))),
        EventKind::Raid { viewers } => ("Raid".into(), Some(plural(*viewers, "spectateur", "spectateurs"))),
        EventKind::Bits { amount } => (plural(*amount, "bit", "bits"), None),
        EventKind::Announcement => ("Annonce".into(), None),
        EventKind::Follow => ("Nouveau follow".into(), None),
        EventKind::Tip { amount } => ("Don".into(), Some(amount.clone())),
        EventKind::Present { name, count, coins } => {
            (format!("{count} × {name}"), Some(plural(*coins, "pièce", "pièces")))
        }
        EventKind::Share => ("Direct partagé".into(), None),
    }
}

/// Une ligne de l'activité : icône de la famille, pseudo et heure, puis le
/// libellé et son détail en discret, le message éventuel ; liseré fin
/// dessous. Un nouvel événement s'éclaire à peine, puis s'éteint. Au survol,
/// un bouton rejoue son alerte (`replay`) ; vrai s'il a été cliqué.
pub(crate) fn event_row(ui: &mut egui::Ui, e: &Event, age: Option<f32>, replay: bool) -> bool {
    let f = e.kind.family();
    let glow = age
        .filter(|a| *a < FRESH_SECS)
        .map(|a| if crate::theme::reduced_motion() { 1.0 } else { 1.0 - (a / FRESH_SECS).powi(2) });
    let under = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    ui.add_space(7.0);
    let (label, detail) = event_label(e);
    let t = local(e.time);
    let today = t.date_naive() == chrono::Local::now().date_naive();
    let when = if today { t.format("%H:%M").to_string() } else { t.format("%d/%m %H:%M").to_string() };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add_space(4.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(16.0, 18.0), Sense::hover());
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            family_glyph(f),
            FontId::proportional(14.0),
            family_color(f),
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                egui::translate::untranslated(|| {
                    ui.label(RichText::new(&e.user).font(chat_bold(13.0)).color(CHAT_TEXT()));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&when).font(chat_font(11.0)).color(CHAT_MUTED())).on_hover_text(format!(
                        "{} · {}",
                        e.platform.label(),
                        e.channel
                    ));
                    ui.label(RichText::new(platform_glyph(e.platform)).size(12.0).color(platform_color(e.platform)));
                });
            });
            let mut line = label;
            if let Some(d) = detail {
                line.push_str(" · ");
                line.push_str(&d);
            }
            ui.add(egui::Label::new(RichText::new(line).font(chat_font(12.0)).color(CHAT_MUTED())).wrap());
            if !e.message.is_empty() {
                egui::translate::untranslated(|| {
                    ui.add(egui::Label::new(RichText::new(&e.message).font(chat_font(12.0)).color(CHAT_TEXT())).wrap());
                });
            }
        });
    });
    ui.add_space(7.0);
    let y = ui.cursor().top();
    let x = ui.max_rect().x_range();
    if let Some(g) = glow {
        let rect = egui::Rect::from_x_y_ranges(x, top..=y);
        ui.painter().set(under, egui::Shape::rect_filled(rect, 0.0, CHAT_TEXT().gamma_multiply(0.05 * g)));
        ui.ctx().request_repaint();
    }
    ui.painter().line_segment([egui::pos2(x.min, y), egui::pos2(x.max, y)], Stroke::new(1.0, CHAT_LINE()));
    ui.add_space(1.0);
    let rect = egui::Rect::from_x_y_ranges(x, top..=y);
    let mut asked = false;
    if replay && crate::overlay::values_of(e).is_some() && ui.rect_contains_pointer(rect) {
        ui.painter().set(under, egui::Shape::rect_filled(rect, 0.0, HOVER_BG().gamma_multiply(0.55)));
        let at = egui::Rect::from_min_size(egui::pos2(x.max - 36.0, top + 24.0), Vec2::splat(28.0));
        let mut over = ui.new_child(egui::UiBuilder::new().max_rect(at).layer_id(ui.layer_id()));
        asked = icon_button(&mut over, icon::ARROW_CLOCKWISE, CHAT_TEXT(), "Rejouer l'alerte").clicked();
    }
    asked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, user_id: &str) -> Item {
        Item::Message(Message {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            id: id.into(),
            user_id: user_id.into(),
            user: "Pseudo".into(),
            color: None,
            badges: Vec::new(),
            parts: vec![Part::Text("salut".into())],
            bits: 0,
            time: SystemTime::now(),
        })
    }

    #[test]
    fn noms_de_chaine() {
        let t = Platform::Twitch;
        assert_eq!(normalize(t, " #ZeRaTor "), Ok("zerator".into()));
        assert_eq!(normalize(t, "https://www.twitch.tv/zerator/"), Ok("zerator".into()));
        assert!(normalize(t, "deux mots").is_err());
        assert!(normalize(t, "").is_err());
        let t = Platform::TikTok;
        assert_eq!(normalize(t, "https://www.tiktok.com/@Un.Nom_1/live?x=1"), Ok("un.nom_1".into()));
        assert_eq!(normalize(t, "@moi"), Ok("moi".into()));
        assert!(normalize(t, "deux mots").is_err());
        assert_eq!(platform_of("https://youtu.be/x"), Some(Platform::YouTube));
        assert_eq!(platform_of("zerator"), None);
        let c = parse_channels("twitch:xqc, kick:absi,inconnu:x");
        assert_eq!(c.len(), 2);
        assert_eq!(c[1], Channel { platform: Platform::Kick, name: "absi".into() });
    }

    #[test]
    fn suppressions_et_limite() {
        let mut chat = Chat::new(true, None);
        chat.apply(msg("a", "1"));
        chat.apply(msg("b", "2"));
        chat.apply(msg("c", "1"));
        chat.apply(Item::Deleted {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            user_id: None,
            message_id: Some("b".into()),
        });
        assert!(!chat.lines[0].deleted && chat.lines[1].deleted);
        chat.apply(Item::Deleted {
            platform: Platform::Twitch,
            channel: "chaine".into(),
            user_id: Some("1".into()),
            message_id: None,
        });
        assert!(chat.lines.iter().all(|l| l.deleted));
        for i in 0..MAX_MESSAGES + 20 {
            chat.apply(msg(&i.to_string(), "3"));
        }
        assert_eq!(chat.lines.len(), MAX_MESSAGES);
        chat.apply(Item::Cleared { platform: Platform::Twitch, channel: "chaine".into() });
        assert!(chat.lines.iter().all(|l| l.deleted));
    }

    /// Un même follow annoncé par deux services ne compte qu'une fois ; les
    /// chiffres d'une page coupée disparaissent.
    #[test]
    fn follows_en_double_et_chiffres() {
        let mut chat = Chat::new(true, None);
        let follow = |user: &str, p| {
            Item::Event(Event {
                platform: p,
                channel: "x".into(),
                user: user.into(),
                kind: EventKind::Follow,
                message: String::new(),
                time: SystemTime::now(),
            })
        };
        chat.apply(follow("Léa", Platform::Twitch));
        chat.apply(follow("léa".to_uppercase().as_str(), Platform::Twitch));
        chat.apply(follow("Max", Platform::Twitch));
        assert!(chat.events.len() <= 3);
        chat.apply(follow("max", Platform::Twitch));
        assert_eq!(chat.events.iter().filter(|e| e.user.eq_ignore_ascii_case("max")).count(), 1);
        let stats = |p, v| Item::Stats { platform: p, channel: "c".into(), viewers: v, likes: None, followers: None };
        chat.apply(stats(Platform::TikTok, Some(1200)));
        chat.apply(stats(Platform::Twitch, Some(34)));
        assert_eq!(chat.viewers(), Some(1234));
        chat.apply(stats(Platform::Twitch, None));
        assert_eq!(chat.viewers(), Some(1200));
        chat.apply(Item::Status { platform: Platform::TikTok, channel: "c".into(), status: Status::Offline });
        assert_eq!(chat.viewers(), None);
        assert_eq!(thousands(1_234_567), "1\u{a0}234\u{a0}567");
    }

    /// Le jeton n'est jamais gardé en clair.
    #[test]
    fn jeton_chiffre() {
        let mut s = ChatSettings::default();
        assert!(s.set_token(Service::StreamElements, "secret-d-essai"));
        assert!(!serde_json::to_string(&s).unwrap().contains("secret-d-essai"));
        assert_eq!(s.token(Service::StreamElements).as_deref(), Some("secret-d-essai"));
        assert_eq!(s.token(Service::Streamlabs), None);
        s.set_token(Service::StreamElements, "");
        assert_eq!(s.token(Service::StreamElements), None);
    }

    #[test]
    fn pseudos_lisibles() {
        // Bleu pur : trop sombre sur le fond, il est éclairci.
        assert!(luminance(readable([0, 0, 255])) >= 0.18);
        // Une couleur déjà claire ne bouge pas.
        assert_eq!(readable([0xff, 0x69, 0xb4]), [0xff, 0x69, 0xb4]);
    }

    #[test]
    fn evenements_decrits() {
        assert_eq!(describe(&EventKind::Resub { tier: 1, months: 14 }), "se réabonne (niveau 1) : 14 mois");
        assert_eq!(describe(&EventKind::Sub { tier: 0 }), "s'abonne avec Prime");
        assert_eq!(
            describe(&EventKind::GiftBomb { tier: 1, count: 5 }),
            "offre 5 abonnements à la communauté (niveau 1)"
        );
        assert_eq!(describe(&EventKind::Raid { viewers: 1 }), "lance un raid avec 1 spectateur");
    }
}
