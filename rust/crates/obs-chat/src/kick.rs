//! Chat Kick, lu sans compte : le numéro du salon vient de l'API publique
//! (`kick.com/api/v2/channels/<chaîne>`), puis les messages arrivent par le
//! WebSocket Pusher public du site (`chatrooms.<n>.v2`).

use crate::{Event, EventKind, Item, Message, Part, Platform, Status};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};
use tungstenite::stream::MaybeTlsStream;

/// Clé publique Pusher du site de Kick (la même pour tous les visiteurs).
const PUSHER: &str = "wss://ws-us2.pusher.com/app/32cbd69e4b950bf97679?protocol=7&client=js&version=8.4.0&flash=false";
const AGENT: &str = "Mozilla/5.0 (compatible; obs-rs-studio)";

/// Numéros de la chaîne et de son salon de chat.
pub fn resolve(slug: &str) -> Result<(u64, u64), String> {
    let url = format!("https://kick.com/api/v2/channels/{slug}");
    let mut resp = ureq::get(&url).header("User-Agent", AGENT).call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => "chaîne introuvable sur Kick".to_owned(),
        e => format!("API de Kick injoignable : {e}"),
    })?;
    let body = resp.body_mut().read_to_string().map_err(|e| format!("réponse illisible : {e}"))?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "réponse de Kick inattendue".to_owned())?;
    let chatroom = v["chatroom"]["id"].as_u64().ok_or("salon de chat introuvable")?;
    let channel = v["id"].as_u64().unwrap_or(0);
    Ok((channel, chatroom))
}

/// `#RRGGBB`.
fn color(v: &str) -> Option<[u8; 3]> {
    let h = v.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

/// Découpe `salut [emote:37226:KEKW]` en texte et emotes.
pub fn split_emotes(content: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut rest = content;
    while let Some(i) = rest.find("[emote:") {
        let after = &rest[i + 7..];
        let Some(end) = after.find(']') else { break };
        let inner = &after[..end];
        let Some((id, code)) = inner.split_once(':') else {
            // Pas une emote : on garde le texte tel quel.
            parts.push(Part::Text(rest[..i + 7].to_owned()));
            rest = after;
            continue;
        };
        if i > 0 {
            parts.push(Part::Text(rest[..i].to_owned()));
        }
        parts.push(Part::Emote { id: id.to_owned(), code: code.to_owned() });
        rest = &after[end + 1..];
    }
    if !rest.is_empty() {
        parts.push(Part::Text(rest.to_owned()));
    }
    // Fusionne les textes voisins.
    let mut out: Vec<Part> = Vec::new();
    for p in parts {
        match (out.last_mut(), p) {
            (Some(Part::Text(a)), Part::Text(b)) => a.push_str(&b),
            (_, p) => out.push(p),
        }
    }
    out
}

/// Ce qu'un événement Pusher apporte (`event`, `data` déjà décodé).
pub fn items(channel: &str, event: &str, data: &Value, time: SystemTime) -> Vec<Item> {
    let platform = Platform::Kick;
    let ch = || channel.to_owned();
    let s = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let name = event.rsplit('\\').next().unwrap_or(event);
    match name {
        "ChatMessageEvent" => {
            let sender = &data["sender"];
            let badges = sender["identity"]["badges"]
                .as_array()
                .map(|a| a.iter().filter_map(|b| b["type"].as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            vec![Item::Message(Message {
                platform,
                channel: ch(),
                id: s(&data["id"]),
                user_id: sender["id"].as_u64().map(|n| n.to_string()).unwrap_or_default(),
                user: s(&sender["username"]),
                color: color(sender["identity"]["color"].as_str().unwrap_or("")),
                badges,
                parts: split_emotes(data["content"].as_str().unwrap_or("")),
                bits: 0,
                time,
            })]
        }
        "MessageDeletedEvent" => {
            vec![Item::Deleted { platform, channel: ch(), user_id: None, message_id: Some(s(&data["message"]["id"])) }]
        }
        "UserBannedEvent" => vec![Item::Deleted {
            platform,
            channel: ch(),
            user_id: data["user"]["id"].as_u64().map(|n| n.to_string()),
            message_id: None,
        }],
        "ChatroomClearEvent" => vec![Item::Cleared { platform, channel: ch() }],
        "SubscriptionEvent" => {
            let months = data["months"].as_u64().unwrap_or(1) as u32;
            let kind = if months > 1 { EventKind::Resub { tier: 1, months } } else { EventKind::Sub { tier: 1 } };
            vec![Item::Event(Event {
                platform,
                channel: ch(),
                user: s(&data["username"]),
                kind,
                message: String::new(),
                time,
            })]
        }
        "GiftedSubscriptionsEvent" => {
            let names: Vec<String> = data["gifted_usernames"]
                .as_array()
                .map(|a| a.iter().filter_map(|n| n.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            let kind = match names.as_slice() {
                [one] => EventKind::Gift { tier: 1, recipient: one.clone() },
                _ => EventKind::GiftBomb { tier: 1, count: names.len() as u32 },
            };
            vec![Item::Event(Event {
                platform,
                channel: ch(),
                user: s(&data["gifter_username"]),
                kind,
                message: String::new(),
                time,
            })]
        }
        "StreamHostEvent" => vec![Item::Event(Event {
            platform,
            channel: ch(),
            user: s(&data["host_username"]),
            kind: EventKind::Raid { viewers: data["number_viewers"].as_u64().unwrap_or(0) as u32 },
            message: s(&data["optional_message"]),
            time,
        })],
        _ => Vec::new(),
    }
}

pub fn spawn(channel: String, tx: Sender<Item>, stop: Arc<AtomicBool>) {
    let name = format!("kick-{channel}");
    let _ = std::thread::Builder::new().name(name).spawn(move || run(channel, tx, stop));
}

fn status(tx: &Sender<Item>, channel: &str, status: Status) {
    let _ = tx.send(Item::Status { platform: Platform::Kick, channel: channel.to_owned(), status });
}

fn run(channel: String, tx: Sender<Item>, stop: Arc<AtomicBool>) {
    let slug = channel.trim().to_lowercase();
    let mut delay = Duration::from_secs(2);
    while !stop.load(Ordering::Acquire) {
        status(&tx, &channel, Status::Connecting);
        let started = Instant::now();
        let r = resolve(&slug).and_then(|(_, room)| session(room, &channel, &tx, &stop));
        if stop.load(Ordering::Acquire) {
            break;
        }
        if started.elapsed() > Duration::from_secs(60) {
            delay = Duration::from_secs(2);
        }
        status(&tx, &channel, Status::Retrying(r.err().unwrap_or_else(|| "connexion fermée".into())));
        let until = Instant::now() + delay;
        while Instant::now() < until && !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(200));
        }
        delay = (delay * 2).min(Duration::from_secs(120));
    }
    status(&tx, &channel, Status::Stopped);
}

fn session(room: u64, channel: &str, tx: &Sender<Item>, stop: &AtomicBool) -> Result<(), String> {
    use tungstenite::Message as Ws;
    let (mut ws, _) = tungstenite::connect(PUSHER).map_err(|e| format!("connexion impossible : {e}"))?;
    let t = Some(Duration::from_millis(300));
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(t);
        }
        MaybeTlsStream::Rustls(s) => {
            let _ = s.get_ref().set_read_timeout(t);
        }
        _ => {}
    }
    let debug = std::env::var_os("OBS_CHAT_DEBUG").is_some();
    let mut last = Instant::now();
    let mut ping_sent: Option<Instant> = None;
    let mut timeout = Duration::from_secs(120);
    loop {
        if stop.load(Ordering::Acquire) {
            let _ = ws.close(None);
            return Ok(());
        }
        // Pusher : un ping quand rien n'arrive, une réponse attendue sous 30 s.
        if ping_sent.is_none() && last.elapsed() > timeout {
            let _ = ws.send(Ws::text(r#"{"event":"pusher:ping","data":{}}"#));
            ping_sent = Some(Instant::now());
        }
        if ping_sent.is_some_and(|t| t.elapsed() > Duration::from_secs(30)) {
            return Err("plus de réponse de Kick".into());
        }
        let msg = match ws.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                continue;
            }
            Err(e) => return Err(format!("connexion coupée : {e}")),
        };
        last = Instant::now();
        ping_sent = None;
        let Ws::Text(text) = msg else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let event = v["event"].as_str().unwrap_or("");
        // `data` est une chaîne JSON dans une chaîne JSON.
        let data: Value = match &v["data"] {
            Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
            d => d.clone(),
        };
        match event {
            "pusher:connection_established" => {
                if let Some(t) = data["activity_timeout"].as_u64() {
                    timeout = Duration::from_secs(t.clamp(10, 300));
                }
                let sub = serde_json::json!({
                    "event": "pusher:subscribe",
                    "data": { "auth": "", "channel": format!("chatrooms.{room}.v2") }
                });
                ws.send(Ws::text(sub.to_string())).map_err(|e| format!("envoi impossible : {e}"))?;
            }
            "pusher:ping" => {
                let _ = ws.send(Ws::text(r#"{"event":"pusher:pong","data":{}}"#));
            }
            "pusher_internal:subscription_succeeded" => status(tx, channel, Status::Connected),
            "pusher:error" => return Err(format!("erreur Pusher : {}", data["message"].as_str().unwrap_or("?"))),
            _ => {
                let out = items(channel, event, &data, SystemTime::now());
                if debug && out.is_empty() && !event.starts_with("pusher") {
                    eprintln!("kick : événement non lu {event}");
                }
                for item in out {
                    let _ = tx.send(item);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emotes_de_kick() {
        assert_eq!(
            split_emotes("salut [emote:37226:KEKW] ça va [emote:1:A]"),
            vec![
                Part::Text("salut ".into()),
                Part::Emote { id: "37226".into(), code: "KEKW".into() },
                Part::Text(" ça va ".into()),
                Part::Emote { id: "1".into(), code: "A".into() },
            ]
        );
        assert_eq!(split_emotes("[emote:cassé"), vec![Part::Text("[emote:cassé".into())]);
    }

    #[test]
    fn message_et_evenements() {
        let data = serde_json::json!({
            "id": "m1", "chatroom_id": 668, "content": "gg [emote:1:EZ]", "type": "message",
            "sender": { "id": 5, "username": "Lea", "identity": { "color": "#E9113C",
                "badges": [{ "type": "subscriber", "text": "Abonné", "count": 3 }] } }
        });
        let out = items("xqc", "App\\Events\\ChatMessageEvent", &data, SystemTime::UNIX_EPOCH);
        let Item::Message(m) = &out[0] else { panic!() };
        assert_eq!((m.user.as_str(), m.user_id.as_str(), m.id.as_str()), ("Lea", "5", "m1"));
        assert_eq!(m.color, Some([0xe9, 0x11, 0x3c]));
        assert_eq!(m.badges, vec!["subscriber"]);
        assert_eq!(m.text(), "gg EZ");

        let gift = serde_json::json!({ "gifted_usernames": ["a", "b", "c"], "gifter_username": "Max" });
        let out = items("xqc", "App\\Events\\GiftedSubscriptionsEvent", &gift, SystemTime::UNIX_EPOCH);
        assert!(
            matches!(&out[0], Item::Event(e) if e.kind == EventKind::GiftBomb { tier: 1, count: 3 } && e.user == "Max")
        );

        let sub = serde_json::json!({ "username": "Zoe", "months": 6 });
        let out = items("xqc", "App\\Events\\SubscriptionEvent", &sub, SystemTime::UNIX_EPOCH);
        assert!(matches!(&out[0], Item::Event(e) if e.kind == EventKind::Resub { tier: 1, months: 6 }));

        let host = serde_json::json!({ "host_username": "Raideur", "number_viewers": 120, "optional_message": "" });
        let out = items("xqc", "App\\Events\\StreamHostEvent", &host, SystemTime::UNIX_EPOCH);
        assert!(matches!(&out[0], Item::Event(e) if e.kind == EventKind::Raid { viewers: 120 }));

        let del = serde_json::json!({ "id": "x", "message": { "id": "m1" } });
        let out = items("xqc", "App\\Events\\MessageDeletedEvent", &del, SystemTime::UNIX_EPOCH);
        assert!(matches!(&out[0], Item::Deleted { message_id: Some(m), .. } if m == "m1"));
    }
}
