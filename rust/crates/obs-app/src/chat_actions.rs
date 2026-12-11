//! Écrire dans le chat et le modérer, par le compte du site
//! (`docs/compte-site.md`, partie 4) : message, suppression, sourdine,
//! bannissement, modes (lent, réservé aux follows, aux abonnés, emotes
//! seulement), chat vidé.
//!
//! Les demandes partent une à une, dans l'ordre, depuis un fil à part ; un
//! refus du site est dit dans le bloc Chat.

use crate::App;
use crate::account::Api;
use obs_chat::Channel;
use obs_chat::Platform;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, channel};

/// Mode du chat d'une plateforme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Slow,
    Followers,
    Subs,
    Emotes,
}

impl Mode {
    /// Nom dans l'API du site.
    fn key(self) -> &'static str {
        match self {
            Mode::Slow => "slow",
            Mode::Followers => "followers_only",
            Mode::Subs => "subs_only",
            Mode::Emotes => "emotes_only",
        }
    }
}

/// Une demande au site.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    Send {
        platform: Platform,
        text: String,
    },
    Delete {
        platform: Platform,
        message_id: String,
    },
    /// Bannissement, ou sourdine de `seconds`.
    Ban {
        platform: Platform,
        user_id: String,
        seconds: Option<u32>,
    },
    Unban {
        platform: Platform,
        user_id: String,
    },
    /// `value` : secondes pour le mode lent, 1 ou 0 pour les autres.
    Mode {
        platform: Platform,
        mode: Mode,
        value: u32,
    },
    Clear {
        platform: Platform,
    },
}

/// Nom d'une plateforme dans l'API du site.
pub(crate) fn key(p: Platform) -> &'static str {
    match p {
        Platform::Twitch => "twitch",
        Platform::YouTube => "youtube",
        Platform::TikTok => "tiktok",
        Platform::Kick => "kick",
        Platform::StreamElements => "streamelements",
        Platform::Streamlabs => "streamlabs",
    }
}

impl Action {
    /// Ce que la demande devait faire, pour dire son échec.
    fn label(&self) -> &'static str {
        match self {
            Action::Send { .. } => "Message non envoyé",
            Action::Delete { .. } => "Message non supprimé",
            Action::Ban { seconds: Some(_), .. } => "Sourdine refusée",
            Action::Ban { .. } => "Bannissement refusé",
            Action::Unban { .. } => "Sanction non levée",
            Action::Mode { .. } => "Mode du chat non changé",
            Action::Clear { .. } => "Chat non vidé",
        }
    }

    /// Méthode, chemin et champs de la requête.
    pub(crate) fn request(&self) -> (&'static str, String, Vec<(&'static str, String)>) {
        let base = |p: &Platform| format!("/api/v1/chat/{}", key(*p));
        match self {
            Action::Send { platform, text } => {
                ("POST", format!("{}/messages", base(platform)), vec![("message", text.clone())])
            }
            Action::Delete { platform, message_id } => {
                ("DELETE", format!("{}/messages/{}", base(platform), encode(message_id)), Vec::new())
            }
            Action::Ban { platform, user_id, seconds } => {
                let mut f = vec![("user_id", user_id.clone())];
                if let Some(s) = seconds {
                    f.push(("duration", s.to_string()));
                }
                ("POST", format!("{}/bans", base(platform)), f)
            }
            Action::Unban { platform, user_id } => {
                ("DELETE", format!("{}/bans/{}", base(platform), encode(user_id)), Vec::new())
            }
            Action::Mode { platform, mode, value } => {
                ("POST", format!("{}/settings", base(platform)), vec![(mode.key(), value.to_string())])
            }
            Action::Clear { platform } => ("POST", format!("{}/clear", base(platform)), Vec::new()),
        }
    }
}

/// Segment de chemin : tout ce qui n'est pas lettre, chiffre, `-`, `_`,
/// `.` ou `~` est encodé.
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

type Done = (Vec<String>, Api);

/// Demandes en attente et fil qui les envoie.
#[derive(Default)]
pub(crate) struct Actions {
    queue: VecDeque<Action>,
    running: Option<Receiver<Done>>,
    /// Dernier refus, à montrer dans le Chat.
    pub error: Option<String>,
}

impl Actions {
    pub fn push(&mut self, a: Action) {
        // Une rafale ne s'accumule pas sans fin si le site ne répond plus.
        if self.queue.len() < 50 {
            self.queue.push_back(a);
        }
    }

    /// Envoie ce qui attend (`api` : le compte connecté), rend l'accès au
    /// site quand ses jetons ont pu changer.
    fn tick(&mut self, api: Option<Api>) -> Option<Api> {
        let mut back = None;
        if let Some(rx) = &self.running {
            match rx.try_recv() {
                Ok((errors, api)) => {
                    if let Some(e) = errors.into_iter().next_back() {
                        self.error = Some(e);
                    }
                    back = Some(api);
                    self.running = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(_) => self.running = None,
            }
        }
        if self.queue.is_empty() || back.is_some() {
            return back;
        }
        let Some(mut api) = api else {
            self.queue.clear();
            return None;
        };
        let list: Vec<Action> = self.queue.drain(..).collect();
        let (tx, rx) = channel();
        self.running = Some(rx);
        std::thread::spawn(move || {
            let mut errors = Vec::new();
            for a in list {
                let (method, path, form) = a.request();
                if let Err(e) = api.act(method, &path, &form) {
                    errors.push(format!("{} : {e}", a.label()));
                }
            }
            let _ = tx.send((errors, api));
        });
        None
    }

    pub fn busy(&self) -> bool {
        self.running.is_some() || !self.queue.is_empty()
    }
}

impl App {
    /// À chaque image : plateformes liées données au Chat, demandes
    /// envoyées.
    pub(crate) fn chat_actions_tick(&mut self, ctx: &eframe::egui::Context) {
        // Les chaînes de la personne, liées sur le site.
        let linked: Vec<Channel> = self.account.profile().map_or_else(Vec::new, |p| {
            p.platforms
                .iter()
                .filter_map(|l| {
                    let platform = Platform::ALL.into_iter().find(|x| l.platform.eq_ignore_ascii_case(key(*x)))?;
                    Some(Channel { platform, name: l.login.trim_start_matches('@').to_lowercase() })
                })
                .collect()
        });
        if self.chat.linked != linked {
            self.chat.linked = linked;
        }
        self.site_feed.tick(&mut self.account, &mut self.chat, ctx);
        if let Some(s) = &mut self.settings {
            s.stream.site.tick(&mut self.account, ctx);
        }
        if let Some(w) = &mut self.autoconfig {
            w.st.site.tick(&mut self.account, ctx);
        }
        if self.chat.actions.busy() {
            let api = self.account.api();
            if let Some(api) = self.chat.actions.tick(api) {
                self.account.adopt(&api);
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requetes_du_site() {
        let p = Platform::Twitch;
        assert_eq!(
            Action::Send { platform: p, text: "salut".into() }.request(),
            ("POST", "/api/v1/chat/twitch/messages".into(), vec![("message", "salut".into())])
        );
        assert_eq!(
            Action::Delete { platform: p, message_id: "a/b".into() }.request().1,
            "/api/v1/chat/twitch/messages/a%2Fb"
        );
        assert_eq!(
            Action::Ban { platform: Platform::YouTube, user_id: "UC1".into(), seconds: Some(600) }.request(),
            ("POST", "/api/v1/chat/youtube/bans".into(), vec![("user_id", "UC1".into()), ("duration", "600".into())])
        );
        assert_eq!(
            Action::Mode { platform: p, mode: Mode::Slow, value: 30 }.request().2,
            vec![("slow", "30".to_owned())]
        );
    }

    /// Sans compte, rien ne part et rien ne s'accumule.
    #[test]
    fn sans_compte() {
        let mut a = Actions::default();
        a.push(Action::Clear { platform: Platform::Twitch });
        assert!(a.busy());
        assert!(a.tick(None).is_none());
        assert!(!a.busy());
    }
}
