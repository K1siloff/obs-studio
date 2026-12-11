//! Chat et événements des chaînes liées au compte du site : un WebSocket du
//! site (`docs/compte-site.md`, partie 6), qui rassemble toutes les
//! plateformes. C'est par là que passe le chat de Kick, fermé aux lecteurs
//! sans compte.

use crate::{Event, EventKind, Item, Message, Part, Platform, Seen, Status};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};
use tungstenite::client::IntoClientRequest;

/// Ce que le site envoie.
#[derive(Clone, Debug)]
pub enum Feed {
    Item(Item),
    Status(Status),
    /// Jeton refusé : il en faut un autre, la connexion est finie.
    Unauthorized,
}

/// Texte d'un champ ; un nombre est accepté (identifiants).
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn count(v: &Value) -> u32 {
    v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

/// `#rrggbb`.
fn color(v: &Value) -> Option<[u8; 3]> {
    let h = v.as_str()?.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    let [_, r, g, b] = n.to_be_bytes();
    Some([r, g, b])
}

fn parts(v: &Value) -> Vec<Part> {
    let Some(list) = v["parts"].as_array() else { return vec![Part::Text(text(&v["text"]))] };
    list.iter()
        .filter_map(|p| match (p["text"].as_str(), p["emote"].as_str()) {
            (_, Some(id)) => Some(Part::Emote { id: id.to_owned(), code: text(&p["code"]) }),
            (Some(t), None) => Some(Part::Text(t.to_owned())),
            _ => None,
        })
        .collect()
}

fn kind(v: &Value) -> Option<EventKind> {
    let tier = || v["tier"].as_u64().unwrap_or(1).min(3) as u8;
    Some(match v["kind"].as_str()? {
        "follow" => EventKind::Follow,
        "sub" => EventKind::Sub { tier: tier() },
        "resub" => EventKind::Resub { tier: tier(), months: count(&v["months"]).max(1) },
        "gift_bomb" => EventKind::GiftBomb { tier: tier(), count: count(&v["count"]).max(1) },
        "gift" => EventKind::Gift { tier: tier(), recipient: text(&v["recipient"]) },
        "raid" => EventKind::Raid { viewers: count(&v["viewers"]) },
        "bits" => EventKind::Bits { amount: count(&v["amount"]) },
        "tip" => EventKind::Tip {
            amount: crate::socket::money(
                v["amount"].as_f64().filter(|a| a.is_finite())?,
                v["currency"].as_str().unwrap_or(""),
            ),
        },
        "present" => {
            EventKind::Present { name: text(&v["name"]), count: count(&v["count"]).max(1), coins: count(&v["coins"]) }
        }
        "share" => EventKind::Share,
        "announcement" => EventKind::Announcement,
        _ => return None,
    })
}

/// Un message du site. `None` : d'un type ou d'une plateforme inconnus.
pub fn parse(v: &Value, time: SystemTime) -> Option<Item> {
    let platform = match v["platform"].as_str()? {
        "twitch" => Platform::Twitch,
        "youtube" => Platform::YouTube,
        "tiktok" => Platform::TikTok,
        "kick" => Platform::Kick,
        _ => return None,
    };
    let channel = v["channel"].as_str()?.trim_start_matches('@').to_lowercase();
    let filled = |k: &str| Some(text(&v[k])).filter(|s| !s.is_empty());
    Some(match v["type"].as_str()? {
        "message" => Item::Message(Message {
            platform,
            channel,
            id: text(&v["id"]),
            user_id: text(&v["user_id"]),
            user: filled("user")?,
            color: color(&v["color"]),
            badges: v["badges"].as_array().map_or_else(Vec::new, |l| l.iter().map(text).collect()),
            parts: parts(v),
            bits: count(&v["bits"]),
            time,
        }),
        "event" => Item::Event(Event {
            platform,
            channel,
            user: filled("user").unwrap_or_else(|| "Anonyme".to_owned()),
            kind: kind(v)?,
            message: text(&v["message"]),
            time,
        }),
        "deleted" => {
            let (user_id, message_id) = (filled("user_id"), filled("message_id"));
            if user_id.is_none() && message_id.is_none() {
                return None;
            }
            Item::Deleted { platform, channel, user_id, message_id }
        }
        "cleared" => Item::Cleared { platform, channel },
        "stats" => Item::Stats {
            platform,
            channel,
            viewers: v["viewers"].as_u64(),
            likes: v["likes"].as_u64(),
            followers: v["followers"].as_u64(),
        },
        _ => return None,
    })
}

/// Adresse du WebSocket d'un site (`https://…` ou `http://…`).
pub fn address(site: &str) -> String {
    format!("ws{}/api/v1/events", site.strip_prefix("http").unwrap_or(site))
}

/// Suit les chaînes liées jusqu'à `stop`.
pub fn spawn(site: &str, token: String, tx: Sender<Feed>, stop: Arc<AtomicBool>) {
    let url = address(site);
    std::thread::spawn(move || run(&url, &token, &tx, &stop));
}

/// Fin d'une connexion.
enum End {
    Retry(String),
    Unauthorized,
    Stopped,
}

fn run(url: &str, token: &str, tx: &Sender<Feed>, stop: &AtomicBool) {
    let mut seen = Seen::default();
    let mut wait = 2;
    loop {
        if tx.send(Feed::Status(Status::Connecting)).is_err() {
            return;
        }
        let t0 = Instant::now();
        match listen(url, token, tx, stop, &mut seen) {
            End::Stopped => return,
            End::Unauthorized => {
                let _ = tx.send(Feed::Unauthorized);
                return;
            }
            End::Retry(why) => {
                let _ = tx.send(Feed::Status(Status::Retrying(why)));
            }
        }
        wait = if t0.elapsed() > Duration::from_secs(60) { 2 } else { (wait * 2).min(60) };
        let until = Instant::now() + Duration::from_secs(wait);
        while Instant::now() < until {
            if stop.load(Ordering::Acquire) {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn listen(url: &str, token: &str, tx: &Sender<Feed>, stop: &AtomicBool, seen: &mut Seen) -> End {
    let cut = || End::Retry("connexion coupée".to_owned());
    let Ok(mut req) = url.into_client_request() else { return End::Retry("adresse invalide".to_owned()) };
    let Ok(auth) = format!("Bearer {token}").parse() else { return End::Unauthorized };
    req.headers_mut().insert("Authorization", auth);
    let mut ws = match tungstenite::connect(req) {
        Ok((ws, _)) => ws,
        Err(tungstenite::Error::Http(r)) => {
            return match r.status().as_u16() {
                401 | 403 => End::Unauthorized,
                s => End::Retry(format!("réponse {s} du site")),
            };
        }
        Err(_) => return End::Retry("site injoignable".to_owned()),
    };
    crate::twitch::set_timeout(&ws);
    if tx.send(Feed::Status(Status::Connected)).is_err() {
        return End::Stopped;
    }
    let mut ping = Instant::now();
    let mut heard = Instant::now();
    loop {
        if stop.load(Ordering::Acquire) {
            let _ = ws.close(None);
            return End::Stopped;
        }
        if ping.elapsed() > Duration::from_secs(30) {
            ping = Instant::now();
            if ws.send(tungstenite::Message::Ping(Vec::new().into())).is_err() {
                return cut();
            }
        }
        // Trois battements sans réponse : la connexion est morte.
        if heard.elapsed() > Duration::from_secs(95) {
            return cut();
        }
        let t = match ws.read() {
            Ok(tungstenite::Message::Text(t)) => t,
            Ok(tungstenite::Message::Close(f)) => {
                // 4001 : jeton périmé ou révoqué.
                return match f {
                    Some(f) if u16::from(f.code) == 4001 => End::Unauthorized,
                    _ => End::Retry("connexion fermée".to_owned()),
                };
            }
            Ok(_) => {
                heard = Instant::now();
                continue;
            }
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                continue;
            }
            Err(_) => return cut(),
        };
        heard = Instant::now();
        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
        // Un message rejoué après une coupure ne compte qu'une fois.
        let id = text(&v["id"]);
        let known = !id.is_empty()
            && matches!(v["type"].as_str(), Some("message" | "event"))
            && !seen.first(&format!("{}:{}:{id}", v["type"], v["platform"]));
        if !known
            && let Some(i) = parse(&v, SystemTime::now())
            && tx.send(Feed::Item(i)).is_err()
        {
            return End::Stopped;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::TcpListener;
    use std::sync::mpsc::channel;

    const T: SystemTime = SystemTime::UNIX_EPOCH;

    #[test]
    fn messages_du_site() {
        let v = json!({"type": "message", "platform": "kick", "channel": "Moi", "id": 12, "user_id": "7",
            "user": "Léa", "color": "#ff8000", "badges": ["moderator"],
            "parts": [{"text": "salut "}, {"emote": "37226", "code": "KEKW"}]});
        let Some(Item::Message(m)) = parse(&v, T) else { panic!("message") };
        assert_eq!((m.platform, m.channel.as_str(), m.id.as_str()), (Platform::Kick, "moi", "12"));
        assert_eq!((m.color, m.text()), (Some([255, 128, 0]), "salut KEKW".to_owned()));
        let v = json!({"type": "message", "platform": "youtube", "channel": "@moi", "user": "a", "text": "oui"});
        assert!(matches!(parse(&v, T), Some(Item::Message(m)) if m.text() == "oui" && m.channel == "moi"));
    }

    #[test]
    fn evenements_du_site() {
        let k = |v: Value| match parse(&v, T) {
            Some(Item::Event(e)) => Some(e.kind),
            _ => None,
        };
        let e = |x: Value| {
            let mut v = json!({"type": "event", "platform": "kick", "channel": "moi", "user": "Max"});
            v.as_object_mut().unwrap().extend(x.as_object().unwrap().clone());
            k(v)
        };
        assert_eq!(e(json!({"kind": "follow"})), Some(EventKind::Follow));
        assert_eq!(e(json!({"kind": "sub", "tier": 0})), Some(EventKind::Sub { tier: 0 }));
        assert_eq!(e(json!({"kind": "resub", "months": 4})), Some(EventKind::Resub { tier: 1, months: 4 }));
        assert_eq!(e(json!({"kind": "raid", "viewers": 30})), Some(EventKind::Raid { viewers: 30 }));
        assert_eq!(
            e(json!({"kind": "tip", "amount": 5.5, "currency": "EUR"})),
            Some(EventKind::Tip { amount: "5,50 €".into() })
        );
        assert_eq!(
            e(json!({"kind": "present", "name": "Rose", "count": 3, "coins": 3})),
            Some(EventKind::Present { name: "Rose".into(), count: 3, coins: 3 })
        );
        assert!(e(json!({"kind": "inconnu"})).is_none());
        assert!(parse(&json!({"type": "event", "platform": "x", "channel": "a", "kind": "follow"}), T).is_none());
        let del = json!({"type": "deleted", "platform": "kick", "channel": "moi", "message_id": "m1"});
        assert!(matches!(parse(&del, T), Some(Item::Deleted { user_id: None, message_id: Some(m), .. }) if m == "m1"));
    }

    #[test]
    fn adresse_du_flux() {
        assert_eq!(address("https://site.fr"), "wss://site.fr/api/v1/events");
        assert_eq!(address("http://127.0.0.1:80/x"), "ws://127.0.0.1:80/x/api/v1/events");
    }

    /// Connexion avec le jeton, doublon écarté, puis jeton refusé.
    #[test]
    #[allow(clippy::result_large_err)]
    fn connexion_au_site() {
        use tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = address(&format!("http://{}", l.local_addr().unwrap()));
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let ws = tungstenite::accept_hdr(s, |r: &Request, resp: Response| {
                    assert_eq!(r.uri().path(), "/api/v1/events");
                    if r.headers().get("authorization").is_some_and(|a| a == "Bearer bon") {
                        return Ok(resp);
                    }
                    let mut no = ErrorResponse::new(None);
                    *no.status_mut() = tungstenite::http::StatusCode::UNAUTHORIZED;
                    Err(no)
                });
                let Ok(mut ws) = ws else { continue };
                for _ in 0..2 {
                    let m = json!({"type": "message", "platform": "kick", "channel": "moi", "id": "1",
                        "user": "Max", "text": "hey"});
                    ws.send(tungstenite::Message::text(m.to_string())).unwrap();
                }
                let close = tungstenite::protocol::CloseFrame { code: 4001.into(), reason: "".into() };
                let _ = ws.close(Some(close));
                let _ = ws.flush();
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        let (tx, rx) = channel();
        let stop = AtomicBool::new(false);
        run(&url, "bon", &tx, &stop);
        let got: Vec<Feed> = rx.try_iter().collect();
        assert!(matches!(
            got.as_slice(),
            [
                Feed::Status(Status::Connecting),
                Feed::Status(Status::Connected),
                Feed::Item(Item::Message(_)),
                Feed::Unauthorized
            ]
        ));
        run(&url, "mauvais", &tx, &stop);
        let got: Vec<Feed> = rx.try_iter().collect();
        assert!(matches!(got.as_slice(), [Feed::Status(Status::Connecting), Feed::Unauthorized]), "{got:?}");
    }
}
