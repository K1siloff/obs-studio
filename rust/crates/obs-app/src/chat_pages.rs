//! Chats lus par une page : YouTube et TikTok n'ont pas d'accès sans
//! compte, alors la page publique du direct est ouverte dans le navigateur
//! intégré (WebView2), hors de vue ; un script (`data/chat/*.js`) transmet
//! les messages qu'elle reçoit, décodés par `obs-chat`.
//!
//! Rien n'est envoyé aux plateformes. Quand elles demandent quelque chose à
//! la personne (accord sur les cookies de YouTube, vérification de TikTok),
//! « Ouvrir la page » montre la page pour qu'elle y réponde elle-même.

use base64::Engine as _;
use obs_chat::{Channel, Item, Platform, Status, tiktok, youtube};
use std::time::{Duration, Instant, SystemTime};

/// Sans rien recevoir pendant ce temps, la page est rechargée.
const SILENCE: Duration = Duration::from_secs(120);
/// Attente avant de revoir une chaîne hors direct.
const OFFLINE_RETRY: Duration = Duration::from_secs(60);

enum Decoder {
    TikTok(tiktok::Reader),
    YouTube(youtube::Reader),
}

/// Ce qu'une page raconte, et quand la recharger.
pub(crate) struct Feed {
    channel: Channel,
    decoder: Decoder,
    /// Dernier signe de vie du chat.
    last: Instant,
    retry_at: Option<Instant>,
    /// La page attend une action de la personne.
    pub blocked: bool,
}

impl Feed {
    /// `None` : cette plateforme n'est pas lue par une page.
    pub fn new(channel: Channel, now: Instant) -> Option<Self> {
        let decoder = match channel.platform {
            Platform::TikTok => Decoder::TikTok(tiktok::Reader::default()),
            Platform::YouTube => Decoder::YouTube(youtube::Reader::new(SystemTime::now())),
            _ => return None,
        };
        Some(Self { channel, decoder, last: now, retry_at: None, blocked: false })
    }

    pub fn url(&self) -> String {
        match self.channel.platform {
            Platform::YouTube => youtube::page_url(&self.channel.name),
            _ => format!("https://www.tiktok.com/@{}/live", self.channel.name),
        }
    }

    fn script(&self) -> &'static str {
        match self.channel.platform {
            Platform::YouTube => include_str!("../data/chat/youtube.js"),
            _ => include_str!("../data/chat/tiktok.js"),
        }
    }

    fn status(&self, status: Status) -> Item {
        Item::Status { platform: self.channel.platform, channel: self.channel.name.clone(), status }
    }

    /// La page est (re)chargée.
    pub fn loading(&mut self, now: Instant) -> Item {
        self.last = now;
        self.retry_at = None;
        self.blocked = false;
        self.status(Status::Connecting)
    }

    /// Message du script de la page (`E|…`, `B|…`, `Y|…`, `M|…`).
    pub fn message(&mut self, m: &str, now: Instant) -> Vec<Item> {
        let Some((kind, body)) = m.split_once('|') else { return Vec::new() };
        let name = self.channel.name.clone();
        match kind {
            "E" => {
                self.last = now;
                self.blocked = matches!(body, "verification" | "accord");
                let status = match body {
                    "direct" => {
                        self.retry_at = None;
                        Status::Connected
                    }
                    "coupe" => {
                        self.retry_at = Some(now + Duration::from_secs(5));
                        Status::Retrying("connexion coupée".into())
                    }
                    "hors" => {
                        self.retry_at = Some(now + OFFLINE_RETRY);
                        Status::Offline
                    }
                    "verification" => {
                        Status::Refused("TikTok demande une vérification : ouvrez la page pour la faire".into())
                    }
                    "accord" => Status::Refused("YouTube demande votre choix sur ses cookies : ouvrez la page".into()),
                    _ => return Vec::new(),
                };
                vec![self.status(status)]
            }
            "B" => {
                let Decoder::TikTok(r) = &mut self.decoder else { return Vec::new() };
                let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(body) else { return Vec::new() };
                self.last = now;
                match r.frame(&bytes, &name, SystemTime::now()) {
                    Ok(items) => items,
                    Err(_) => {
                        self.retry_at = Some(now + OFFLINE_RETRY);
                        vec![self.status(Status::Offline)]
                    }
                }
            }
            "Y" => {
                let Decoder::YouTube(r) = &mut self.decoder else { return Vec::new() };
                let Ok(v) = serde_json::from_str(body) else { return Vec::new() };
                self.last = now;
                r.chat(&v, &name)
            }
            // Les spectateurs ne sont pas un signe de vie du chat : la page
            // d'un direct fini en donne encore.
            "M" if self.channel.platform == Platform::YouTube => serde_json::from_str(body)
                .ok()
                .and_then(|v| youtube::viewers(&v))
                .map(|n| Item::Stats {
                    platform: Platform::YouTube,
                    channel: name,
                    viewers: Some(n),
                    likes: None,
                    followers: None,
                })
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Faut-il recharger la page ?
    pub fn due(&self, now: Instant) -> bool {
        if self.blocked {
            return false;
        }
        match self.retry_at {
            Some(t) => now >= t,
            None => now.duration_since(self.last) > SILENCE,
        }
    }
}

/// Adresses que la page peut ouvrir : `https` seulement.
fn allowed(url: &str) -> bool {
    url.starts_with("https://") || url == "about:blank"
}

/// Pages dont les messages sont écoutés.
fn trusted(host: &str) -> bool {
    ["tiktok.com", "youtube.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

#[cfg(windows)]
pub(crate) use views::Pages;

#[cfg(windows)]
mod views {
    use super::*;
    use crate::theme::*;
    use eframe::egui::{self, RichText};
    use std::collections::{HashMap, HashSet};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use wry::dpi::{PhysicalPosition, PhysicalSize};
    use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewExtWindows};

    struct Page {
        web: WebView,
        rx: Receiver<String>,
        feed: Feed,
    }

    /// Les pages ouvertes, une par chaîne YouTube ou TikTok suivie.
    #[derive(Default)]
    pub(crate) struct Pages {
        context: Option<WebContext>,
        /// Fenêtre jamais montrée qui porte les pages hors de vue.
        host: isize,
        pages: HashMap<Channel, Page>,
        /// Chaînes dont la page n'a pas pu être ouverte.
        failed: HashSet<Channel>,
        /// Chaîne dont la page est montrée.
        pub open: Option<Channel>,
        shown: Option<Channel>,
        /// Fenêtre qui porte la page montrée.
        parent: isize,
    }

    /// Place dans la fenêtre cachée. (Posée hors du cadre de la fenêtre
    /// principale, la page de YouTube ne demande plus ses messages.)
    fn hidden() -> Rect {
        Rect { position: PhysicalPosition::new(0, 0).into(), size: PhysicalSize::new(1000u32, 700u32).into() }
    }

    impl Pages {
        /// À chaque image : ouvre, ferme et recharge les pages, transmet
        /// ce qu'elles ont reçu.
        pub fn tick(&mut self, ctx: &egui::Context, wanted: &[Channel], hwnd: isize, tx: &Sender<Item>) {
            let now = Instant::now();
            self.pages.retain(|c, _| wanted.contains(c));
            self.failed.retain(|c| wanted.contains(c));
            for c in wanted.iter().filter(|c| c.platform.by_page()) {
                if self.pages.contains_key(c) || self.failed.contains(c) {
                    continue;
                }
                // Comme les docks : jamais sur une fenêtre pas encore montrée.
                if hwnd == 0 || !obs_platform::window_visible(hwnd) || obs_platform::window_minimized(hwnd) {
                    ctx.request_repaint_after(Duration::from_secs(1));
                    continue;
                }
                let Some(mut feed) = Feed::new(c.clone(), now) else { continue };
                let item = feed.loading(now);
                if self.host == 0 {
                    self.host = obs_platform::system::hidden_window(1000, 700);
                }
                match self.create(ctx, &feed) {
                    Ok((web, rx)) => {
                        self.pages.insert(c.clone(), Page { web, rx, feed });
                        let _ = tx.send(item);
                    }
                    Err(e) => {
                        log::warn!("Chat page: {e}");
                        self.failed.insert(c.clone());
                        let status = Status::Refused(format!("navigateur intégré indisponible : {e}"));
                        let _ = tx.send(Item::Status { platform: c.platform, channel: c.name.clone(), status });
                    }
                }
            }
            for (c, p) in &mut self.pages {
                while let Ok(m) = p.rx.try_recv() {
                    for i in p.feed.message(&m, now) {
                        let _ = tx.send(i);
                    }
                }
                if p.feed.due(now) && self.shown.as_ref() != Some(c) {
                    let _ = p.web.load_url(&p.feed.url());
                    let _ = tx.send(p.feed.loading(now));
                }
            }
            if !self.pages.is_empty() {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }

        fn create(&mut self, ctx: &egui::Context, feed: &Feed) -> Result<(WebView, Receiver<String>), String> {
            // Même dossier que les docks Internet (mêmes cookies).
            let dir = std::env::var_os("APPDATA")
                .map(|d| std::path::PathBuf::from(d).join("obs-rs-studio").join("navigateur"));
            let context = self.context.get_or_insert_with(|| WebContext::new(dir));
            let (tx, rx) = channel();
            let repaint = ctx.clone();
            let web = WebViewBuilder::new_with_web_context(context)
                .with_url(feed.url())
                .with_bounds(hidden())
                .with_focused(false)
                .with_initialization_script(feed.script())
                .with_ipc_handler(move |r| {
                    if r.uri().host().is_some_and(trusted) {
                        let _ = tx.send(r.into_body());
                        repaint.request_repaint();
                    }
                })
                .with_navigation_handler(|url| allowed(&url))
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .with_download_started_handler(|_, _| false)
                .with_permission_handler(|_| wry::PermissionResponse::Deny)
                .build_as_child(&obs_platform::HwndParent(self.host))
                .map_err(|e| e.to_string())?;
            log::info!("Chat page created ({})", feed.channel.platform.label());
            Ok((web, rx))
        }

        /// Fenêtre « Ouvrir la page » : la page posée à sa place.
        pub fn window(&mut self, ctx: &egui::Context, tx: &Sender<Item>) {
            if self.open != self.shown {
                // Refermée (ou une autre page demandée) : hors de vue, puis
                // rechargée pour reprendre la lecture.
                if let Some(p) = self.shown.take().and_then(|c| self.pages.get_mut(&c)) {
                    let _ = p.web.reparent(self.host);
                    let _ = p.web.set_bounds(hidden());
                    let _ = p.web.load_url(&p.feed.url());
                    let _ = tx.send(p.feed.loading(Instant::now()));
                }
                self.shown = self.open.clone();
                self.parent = 0;
            }
            let Some(c) = self.open.clone() else { return };
            let Some(p) = self.pages.get(&c) else {
                self.open = None;
                return;
            };
            let mut open = true;
            crate::fenetre::Window::new(format!("{} de {}", c.platform.label(), c.name))
                .open(&mut open)
                .collapsible(false)
                .default_size([900.0, 660.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(
                            "La page publique lue par le Chat. Répondez à ce qu'elle demande (cookies, \
                             vérification), puis fermez cette fenêtre.",
                        )
                        .small()
                        .color(ICON()),
                    );
                    ui.add_space(4.0);
                    // La page se pose sur la fenêtre du dialogue.
                    if let Some(h) = crate::fenetre::current_hwnd()
                        && self.parent != h
                    {
                        self.parent = h;
                        let _ = p.web.reparent(h);
                    }
                    let rect = ui.available_rect_before_wrap();
                    ui.allocate_rect(rect, egui::Sense::hover());
                    if self.parent == 0 {
                        return;
                    }
                    let ppp = ui.ctx().pixels_per_point();
                    let _ = p.web.set_bounds(Rect {
                        position: PhysicalPosition::new(
                            (rect.min.x * ppp).round() as i32,
                            (rect.min.y * ppp).round() as i32,
                        )
                        .into(),
                        size: PhysicalSize::new(
                            (rect.width() * ppp).round().max(1.0) as u32,
                            (rect.height() * ppp).round().max(1.0) as u32,
                        )
                        .into(),
                    });
                });
            if !open {
                self.open = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(platform: Platform, name: &str, t: Instant) -> Feed {
        Feed::new(Channel { platform, name: name.into() }, t).unwrap()
    }

    fn state(items: &[Item]) -> Option<&Status> {
        items.iter().find_map(|i| match i {
            Item::Status { status, .. } => Some(status),
            _ => None,
        })
    }

    #[test]
    fn adresses_des_pages() {
        let t = Instant::now();
        assert_eq!(feed(Platform::TikTok, "moi", t).url(), "https://www.tiktok.com/@moi/live");
        assert_eq!(feed(Platform::YouTube, "@moi", t).url(), "https://www.youtube.com/@moi/live");
        assert!(Feed::new(Channel { platform: Platform::Twitch, name: "x".into() }, t).is_none());
        assert!(allowed("https://www.tiktok.com/x") && !allowed("http://x") && !allowed("file:///c:/"));
        assert!(trusted("www.youtube.com") && trusted("tiktok.com") && !trusted("pastiktok.com"));
    }

    #[test]
    fn etats_et_rechargements() {
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        let mut f = feed(Platform::TikTok, "moi", t);
        assert_eq!(state(&f.message("E|direct", t)), Some(&Status::Connected));
        assert!(!f.due(s(100)));
        assert!(f.due(s(121)), "plus rien depuis deux minutes");
        assert_eq!(state(&f.message("E|hors", t)), Some(&Status::Offline));
        assert!(!f.due(s(59)) && f.due(s(60)));
        f.loading(s(60));
        assert!(!f.due(s(61)));
        // Une vérification attend la personne : jamais rechargée toute seule.
        assert!(matches!(state(&f.message("E|verification", s(61))), Some(Status::Refused(_))));
        assert!(!f.due(s(10_000)));
        assert_eq!(state(&f.message("E|coupe", s(70))), Some(&Status::Retrying("connexion coupée".into())));
        assert!(f.due(s(75)));
        // N'importe quoi : rien.
        for m in ["", "X|", "B|pas du base64", "Y|{}", "M|{}", "E|inconnu"] {
            assert!(f.message(m, t).is_empty(), "{m}");
        }
    }

    #[test]
    fn messages_youtube() {
        let t = Instant::now();
        let mut f = feed(Platform::YouTube, "@moi", t);
        let us =
            (SystemTime::now() + Duration::from_secs(5)).duration_since(SystemTime::UNIX_EPOCH).unwrap().as_micros();
        let m = format!(
            r#"Y|{{"actions":[{{"addChatItemAction":{{"item":{{"liveChatTextMessageRenderer":{{"id":"1",
            "timestampUsec":"{us}","authorName":{{"simpleText":"Léa"}},"message":{{"runs":[{{"text":"salut"}}]}}}}}}}}}}]}}"#
        );
        let out = f.message(&m, t);
        assert!(matches!(&out[0], Item::Message(m) if m.user == "Léa" && m.channel == "@moi"));
        let m = r#"M|{"frameworkUpdates":{"entityBatchUpdate":{"mutations":[{"payload":{"viewCountEntity":{"viewCountNumber":"42"}}}]}}}"#;
        assert!(matches!(f.message(m, t)[0], Item::Stats { viewers: Some(42), .. }));
    }
}
