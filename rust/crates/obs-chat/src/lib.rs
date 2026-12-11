//! Multi-chat : messages et événements des plateformes de diffusion, lus
//! en direct et rassemblés dans un seul flux.
//!
//! Chaque chaîne suivie a son fil de connexion, qui envoie des [`Item`]
//! dans un canal commun ; l'interface les lit sans jamais bloquer.
//!
//! Plateformes :
//! - **Twitch** : le chat est lu sans compte, par le WebSocket IRC officiel
//!   (`irc-ws.chat.twitch.tv`, connexion anonyme `justinfan`). Les abonnements,
//!   réabonnements, abonnements offerts, raids, bits et annonces arrivent par
//!   la même connexion.
//! - **YouTube** et **TikTok** : la page publique du direct est ouverte dans le
//!   navigateur intégré de l'interface, qui transmet ce qu'elle reçoit à
//!   [`youtube`] et [`tiktok`].
//! - **StreamElements** et **Streamlabs** ([`socket`]) : follows et dons, avec
//!   le jeton personnel du streamer.
//! - **Kick** : le salon est trouvé par l'API publique (ça marche), mais la
//!   clé Pusher publique que le site utilisait est maintenant refusée : Kick
//!   passe par un nouveau système temps réel qui donne sa configuration à la
//!   connexion. Le lecteur des messages (chat, abonnements, hosts) est écrit
//!   et testé sur des messages réels, la connexion reste à refaire : la
//!   fenêtre ne propose pas Kick tant qu'elle ne marche pas.

pub mod extra;
pub mod kick;
pub mod site;
pub mod socket;
pub mod tiktok;
pub mod twitch;
pub mod youtube;

use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Platform {
    Twitch,
    YouTube,
    TikTok,
    Kick,
    /// Services de dons : pas de chat.
    StreamElements,
    Streamlabs,
}

impl Platform {
    /// Les plateformes qui ont un chat.
    pub const ALL: [Platform; 4] = [Platform::Twitch, Platform::YouTube, Platform::TikTok, Platform::Kick];

    pub fn label(self) -> &'static str {
        match self {
            Platform::Twitch => "Twitch",
            Platform::YouTube => "YouTube",
            Platform::TikTok => "TikTok",
            Platform::Kick => "Kick",
            Platform::StreamElements => "StreamElements",
            Platform::Streamlabs => "Streamlabs",
        }
    }

    /// Le chat est lu par une page du navigateur intégré (pas par un fil
    /// de connexion).
    pub fn by_page(self) -> bool {
        matches!(self, Platform::YouTube | Platform::TikTok)
    }

    /// Image d'une emote, sur le serveur de la plateforme.
    pub fn emote_url(self, id: &str) -> String {
        match self {
            Platform::Twitch => format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/2.0"),
            Platform::Kick => format!("https://files.kick.com/emotes/{id}/fullsize"),
            // L'identifiant est déjà l'adresse de l'image.
            _ => id.to_owned(),
        }
    }
}

/// Un morceau de message : texte, ou emote (identifiant et texte d'origine).
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Emote { id: String, code: String },
}

/// Un message de chat.
#[derive(Clone, Debug)]
pub struct Message {
    pub platform: Platform,
    pub channel: String,
    /// Identifiant du message sur la plateforme (pour les suppressions).
    pub id: String,
    pub user_id: String,
    pub user: String,
    pub color: Option<[u8; 3]>,
    /// Badges (`broadcaster`, `moderator`, `subscriber`, `vip`…).
    pub badges: Vec<String>,
    pub parts: Vec<Part>,
    /// Bits joints au message (0 sinon).
    pub bits: u32,
    pub time: SystemTime,
}

impl Message {
    /// Le texte brut, emotes comprises.
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .map(|p| match p {
                Part::Text(t) => t.as_str(),
                Part::Emote { code, .. } => code.as_str(),
            })
            .collect()
    }
}

/// Type d'événement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EventKind {
    /// Nouvel abonnement (`tier` : 1, 2, 3, ou 0 pour Prime).
    Sub { tier: u8 },
    /// Réabonnement : nombre de mois cumulés.
    Resub { tier: u8, months: u32 },
    /// Abonnements offerts à la communauté.
    GiftBomb { tier: u8, count: u32 },
    /// Abonnement offert à quelqu'un.
    Gift { tier: u8, recipient: String },
    /// Raid entrant, avec le nombre de spectateurs.
    Raid { viewers: u32 },
    /// Bits envoyés avec un message.
    Bits { amount: u32 },
    /// Annonce d'un modérateur.
    Announcement,
    /// Nouveau follow.
    Follow,
    /// Don ou Super Chat, montant écrit avec sa monnaie.
    Tip { amount: String },
    /// Cadeau TikTok : `count` fois `name`, valant `coins` pièces en tout.
    Present { name: String, count: u32, coins: u32 },
    /// Direct partagé (TikTok).
    Share,
}

impl EventKind {
    /// Famille, pour les filtres.
    pub fn family(&self) -> EventFamily {
        match self {
            EventKind::Sub { .. } | EventKind::Resub { .. } => EventFamily::Subs,
            EventKind::GiftBomb { .. } | EventKind::Gift { .. } => EventFamily::Gifts,
            EventKind::Raid { .. } => EventFamily::Raids,
            EventKind::Bits { .. } => EventFamily::Bits,
            EventKind::Announcement => EventFamily::Announcements,
            EventKind::Follow => EventFamily::Follows,
            EventKind::Tip { .. } => EventFamily::Tips,
            EventKind::Present { .. } => EventFamily::Presents,
            EventKind::Share => EventFamily::Shares,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventFamily {
    Subs,
    Gifts,
    Raids,
    Bits,
    Announcements,
    Follows,
    Tips,
    Presents,
    Shares,
}

impl EventFamily {
    pub const ALL: [EventFamily; 9] = [
        EventFamily::Follows,
        EventFamily::Subs,
        EventFamily::Gifts,
        EventFamily::Tips,
        EventFamily::Presents,
        EventFamily::Bits,
        EventFamily::Raids,
        EventFamily::Shares,
        EventFamily::Announcements,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EventFamily::Subs => "Abonnements",
            EventFamily::Gifts => "Abonnements offerts",
            EventFamily::Raids => "Raids",
            EventFamily::Bits => "Bits",
            EventFamily::Announcements => "Annonces",
            EventFamily::Follows => "Follows",
            EventFamily::Tips => "Dons et Super Chats",
            EventFamily::Presents => "Cadeaux TikTok",
            EventFamily::Shares => "Partages",
        }
    }
}

/// Un événement (abonnement, raid…).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub platform: Platform,
    pub channel: String,
    pub user: String,
    pub kind: EventKind,
    /// Message joint par la personne (réabonnement, bits, annonce).
    pub message: String,
    pub time: SystemTime,
}

/// État d'une connexion.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    Connected,
    /// Coupée ; nouvelle tentative prévue.
    Retrying(String),
    /// Pas de direct en ce moment : la page est revue régulièrement.
    Offline,
    /// Refusée (jeton faux, page qui demande une action) : rien ne sera
    /// retenté sans la personne.
    Refused(String),
    Stopped,
}

/// Ce qu'une connexion envoie.
#[derive(Clone, Debug)]
pub enum Item {
    Message(Message),
    Event(Event),
    /// Messages supprimés : tous ceux d'une personne (`user_id`), ou un seul.
    Deleted {
        platform: Platform,
        channel: String,
        user_id: Option<String>,
        message_id: Option<String>,
    },
    /// Le chat entier a été vidé par un modérateur.
    Cleared {
        platform: Platform,
        channel: String,
    },
    Status {
        platform: Platform,
        channel: String,
        status: Status,
    },
    /// Chiffres de la chaîne (seuls ceux qui ont changé).
    Stats {
        platform: Platform,
        channel: String,
        viewers: Option<u64>,
        likes: Option<u64>,
        followers: Option<u64>,
    },
    /// Numéro de la chaîne sur la plateforme (pour ses emotes tierces).
    Room {
        platform: Platform,
        channel: String,
        id: String,
    },
}

/// Une chaîne suivie.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Channel {
    pub platform: Platform,
    pub name: String,
}

/// Identifiants déjà vus : les [`Seen::MAX`] derniers.
#[derive(Default)]
pub struct Seen {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl Seen {
    const MAX: usize = 5000;

    /// Vrai la première fois que `id` passe.
    pub fn first(&mut self, id: &str) -> bool {
        if !self.set.insert(id.to_owned()) {
            return false;
        }
        self.order.push_back(id.to_owned());
        if self.order.len() > Self::MAX
            && let Some(old) = self.order.pop_front()
        {
            self.set.remove(&old);
        }
        true
    }
}

/// Connexions ouvertes et flux commun.
pub struct Hub {
    tx: Sender<Item>,
    rx: Receiver<Item>,
    running: Vec<(Channel, Arc<AtomicBool>)>,
}

impl Default for Hub {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, running: Vec::new() }
    }
}

impl Hub {
    /// Suit exactement ces chaînes : ouvre les nouvelles, ferme les autres.
    pub fn set_channels(&mut self, wanted: &[Channel]) {
        self.running.retain(|(c, stop)| {
            let keep = wanted.contains(c);
            if !keep {
                stop.store(true, Ordering::Release);
            }
            keep
        });
        for c in wanted.iter().filter(|c| matches!(c.platform, Platform::Twitch | Platform::Kick)) {
            if self.running.iter().any(|(r, _)| r == c) {
                continue;
            }
            let stop = Arc::new(AtomicBool::new(false));
            match c.platform {
                Platform::Twitch => twitch::spawn(c.name.clone(), self.tx.clone(), stop.clone()),
                Platform::Kick => kick::spawn(c.name.clone(), self.tx.clone(), stop.clone()),
                _ => continue,
            }
            self.running.push((c.clone(), stop));
        }
    }

    /// Entrée du flux commun, pour les pages et les services de dons.
    pub fn sender(&self) -> Sender<Item> {
        self.tx.clone()
    }

    /// Ce qui est arrivé depuis le dernier appel.
    pub fn drain(&self) -> Vec<Item> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        for (_, stop) in &self.running {
            stop.store(true, Ordering::Release);
        }
    }
}
