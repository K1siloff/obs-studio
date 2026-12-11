//! Chat d'un direct YouTube. La fenêtre de chat publique du direct est
//! ouverte dans le navigateur intégré (`obs-app/data/chat/youtube.js`) ;
//! ce module lit les réponses qu'elle reçoit : messages, Super Chats,
//! Super Stickers, nouveaux membres, abonnements offerts, suppressions, et
//! le nombre de spectateurs.

use crate::{Event, EventKind, Item, Message, Part, Platform, Seen};
use serde_json::Value;
use std::time::{Duration, SystemTime};

/// Texte d'un champ YouTube : `simpleText`, ou la suite des `runs`.
fn text(v: &Value) -> String {
    if let Some(s) = v["simpleText"].as_str() {
        return s.to_owned();
    }
    let mut out = String::new();
    for r in v["runs"].as_array().into_iter().flatten() {
        if let Some(t) = r["text"].as_str() {
            out.push_str(t);
        } else if let Some(e) = r["emoji"]["shortcuts"][0].as_str() {
            out.push_str(e);
        }
    }
    out
}

/// Morceaux d'un message : les émojis ordinaires restent du texte, ceux
/// de la chaîne ou de YouTube deviennent des images.
fn parts(v: &Value) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut push = |p: Part| match (out.last_mut(), p) {
        (Some(Part::Text(a)), Part::Text(b)) => a.push_str(&b),
        (_, p) => out.push(p),
    };
    if let Some(s) = v["simpleText"].as_str() {
        push(Part::Text(s.to_owned()));
    }
    for r in v["runs"].as_array().into_iter().flatten() {
        if let Some(t) = r["text"].as_str() {
            push(Part::Text(t.to_owned()));
            continue;
        }
        let e = &r["emoji"];
        let id = e["emojiId"].as_str().unwrap_or("");
        let custom = e["isCustomEmoji"].as_bool().unwrap_or(false);
        let url = e["image"]["thumbnails"].as_array().and_then(|t| t.last()).and_then(|t| t["url"].as_str());
        match url {
            Some(u) if custom && u.starts_with("https://") => {
                let code = e["shortcuts"][0].as_str().unwrap_or(":emoji:").to_owned();
                push(Part::Emote { id: u.to_owned(), code });
            }
            _ if !id.is_empty() => push(Part::Text(id.to_owned())),
            _ => {}
        }
    }
    out
}

fn badges(v: &Value) -> Vec<String> {
    v["authorBadges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let b = &b["liveChatAuthorBadgeRenderer"];
            match b["icon"]["iconType"].as_str() {
                Some("OWNER") => Some("broadcaster"),
                Some("MODERATOR") => Some("moderator"),
                Some("VERIFIED") => Some("verified"),
                _ if b["customThumbnail"].is_object() => Some("subscriber"),
                _ => None,
            }
        })
        .map(str::to_owned)
        .collect()
}

/// Premier nombre d'un texte (« Membre depuis 6 mois », « 1 234 »).
fn number(s: &str) -> Option<u64> {
    let mut digits = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if !digits.is_empty() && !matches!(c, ' ' | '\u{a0}' | '\u{202f}' | ',' | '.') {
            break;
        }
    }
    digits.parse().ok()
}

/// Lecteur d'un chat, qui se souvient des messages déjà vus (l'historique
/// revient à chaque ouverture de la page).
pub struct Reader {
    seen: Seen,
    /// Ce qui est plus ancien n'est pas repris : l'historique de la page ne
    /// doit pas relancer des alertes.
    since: SystemTime,
}

impl Reader {
    pub fn new(since: SystemTime) -> Self {
        Self { seen: Seen::default(), since }
    }

    /// Ce qu'apporte une réponse du chat (`get_live_chat`, ou la page
    /// elle-même).
    pub fn chat(&mut self, v: &Value, channel: &str) -> Vec<Item> {
        let list =
            v["actions"].as_array().or_else(|| v["continuationContents"]["liveChatContinuation"]["actions"].as_array());
        let mut out = Vec::new();
        for a in list.into_iter().flatten() {
            out.extend(self.action(a, channel));
        }
        out
    }

    fn action(&mut self, a: &Value, channel: &str) -> Vec<Item> {
        let platform = Platform::YouTube;
        let ch = || channel.to_owned();
        let deleted = |user_id: Option<&str>, message_id: Option<&str>| {
            vec![Item::Deleted {
                platform,
                channel: ch(),
                user_id: user_id.map(str::to_owned),
                message_id: message_id.map(str::to_owned),
            }]
        };
        for k in ["removeChatItemAction", "markChatItemAsDeletedAction"] {
            if let Some(id) = a[k]["targetItemId"].as_str() {
                return deleted(None, Some(id));
            }
        }
        for k in ["removeChatItemByAuthorAction", "markChatItemsByAuthorAsDeletedAction"] {
            if let Some(id) = a[k]["externalChannelId"].as_str() {
                return deleted(Some(id), None);
            }
        }
        let Some((kind, r)) = a["addChatItemAction"]["item"].as_object().and_then(|o| o.iter().next()) else {
            return Vec::new();
        };
        let id = r["id"].as_str().unwrap_or("");
        if !id.is_empty() && !self.seen.first(id) {
            return Vec::new();
        }
        let time = r["timestampUsec"]
            .as_str()
            .and_then(|t| t.parse().ok())
            .map_or_else(SystemTime::now, |us| SystemTime::UNIX_EPOCH + Duration::from_micros(us));
        if time < self.since {
            return Vec::new();
        }
        let user = text(&r["authorName"]);
        let event = |user: String, kind: EventKind, message: String| {
            vec![Item::Event(Event { platform, channel: ch(), user, kind, message, time })]
        };
        match kind.as_str() {
            "liveChatTextMessageRenderer" => vec![Item::Message(Message {
                platform,
                channel: ch(),
                id: id.to_owned(),
                user_id: r["authorExternalChannelId"].as_str().unwrap_or("").to_owned(),
                user,
                color: None,
                badges: badges(r),
                parts: parts(&r["message"]),
                bits: 0,
                time,
            })],
            "liveChatPaidMessageRenderer" => {
                event(user, EventKind::Tip { amount: text(&r["purchaseAmountText"]) }, text(&r["message"]))
            }
            "liveChatPaidStickerRenderer" => {
                let label = r["sticker"]["accessibility"]["accessibilityData"]["label"].as_str().unwrap_or("");
                event(user, EventKind::Tip { amount: text(&r["purchaseAmountText"]) }, label.to_owned())
            }
            "liveChatMembershipItemRenderer" => {
                // Anniversaire (« Membre depuis 6 mois ») ou nouveau membre.
                let months = number(&text(&r["headerPrimaryText"])).unwrap_or(0).min(10_000) as u32;
                let kind = if months > 0 { EventKind::Resub { tier: 1, months } } else { EventKind::Sub { tier: 1 } };
                event(user, kind, text(&r["message"]))
            }
            "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer" => {
                let h = &r["header"]["liveChatSponsorshipsHeaderRenderer"];
                let count = number(&text(&h["primaryText"])).unwrap_or(1).min(1_000_000) as u32;
                event(text(&h["authorName"]), EventKind::GiftBomb { tier: 1, count }, String::new())
            }
            _ => Vec::new(),
        }
    }
}

/// Nombre de spectateurs d'une réponse `updated_metadata`.
pub fn viewers(v: &Value) -> Option<u64> {
    v["frameworkUpdates"]["entityBatchUpdate"]["mutations"]
        .as_array()?
        .iter()
        .find_map(|m| m["payload"]["viewCountEntity"]["viewCountNumber"].as_str()?.parse().ok())
}

/// Ce que la personne a tapé pour suivre une chaîne YouTube : `@pseudo`,
/// l'identifiant d'une chaîne (`UC…`) ou d'un direct (`v=…`).
pub fn normalize(input: &str) -> Result<String, &'static str> {
    const BAD: &str = "un pseudo YouTube (@nom), l'adresse d'une chaîne ou celle d'un direct";
    let s = input.trim();
    let ok = |t: &str, extra: &str| {
        !t.is_empty() && t.len() <= 60 && t.chars().all(|c| c.is_alphanumeric() || extra.contains(c))
    };
    let handle = |n: &str| ok(n, "._-").then(|| format!("@{}", n.to_lowercase())).ok_or(BAD);
    let video = |id: &str| (id.len() == 11 && ok(id, "_-")).then(|| format!("v={id}")).ok_or(BAD);
    if let Some(i) = s.find("v=") {
        return video(s[i + 2..].split(['&', '#']).next().unwrap_or(""));
    }
    if let Some((_, rest)) = s.split_once("youtu.be/") {
        return video(rest.split(['?', '#', '/']).next().unwrap_or(""));
    }
    let Some((_, rest)) = s.split_once("youtube.com/") else {
        return match s {
            _ if s.starts_with("UC") && s.len() == 24 && ok(s, "_-") => Ok(s.to_owned()),
            _ => handle(s.trim_start_matches('@')),
        };
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let mut seg = rest.split('/').filter(|x| !x.is_empty());
    match seg.next() {
        Some("live" | "shorts" | "embed") => video(seg.next().unwrap_or("")),
        Some("channel") => seg.next().filter(|c| ok(c, "_-")).map(str::to_owned).ok_or(BAD),
        Some("c" | "user") => handle(seg.next().unwrap_or("")),
        Some(name) if name.starts_with('@') => handle(&name[1..]),
        _ => Err(BAD),
    }
}

/// Page à ouvrir pour suivre cette chaîne.
pub fn page_url(name: &str) -> String {
    if let Some(id) = name.strip_prefix("v=") {
        format!("https://www.youtube.com/live_chat?is_popout=1&v={id}")
    } else if name.starts_with('@') {
        format!("https://www.youtube.com/{name}/live")
    } else {
        format!("https://www.youtube.com/channel/{name}/live")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(kind: &str, r: Value) -> Value {
        json!({"addChatItemAction": {"item": {kind: r}}})
    }

    #[test]
    fn messages_une_seule_fois() {
        let a = item(
            "liveChatTextMessageRenderer",
            json!({
                "id": "m1", "timestampUsec": "1000000", "authorExternalChannelId": "UC1",
                "authorName": {"simpleText": "@lea"},
                "authorBadges": [{"liveChatAuthorBadgeRenderer": {"icon": {"iconType": "MODERATOR"}}},
                                 {"liveChatAuthorBadgeRenderer": {"customThumbnail": {}}}],
                "message": {"runs": [
                    {"text": "salut "}, {"emoji": {"emojiId": "\u{1F600}"}}, {"text": " "},
                    {"emoji": {"emojiId": "UC/x", "isCustomEmoji": true, "shortcuts": [":coeur:"],
                               "image": {"thumbnails": [{"url": "https://a"}, {"url": "https://b"}]}}}]}
            }),
        );
        let v = json!({"continuationContents": {"liveChatContinuation": {"actions": [a]}}});
        let mut r = Reader::new(SystemTime::UNIX_EPOCH);
        let out = r.chat(&v, "@moi");
        let Item::Message(m) = &out[0] else { panic!() };
        assert_eq!((m.user.as_str(), m.user_id.as_str()), ("@lea", "UC1"));
        assert_eq!(m.badges, ["moderator", "subscriber"]);
        assert_eq!(
            m.parts,
            [Part::Text("salut \u{1F600} ".into()), Part::Emote { id: "https://b".into(), code: ":coeur:".into() }]
        );
        assert_eq!(m.time, SystemTime::UNIX_EPOCH + Duration::from_secs(1));
        assert!(r.chat(&v, "@moi").is_empty());
        // L'historique d'avant l'ouverture est ignoré.
        assert!(Reader::new(SystemTime::now()).chat(&v, "@moi").is_empty());
    }

    #[test]
    fn super_chats_membres_et_suppressions() {
        let v = json!({"actions": [
            item("liveChatPaidMessageRenderer", json!({"id": "a", "authorName": {"simpleText": "Max"},
                "purchaseAmountText": {"simpleText": "5,00 €"}, "message": {"runs": [{"text": "bravo"}]}})),
            item("liveChatMembershipItemRenderer", json!({"id": "b", "authorName": {"simpleText": "Zoé"},
                "headerSubtext": {"runs": [{"text": "Bienvenue !"}]}})),
            item("liveChatMembershipItemRenderer", json!({"id": "c", "authorName": {"simpleText": "Ana"},
                "headerPrimaryText": {"runs": [{"text": "Membre depuis "}, {"text": "6"}, {"text": " mois"}]},
                "message": {"runs": [{"text": "déjà"}]}})),
            item("liveChatSponsorshipsGiftPurchaseAnnouncementRenderer", json!({"id": "d", "header":
                {"liveChatSponsorshipsHeaderRenderer": {"authorName": {"simpleText": "Bob"},
                 "primaryText": {"runs": [{"text": "A offert "}, {"text": "5"}, {"text": " abonnements"}]}}}})),
            json!({"removeChatItemAction": {"targetItemId": "m1"}}),
            json!({"removeChatItemByAuthorAction": {"externalChannelId": "UC1"}}),
        ]});
        let out = Reader::new(SystemTime::UNIX_EPOCH).chat(&v, "@moi");
        let kinds: Vec<_> = out
            .iter()
            .filter_map(|x| match x {
                Item::Event(e) => Some((e.user.as_str(), e.kind.clone(), e.message.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("Max", EventKind::Tip { amount: "5,00 €".into() }, "bravo"),
                ("Zoé", EventKind::Sub { tier: 1 }, ""),
                ("Ana", EventKind::Resub { tier: 1, months: 6 }, "déjà"),
                ("Bob", EventKind::GiftBomb { tier: 1, count: 5 }, ""),
            ]
        );
        assert!(matches!(&out[4], Item::Deleted { message_id: Some(m), .. } if m == "m1"));
        assert!(matches!(&out[5], Item::Deleted { user_id: Some(u), .. } if u == "UC1"));
    }

    #[test]
    fn spectateurs() {
        let v = json!({"frameworkUpdates": {"entityBatchUpdate": {"mutations": [
            {"payload": {"autre": {}}}, {"payload": {"viewCountEntity": {"viewCountNumber": "8934"}}}]}}});
        assert_eq!(viewers(&v), Some(8934));
        assert_eq!(viewers(&json!({})), None);
    }

    #[test]
    fn adresses() {
        for (a, b) in [
            ("@Zerator", "@zerator"),
            ("zerator", "@zerator"),
            ("https://www.youtube.com/@ZeratoR/live", "@zerator"),
            ("https://www.youtube.com/watch?v=4t4AQ15yj1M&t=3", "v=4t4AQ15yj1M"),
            ("https://youtu.be/4t4AQ15yj1M?si=x", "v=4t4AQ15yj1M"),
            ("https://www.youtube.com/live/4t4AQ15yj1M", "v=4t4AQ15yj1M"),
            ("https://www.youtube.com/channel/UCSJ4gkVC6NrvII8umztf0Ow", "UCSJ4gkVC6NrvII8umztf0Ow"),
            ("https://www.youtube.com/c/Nom", "@nom"),
        ] {
            assert_eq!(normalize(a).as_deref(), Ok(b), "{a}");
        }
        for a in ["", "deux mots", "https://www.youtube.com/watch?v=court", "https://www.youtube.com/feed/x"] {
            assert!(normalize(a).is_err(), "{a}");
        }
        assert_eq!(page_url("@zerator"), "https://www.youtube.com/@zerator/live");
        assert_eq!(page_url("v=4t4AQ15yj1M"), "https://www.youtube.com/live_chat?is_popout=1&v=4t4AQ15yj1M");
    }
}
