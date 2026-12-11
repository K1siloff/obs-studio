//! Ce que le compte du site apporte au direct (`docs/compte-site.md`,
//! parties 6 et 7) : le chat et les événements des chaînes liées, dans les
//! blocs Chat et Activité, et la clé de stream d'une chaîne, sans la
//! copier à la main.

use crate::account::{Account, Api, Body, platform_label};
use crate::chat::Chat;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_chat::Status;
use obs_chat::site::Feed;
use serde::Deserialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

type Reply<T> = Receiver<(Result<T, String>, Api)>;

fn spawn<T: Send + 'static>(
    mut api: Api,
    f: impl FnOnce(&mut Api) -> Result<T, String> + Send + 'static,
) -> Option<Reply<T>> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("site".into())
        .spawn(move || {
            let r = f(&mut api);
            let _ = tx.send((r, api));
        })
        .ok()?;
    Some(rx)
}

/// Connexion au flux du site, suivie tant que le compte est connecté.
#[derive(Default)]
pub(crate) struct SiteFeed {
    /// Compte suivi : site et identifiant.
    who: Option<(String, String)>,
    /// Jeton demandé pour se connecter.
    asking: Option<Reply<String>>,
    link: Option<(Receiver<Feed>, Arc<AtomicBool>)>,
    /// Un jeton tout neuf vient d'être essayé.
    renewed: bool,
    /// Prochaine demande de jeton, après un échec.
    again: Option<Instant>,
}

impl SiteFeed {
    fn stop(&mut self) {
        if let Some((_, stop)) = self.link.take() {
            stop.store(true, Ordering::Release);
        }
        (self.asking, self.renewed, self.again) = (None, false, None);
    }

    fn ask(&mut self, account: &Account) {
        let renew = self.renewed;
        self.asking = account.api().and_then(|a| spawn(a, move |a| a.bearer(renew)));
    }

    pub fn tick(&mut self, account: &mut Account, chat: &mut Chat, ctx: &egui::Context) {
        let who = account.profile().filter(|p| !p.platforms.is_empty()).map(|p| p.id.clone());
        let who = who.map(|id| (account.site.clone(), id));
        if who != self.who {
            self.stop();
            chat.site_status = who.as_ref().map(|_| Status::Connecting);
            if who.is_some() {
                self.ask(account);
            }
            self.who = who;
        }
        let Some((site, _)) = self.who.clone() else { return };
        if let Some((r, api)) = self.asking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.asking = None;
            account.adopt(&api);
            match r {
                Ok(token) => {
                    let (tx, rx) = channel();
                    let stop = Arc::new(AtomicBool::new(false));
                    obs_chat::site::spawn(&site, token, tx, stop.clone());
                    self.link = Some((rx, stop));
                }
                Err(e) => {
                    chat.site_status = Some(Status::Retrying(e));
                    self.again = Some(Instant::now() + Duration::from_secs(60));
                }
            }
        }
        if self.again.is_some_and(|t| t <= Instant::now()) {
            self.again = None;
            self.ask(account);
        }
        let got: Vec<Feed> = self.link.as_ref().map_or_else(Vec::new, |(rx, _)| rx.try_iter().collect());
        for f in got {
            match f {
                Feed::Item(i) => chat.apply_site(i),
                Feed::Status(s) => {
                    if s == Status::Connected {
                        self.renewed = false;
                    }
                    if chat.site_status.as_ref() != Some(&s) {
                        log::info!("Chat of the linked channels: {s:?}");
                    }
                    chat.site_status = Some(s);
                }
                Feed::Unauthorized => {
                    self.link = None;
                    if self.renewed {
                        // Même un jeton neuf ne passe pas.
                        chat.site_status = Some(Status::Retrying("le site refuse la connexion".into()));
                        self.again = Some(Instant::now() + Duration::from_secs(60));
                    } else {
                        self.renewed = true;
                        self.ask(account);
                    }
                }
            }
        }
        // Les messages arrivent même si rien d'autre ne bouge à l'écran.
        ctx.request_repaint_after(Duration::from_millis(200));
    }
}

impl Drop for SiteFeed {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Adresse et clé de stream d'une chaîne.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Ingest {
    pub server: String,
    pub key: String,
}

/// Plateforme d'un service de la liste d'OBS ou d'une adresse.
pub(crate) fn platform_of(service: &str, server: &str) -> Option<&'static str> {
    let s = server.to_ascii_lowercase();
    if service.starts_with("Twitch") || s.contains(".twitch.tv") || s.contains(".contribute.live-video.net") {
        Some("twitch")
    } else if service.starts_with("YouTube") || s.contains(".youtube.com") {
        Some("youtube")
    } else if service.starts_with("Kick") || s.contains(".global-contribute.live-video.net") {
        Some("kick")
    } else if service.starts_with("TikTok") || s.contains("tiktok") {
        Some("tiktok")
    } else {
        None
    }
}

/// Bouton « Clé de mon compte » d'un formulaire.
#[derive(Default)]
pub(crate) struct SiteKey {
    linked: Vec<String>,
    ask: Option<&'static str>,
    wait: Option<(Reply<Ingest>, &'static str)>,
    got: Option<(Ingest, &'static str)>,
    error: Option<String>,
}

impl SiteKey {
    /// Chaque image : chaînes liées, demande et réponse.
    pub fn tick(&mut self, account: &mut Account, ctx: &egui::Context) {
        self.linked = account
            .profile()
            .map_or_else(Vec::new, |p| p.platforms.iter().map(|l| l.platform.to_ascii_lowercase()).collect());
        if let Some(p) = self.ask.take()
            && let Some(api) = account.api()
        {
            self.wait = spawn(api, move |a| stream_key(a, p)).map(|r| (r, p));
        }
        if let Some((rx, p)) = &self.wait {
            let p = *p;
            if let Ok((r, api)) = rx.try_recv() {
                self.wait = None;
                account.adopt(&api);
                match r {
                    Ok(i) => self.got = Some((i, p)),
                    Err(e) => self.error = Some(e),
                }
            }
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// La chaîne de `platform` est-elle liée au compte ?
    pub fn offers(&self, platform: Option<&'static str>) -> bool {
        platform.is_some_and(|p| self.linked.iter().any(|l| l == p))
    }

    /// Le bouton, si la chaîne de `platform` est liée ; rend l'adresse et
    /// la clé quand elles arrivent.
    pub fn button(&mut self, ui: &mut egui::Ui, platform: Option<&'static str>) -> Option<Ingest> {
        let p = platform.filter(|_| self.offers(platform))?;
        let text = format!("{}  Clé de mon compte", icon::KEY);
        let b = ui.add_enabled(self.wait.is_none(), egui::Button::new(text));
        if b.on_hover_text(format!("Prend la clé de votre chaîne {} liée au compte du site", platform_label(p)))
            .clicked()
        {
            self.error = None;
            self.ask = Some(p);
        }
        if self.wait.is_some() {
            ui.spinner();
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(icon::WARNING).color(WARNING()));
            ui.label(RichText::new(e).small().color(WARNING()));
        }
        // Une réponse pour un autre service que celui affiché est perdue.
        self.got.take().filter(|(_, x)| *x == p).map(|(i, _)| i)
    }
}

/// `GET /api/v1/stream?platform=…`.
fn stream_key(a: &mut Api, platform: &str) -> Result<Ingest, String> {
    let (status, v) = a.request("GET", &format!("/api/v1/stream?platform={platform}"), &Body::None)?;
    if status != 200 {
        return Err(Api::failed(&v, status));
    }
    match serde_json::from_value::<Ingest>(v) {
        Ok(i) if !i.key.is_empty() => Ok(i),
        _ => Err("le site n'a pas donné de clé".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plateforme_d_un_service() {
        assert_eq!(platform_of("Twitch", ""), Some("twitch"));
        assert_eq!(platform_of("YouTube - RTMPS", ""), Some("youtube"));
        assert_eq!(platform_of("", "rtmps://fa1.global-contribute.live-video.net"), Some("kick"));
        assert_eq!(platform_of("", "rtmp://push-rtmp.tiktokcdn.com/x"), Some("tiktok"));
        assert_eq!(platform_of("Facebook Live", "rtmps://live.fbcdn.net"), None);
    }
}
