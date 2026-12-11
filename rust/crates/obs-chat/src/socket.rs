//! Follows et dons, par les services de dons que le streamer utilise déjà :
//! **StreamElements** (passerelle Astro, sujet `channel.activities`) et
//! **Streamlabs** (Socket API). Chacun donne un jeton personnel à coller ;
//! il n'est envoyé qu'au service qui l'a fourni.
//!
//! Les abonnements, bits et raids de Twitch et YouTube arrivent déjà par le
//! chat : seuls les follows et les dons sont pris ici. Les événements Kick
//! de StreamElements sont tous pris, le chat de Kick n'étant pas lu.

use crate::{Event, EventKind, Item, Platform, Seen, Status};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};

const ASTRO: &str = "wss://astro.streamelements.com/";
const STREAMLABS: &str = "wss://sockets.streamlabs.com/socket.io/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    StreamElements,
    Streamlabs,
}

impl Service {
    pub const ALL: [Service; 2] = [Service::StreamElements, Service::Streamlabs];

    pub fn platform(self) -> Platform {
        match self {
            Service::StreamElements => Platform::StreamElements,
            Service::Streamlabs => Platform::Streamlabs,
        }
    }

    pub fn label(self) -> &'static str {
        self.platform().label()
    }
}

/// Nombre écrit en texte (`"13.37"`) ou en nombre.
fn num(v: &Value) -> f64 {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn count(v: &Value) -> u32 {
    num(v).clamp(0.0, 1e6) as u32
}

/// « 4,20 € », « 4,20 $ », « 500 ¥ », sinon « 4,20 PLN ».
pub fn money(amount: f64, currency: &str) -> String {
    let code = currency.trim().to_ascii_uppercase();
    let sign = match code.as_str() {
        "EUR" => "€",
        "USD" => "$",
        "GBP" => "£",
        "JPY" => "¥",
        c => c,
    };
    let n = if code == "JPY" { format!("{amount:.0}") } else { format!("{amount:.2}").replace('.', ",") };
    format!("{n} {sign}").trim().to_owned()
}

/// Montant d'un texte (« 5,00 € », « $1,234.50 », « 500 ¥ »), en centièmes.
pub fn cents(s: &str) -> u64 {
    let digits: Vec<char> = s.chars().filter(|c| c.is_ascii_digit() || matches!(c, ',' | '.')).collect();
    // Un séparateur suivi de deux chiffres à la fin : les centimes.
    let tail = digits.iter().rposition(|c| !c.is_ascii_digit()).filter(|i| digits.len() - i == 3);
    let n: String = digits.iter().filter(|c| c.is_ascii_digit()).collect();
    let n: u64 = n.parse().unwrap_or(0);
    if tail.is_some() { n } else { n.saturating_mul(100) }
}

fn event(platform: Platform, channel: &str, user: &str, kind: EventKind, message: &str, time: SystemTime) -> Item {
    Item::Event(Event {
        platform,
        channel: channel.to_owned(),
        user: if user.trim().is_empty() { "Anonyme".to_owned() } else { user.trim().to_owned() },
        kind,
        message: message.to_owned(),
        time,
    })
}

/// Une activité StreamElements (`data` d'un message `channel.activities`).
pub fn streamelements(a: &Value, time: SystemTime) -> Option<Item> {
    let d = &a["data"];
    let user = d["displayName"].as_str().filter(|s| !s.is_empty()).or_else(|| d["username"].as_str()).unwrap_or("");
    let message = d["message"].as_str().unwrap_or("");
    let provider = a["provider"].as_str().unwrap_or("");
    let origin = match provider {
        "twitch" => Platform::Twitch,
        "youtube" => Platform::YouTube,
        "kick" => Platform::Kick,
        _ => Platform::StreamElements,
    };
    let kick = origin == Platform::Kick;
    let ev = |p: Platform, kind| Some(event(p, p.label(), user, kind, message, time));
    match a["type"].as_str().unwrap_or("") {
        "follow" => ev(origin, EventKind::Follow),
        // Sur YouTube, « s'abonner » (gratuit) est un follow.
        "subscriber" if origin == Platform::YouTube => ev(origin, EventKind::Follow),
        "tip" => ev(
            Platform::StreamElements,
            EventKind::Tip { amount: money(num(&d["amount"]), d["currency"].as_str().unwrap_or("")) },
        ),
        "subscriber" if kick => {
            let months = count(&d["amount"]);
            ev(origin, if months > 1 { EventKind::Resub { tier: 1, months } } else { EventKind::Sub { tier: 1 } })
        }
        "communityGiftPurchase" if kick => {
            ev(origin, EventKind::GiftBomb { tier: 1, count: count(&d["amount"]).max(1) })
        }
        "raid" | "host" if kick => ev(origin, EventKind::Raid { viewers: count(&d["amount"]) }),
        _ => None,
    }
}

/// Un événement Streamlabs (`{type, for, message: [...]}`).
pub fn streamlabs(v: &Value, time: SystemTime) -> Vec<Item> {
    let kind = v["type"].as_str().unwrap_or("");
    let from = v["for"].as_str().unwrap_or("");
    let origin = match from {
        "twitch_account" => Platform::Twitch,
        "youtube_account" => Platform::YouTube,
        "kick_account" => Platform::Kick,
        "tiktok_account" => Platform::TikTok,
        _ => Platform::Streamlabs,
    };
    // `message` est une liste, ou un seul objet.
    let list: Vec<&Value> = match &v["message"] {
        Value::Array(l) => l.iter().collect(),
        o @ Value::Object(_) => vec![o],
        _ => Vec::new(),
    };
    list.into_iter()
        .filter_map(|m| {
            let name = m["name"].as_str().or_else(|| m["from"].as_str()).unwrap_or("");
            match kind {
                "follow" => Some(event(origin, origin.label(), name, EventKind::Follow, "", time)),
                "donation" => {
                    let amount = m["formatted_amount"]
                        .as_str()
                        .or_else(|| m["formattedAmount"].as_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| money(num(&m["amount"]), m["currency"].as_str().unwrap_or("")));
                    let p = Platform::Streamlabs;
                    let text = m["message"].as_str().unwrap_or("");
                    Some(event(p, p.label(), name, EventKind::Tip { amount }, text, time))
                }
                _ => None,
            }
        })
        .collect()
}

/// Fin d'une connexion.
#[derive(Debug, PartialEq)]
enum End {
    /// Coupée : à refaire (avec ce jeton de reprise, s'il y en a un).
    Retry(String, Option<String>),
    /// Jeton refusé : inutile d'insister.
    Refused(String),
    Stopped,
}

type Ws = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

fn open(url: &str) -> Result<Ws, End> {
    let (ws, _) = tungstenite::connect(url).map_err(|e| match e {
        tungstenite::Error::Http(r) if matches!(r.status().as_u16(), 401 | 403) => {
            End::Refused("jeton refusé".to_owned())
        }
        // Pas l'erreur complète : elle peut contenir l'adresse, donc le jeton.
        tungstenite::Error::Http(r) => End::Retry(format!("réponse {}", r.status().as_u16()), None),
        _ => End::Retry("connexion impossible".to_owned(), None),
    })?;
    crate::twitch::set_timeout(&ws);
    Ok(ws)
}

/// Texte reçu, `None` si rien n'est arrivé pendant l'attente.
fn read(ws: &mut Ws) -> Result<Option<String>, End> {
    match ws.read() {
        Ok(tungstenite::Message::Text(t)) => Ok(Some(t.to_string())),
        Ok(tungstenite::Message::Close(_)) => Err(End::Retry("connexion fermée".to_owned(), None)),
        Ok(_) => Ok(None),
        Err(tungstenite::Error::Io(e))
            if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
        {
            Ok(None)
        }
        Err(_) => Err(End::Retry("connexion coupée".to_owned(), None)),
    }
}

fn send(ws: &mut Ws, text: String) -> Result<(), End> {
    ws.send(tungstenite::Message::text(text)).map_err(|_| End::Retry("connexion coupée".to_owned(), None))
}

struct Link<'a> {
    service: Service,
    token: &'a str,
    tx: &'a Sender<Item>,
    stop: &'a AtomicBool,
    seen: &'a mut Seen,
}

impl Link<'_> {
    fn status(&self, status: Status) {
        let platform = self.service.platform();
        let _ = self.tx.send(Item::Status { platform, channel: platform.label().to_owned(), status });
    }

    /// Passerelle Astro. Les PING du serveur sont rendus par tungstenite.
    fn astro(&mut self, url: &str, resume: Option<String>) -> Result<(), End> {
        let mut ws = match &resume {
            Some(t) => open(&format!("{url}?reconnect_token={t}"))?,
            None => open(url)?,
        };
        if resume.is_some() {
            // Les abonnements sont rétablis par le serveur.
            self.status(Status::Connected);
        } else {
            let ask = json!({"type": "subscribe", "nonce": "obs-rs", "data":
                {"topic": "channel.activities", "room": "", "token": self.token, "token_type": "jwt"}});
            send(&mut ws, ask.to_string())?;
        }
        let mut last = Instant::now();
        loop {
            if self.stop.load(Ordering::Acquire) {
                let _ = ws.close(None);
                return Err(End::Stopped);
            }
            let Some(t) = read(&mut ws)? else {
                // Un PING toutes les 30 s côté serveur ; le nôtre, toutes les
                // 60 s, découvre une connexion morte.
                if last.elapsed() > Duration::from_secs(60) {
                    last = Instant::now();
                    if ws.send(tungstenite::Message::Ping(Vec::new().into())).is_err() {
                        return Err(End::Retry("connexion coupée".to_owned(), None));
                    }
                }
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
            match v["type"].as_str().unwrap_or("") {
                "response" => match v["error"].as_str() {
                    Some("err_unauthorized" | "err_bad_request") => {
                        return Err(End::Refused("jeton refusé par StreamElements".to_owned()));
                    }
                    Some(_) => return Err(End::Retry("StreamElements indisponible".to_owned(), None)),
                    None => self.status(Status::Connected),
                },
                "message" if v["topic"] == "channel.activities" => {
                    let a = &v["data"];
                    let id = a["activityId"].as_str().or_else(|| v["id"].as_str()).unwrap_or("");
                    if (id.is_empty() || self.seen.first(id))
                        && let Some(i) = streamelements(a, SystemTime::now())
                        && self.tx.send(i).is_err()
                    {
                        return Err(End::Stopped);
                    }
                }
                "reconnect" => {
                    let t = v["data"]["reconnect_token"].as_str().map(str::to_owned);
                    return Err(End::Retry("redémarrage du serveur".to_owned(), t));
                }
                _ => {}
            }
        }
    }

    /// Socket API de Streamlabs (socket.io 2, engine.io 3).
    fn streamlabs(&mut self, url: &str) -> Result<(), End> {
        let mut ws = open(&format!("{url}?token={}&EIO=3&transport=websocket", self.token))?;
        let mut interval = Duration::from_secs(25);
        let mut last = Instant::now();
        let mut pong = Instant::now();
        loop {
            if self.stop.load(Ordering::Acquire) {
                let _ = ws.close(None);
                return Err(End::Stopped);
            }
            if last.elapsed() >= interval {
                last = Instant::now();
                send(&mut ws, "2".to_owned())?;
            }
            if pong.elapsed() > interval * 3 {
                return Err(End::Retry("plus de réponse".to_owned(), None));
            }
            let Some(t) = read(&mut ws)? else { continue };
            pong = Instant::now();
            if let Some(j) = t.strip_prefix('0') {
                let v: Value = serde_json::from_str(j).unwrap_or_default();
                if let Some(ms) = v["pingInterval"].as_u64() {
                    interval = Duration::from_millis(ms.clamp(1_000, 120_000));
                }
            } else if t.starts_with("40") {
                self.status(Status::Connected);
            } else if t.starts_with("44") {
                return Err(End::Refused("jeton refusé par Streamlabs".to_owned()));
            } else if t.starts_with("41") {
                // Streamlabs ferme ainsi une connexion au jeton faux.
                return Err(End::Refused("connexion refusée par Streamlabs : jeton à vérifier".to_owned()));
            } else if let Some(j) = t.strip_prefix("42") {
                let v: Value = serde_json::from_str(j).unwrap_or_default();
                if v[0] != "event" {
                    continue;
                }
                let e = &v[1];
                let id = e["event_id"].as_str().unwrap_or("");
                if !id.is_empty() && !self.seen.first(id) {
                    continue;
                }
                for i in streamlabs(e, SystemTime::now()) {
                    if self.tx.send(i).is_err() {
                        return Err(End::Stopped);
                    }
                }
            }
        }
    }
}

/// Suit les follows et dons d'un service, jusqu'à `stop`.
pub fn spawn(service: Service, token: String, tx: Sender<Item>, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || run(service, &token, &tx, &stop));
}

fn run(service: Service, token: &str, tx: &Sender<Item>, stop: &AtomicBool) {
    let mut seen = Seen::default();
    let mut link = Link { service, token, tx, stop, seen: &mut seen };
    let mut resume = None;
    let mut wait = 2;
    loop {
        link.status(Status::Connecting);
        let t0 = Instant::now();
        let end = match service {
            Service::StreamElements => link.astro(ASTRO, resume.take()),
            Service::Streamlabs => link.streamlabs(STREAMLABS),
        };
        match end {
            Ok(()) | Err(End::Stopped) => return link.status(Status::Stopped),
            Err(End::Refused(why)) => return link.status(Status::Refused(why)),
            Err(End::Retry(why, token)) => {
                resume = token;
                link.status(Status::Retrying(why));
            }
        }
        wait = if t0.elapsed() > Duration::from_secs(60) { 2 } else { (wait * 2).min(60) };
        let until = Instant::now() + Duration::from_secs(if resume.is_some() { 1 } else { wait });
        while Instant::now() < until {
            if stop.load(Ordering::Acquire) {
                return link.status(Status::Stopped);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc::channel;

    const T: SystemTime = SystemTime::UNIX_EPOCH;

    fn kind(i: Option<Item>) -> Option<(Platform, String, EventKind, String)> {
        match i? {
            Item::Event(e) => Some((e.platform, e.user, e.kind, e.message)),
            _ => None,
        }
    }

    #[test]
    fn montants() {
        assert_eq!(money(4.2, "EUR"), "4,20 €");
        assert_eq!(money(500.0, "jpy"), "500 ¥");
        assert_eq!(money(3.0, "PLN"), "3,00 PLN");
        for (s, c) in [("4,20 €", 420), ("$1,234.50", 123_450), ("500 ¥", 50_000), ("1 000 €", 100_000), ("", 0)] {
            assert_eq!(cents(s), c, "{s}");
        }
    }

    #[test]
    fn activites_streamelements() {
        let a = |t: &str, p: &str, d: Value| kind(streamelements(&json!({"type": t, "provider": p, "data": d}), T));
        assert_eq!(
            a("follow", "twitch", json!({"username": "lea", "displayName": "Léa"})),
            Some((Platform::Twitch, "Léa".into(), EventKind::Follow, String::new()))
        );
        assert_eq!(
            a("tip", "twitch", json!({"username": "max", "amount": 4.2, "currency": "EUR", "message": "bravo"})),
            Some((Platform::StreamElements, "max".into(), EventKind::Tip { amount: "4,20 €".into() }, "bravo".into()))
        );
        // Déjà lus par le chat.
        assert!(a("subscriber", "twitch", json!({"username": "x"})).is_none());
        assert!(a("superchat", "youtube", json!({"username": "x"})).is_none());
        assert!(matches!(a("subscriber", "youtube", json!({"username": "x"})), Some((_, _, EventKind::Follow, _))));
        // Kick : tout.
        assert!(matches!(
            a("subscriber", "kick", json!({"username": "x", "amount": 3})),
            Some((Platform::Kick, _, EventKind::Resub { tier: 1, months: 3 }, _))
        ));
    }

    #[test]
    fn evenements_streamlabs() {
        let v = json!({"type": "donation", "message": [{"name": "Zoé", "amount": "13.37",
            "formatted_amount": "$13.37", "message": "hey", "currency": "USD"}]});
        let out = streamlabs(&v, T);
        assert_eq!(
            kind(out.into_iter().next()),
            Some((Platform::Streamlabs, "Zoé".into(), EventKind::Tip { amount: "$13.37".into() }, "hey".into()))
        );
        let v = json!({"type": "follow", "for": "twitch_account", "message": [{"name": "a"}, {"name": "b"}]});
        assert_eq!(streamlabs(&v, T).len(), 2);
        assert!(streamlabs(&json!({"type": "subscription", "for": "twitch_account", "message": [{}]}), T).is_empty());
        assert!(streamlabs(&json!({}), T).is_empty());
    }

    /// Faux serveur : une connexion, jouée par `play`.
    fn server(play: impl FnOnce(tungstenite::WebSocket<std::net::TcpStream>) + Send + 'static) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/", l.local_addr().unwrap());
        std::thread::spawn(move || play(tungstenite::accept(l.accept().unwrap().0).unwrap()));
        url
    }

    #[test]
    fn connexion_streamelements() {
        let url = server(|mut ws| {
            let m: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!((m["type"].as_str(), m["data"]["token"].as_str()), (Some("subscribe"), Some("jeton")));
            for t in [
                json!({"type": "welcome", "data": {}}),
                json!({"type": "response", "nonce": "obs-rs", "data": {"topic": "channel.activities"}}),
                json!({"id": "1", "type": "message", "topic": "channel.activities", "data":
                    {"type": "follow", "provider": "twitch", "activityId": "a", "data": {"username": "lea"}}}),
                json!({"id": "2", "type": "message", "topic": "channel.activities", "data":
                    {"type": "follow", "provider": "twitch", "activityId": "a", "data": {"username": "lea"}}}),
                json!({"type": "reconnect", "data": {"reconnect_token": "suite"}}),
            ] {
                ws.send(tungstenite::Message::text(t.to_string())).unwrap();
            }
            std::thread::sleep(Duration::from_millis(500));
        });
        let (tx, rx) = channel();
        let (stop, mut seen) = (AtomicBool::new(false), Seen::default());
        let mut link = Link { service: Service::StreamElements, token: "jeton", tx: &tx, stop: &stop, seen: &mut seen };
        let end = link.astro(&url, None);
        assert_eq!(end, Err(End::Retry("redémarrage du serveur".into(), Some("suite".into()))));
        let got: Vec<Item> = rx.try_iter().collect();
        assert!(matches!(got[0], Item::Status { status: Status::Connected, .. }));
        assert_eq!(got.len(), 2, "le doublon est écarté");
    }

    #[test]
    fn jeton_refuse() {
        let url = server(|mut ws| {
            let _ = ws.read();
            let t = json!({"type": "response", "error": "err_unauthorized", "data": {}});
            ws.send(tungstenite::Message::text(t.to_string())).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        let (tx, _rx) = channel();
        let (stop, mut seen) = (AtomicBool::new(false), Seen::default());
        let mut link = Link { service: Service::StreamElements, token: "x", tx: &tx, stop: &stop, seen: &mut seen };
        assert!(matches!(link.astro(&url, None), Err(End::Refused(_))));
    }

    #[test]
    fn connexion_streamlabs() {
        let url = server(|mut ws| {
            for t in [
                r#"0{"sid":"x","pingInterval":1000,"pingTimeout":5000}"#,
                "40",
                r#"42["event",{"type":"donation","event_id":"e1","message":[{"name":"Max","formatted_amount":"5,00 €"}]}]"#,
                r#"42["event",{"type":"donation","event_id":"e1","message":[{"name":"Max","formatted_amount":"5,00 €"}]}]"#,
            ] {
                ws.send(tungstenite::Message::text(t)).unwrap();
            }
            // Le client envoie son battement.
            assert_eq!(ws.read().unwrap().to_text().unwrap(), "2");
            ws.send(tungstenite::Message::text("41")).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        let (tx, rx) = channel();
        let (stop, mut seen) = (AtomicBool::new(false), Seen::default());
        let mut link = Link { service: Service::Streamlabs, token: "x", tx: &tx, stop: &stop, seen: &mut seen };
        assert!(matches!(link.streamlabs(&url), Err(End::Refused(_))));
        let got: Vec<Item> = rx.try_iter().collect();
        assert!(matches!(got[0], Item::Status { status: Status::Connected, .. }));
        assert_eq!(got.len(), 2);
    }
}
