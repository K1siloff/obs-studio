//! Chat d'un direct TikTok. TikTok n'a pas d'accès officiel : la page
//! publique du direct est ouverte dans le navigateur intégré, où elle
//! établit elle-même sa connexion (`obs-app/data/chat/tiktok.js`). Ce
//! module lit les trames qu'elle reçoit : un message Protocol Buffers
//! (`WebcastPushFrame`) dont le contenu, compressé, rassemble des messages
//! nommés (`WebcastChatMessage`, `WebcastGiftMessage`…).

use crate::{Event, EventKind, Item, Message, Part, Platform, Seen};
use std::io::Read;
use std::time::SystemTime;

/// Valeur d'un champ Protocol Buffers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Val<'a> {
    Int(u64),
    Bytes(&'a [u8]),
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut r = 0u64;
    for shift in (0..70).step_by(7) {
        let c = *b.get(*i)?;
        *i += 1;
        if shift < 64 {
            r |= u64::from(c & 0x7f) << shift;
        }
        if c < 0x80 {
            return Some(r);
        }
    }
    None
}

/// Champs d'un message, dans l'ordre ; la lecture s'arrête à la première
/// erreur.
fn fields(b: &[u8]) -> Vec<(u32, Val<'_>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let Some(key) = varint(b, &mut i) else { break };
        let field = (key >> 3) as u32;
        let v = match key & 7 {
            0 => match varint(b, &mut i) {
                Some(v) => Val::Int(v),
                None => break,
            },
            kind @ (1 | 2 | 5) => {
                let n = match kind {
                    1 => 8,
                    5 => 4,
                    _ => match varint(b, &mut i) {
                        Some(n) => n as usize,
                        None => break,
                    },
                };
                let Some(s) = i.checked_add(n).and_then(|end| b.get(i..end)) else { break };
                i += n;
                Val::Bytes(s)
            }
            _ => break,
        };
        out.push((field, v));
    }
    out
}

struct Msg<'a>(Vec<(u32, Val<'a>)>);

impl<'a> Msg<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self(fields(b))
    }

    fn int(&self, field: u32) -> u64 {
        self.0
            .iter()
            .find_map(|(f, v)| match v {
                Val::Int(n) if *f == field => Some(*n),
                _ => None,
            })
            .unwrap_or(0)
    }

    fn all(&self, field: u32) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.0.iter().filter_map(move |(f, v)| match v {
            Val::Bytes(b) if *f == field => Some(*b),
            _ => None,
        })
    }

    fn sub(&self, field: u32) -> Msg<'a> {
        Msg::new(self.all(field).next().unwrap_or_default())
    }

    fn text(&self, field: u32) -> String {
        String::from_utf8_lossy(self.all(field).next().unwrap_or_default()).into_owned()
    }
}

/// Personne (`User`) : numéro, nom affiché, badges.
struct User {
    id: String,
    name: String,
    badges: Vec<String>,
}

fn user(m: &Msg<'_>) -> User {
    let mut badges: Vec<String> = Vec::new();
    for b in m.all(64) {
        // `badgeScene` : 1 modérateur, 4 abonné.
        let name = match Msg::new(b).int(3) {
            1 => "moderator",
            4 => "subscriber",
            _ => continue,
        };
        if !badges.iter().any(|x| x == name) {
            badges.push(name.to_owned());
        }
    }
    let name = match m.text(3) {
        n if n.trim().is_empty() => m.text(38),
        n => n,
    };
    User { id: m.int(1).to_string(), name, badges }
}

/// Les émojis que TikTok écrit en toutes lettres (`[laughcry]`) ; les autres
/// crochets restent tels quels.
fn emojis(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let emoji = rest.find(']').and_then(|e| Some((e, emoji(&rest[1..e])?)));
        match emoji {
            Some((e, c)) => {
                out.push_str(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('[');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn emoji(code: &str) -> Option<&'static str> {
    Some(match code {
        "smile" | "smileface" => "🙂",
        "happy" | "joyful" => "😄",
        "angry" => "😠",
        "rage" => "😡",
        "cry" | "tears" => "😢",
        "weep" => "😭",
        "embarrassed" => "😳",
        "flushed" => "😳",
        "surprised" | "shock" => "😮",
        "astonish" => "😲",
        "wronged" => "🥺",
        "shout" | "scream" => "😱",
        "yummy" => "😋",
        "complacent" | "proud" | "pride" => "😏",
        "drool" => "🤤",
        "speechless" => "😶",
        "funnyface" => "😜",
        "laughwithtears" | "laughcry" => "😂",
        "laugh" | "hehe" => "😆",
        "wicked" | "evil" => "😈",
        "facewithrollingeyes" | "disdain" => "🙄",
        "sulk" => "😒",
        "thinking" => "🤔",
        "lovely" | "loveface" => "😍",
        "greedy" => "🤑",
        "wow" | "excited" => "🤩",
        "slap" => "🤦",
        "stun" => "😵",
        "cute" => "🥰",
        "blink" => "😉",
        "cool" => "😎",
        "angel" => "😇",
        "nap" => "😴",
        "awkward" => "😅",
        "thanks" => "🙏",
        "rose" => "🌹",
        "heart" => "❤",
        "thumb" => "👍",
        _ => return None,
    })
}

/// Texte du message, ses emotes posées à leur place (en caractères).
fn parts(text: &str, emotes: &[(usize, String, String)]) -> Vec<Part> {
    let mut sorted: Vec<_> = emotes.iter().collect();
    sorted.sort_by_key(|e| e.0);
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    for (index, id, url) in sorted {
        let i = (*index).clamp(at, chars.len());
        let t: String = chars[at..i].iter().collect();
        if !t.trim().is_empty() {
            out.push(Part::Text(t));
        }
        out.push(Part::Emote { id: url.clone(), code: format!(":{id}:") });
        at = i;
    }
    let t: String = chars[at..].iter().collect();
    if !t.trim().is_empty() {
        out.push(Part::Text(t));
    }
    out
}

/// Décompression gzip (contenu des trames), 32 Mio au plus.
fn gunzip(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(b).take(32 << 20).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Lecteur d'un direct : se souvient des messages déjà vus, TikTok
/// renvoyant les derniers à chaque connexion.
#[derive(Default)]
pub struct Reader {
    seen: Seen,
}

impl Reader {
    /// Ce qu'apporte une trame du WebSocket. `Err` : le direct est fini.
    pub fn frame(&mut self, frame: &[u8], channel: &str, time: SystemTime) -> Result<Vec<Item>, &'static str> {
        let f = Msg::new(frame);
        if f.text(7) != "msg" {
            return Ok(Vec::new());
        }
        let raw = f.all(8).next().unwrap_or_default();
        let payload = if raw.starts_with(&[0x1f, 0x8b]) { gunzip(raw).unwrap_or_default() } else { raw.to_vec() };
        let mut out = Vec::new();
        for b in Msg::new(&payload).all(1) {
            let m = Msg::new(b);
            let name = m.text(1);
            let body = m.sub(2);
            // `common.msgId`, sinon celui de l'enveloppe.
            let id = match body.sub(1).int(2) {
                0 => m.int(3),
                n => n,
            };
            if id != 0 && !self.seen.first(&id.to_string()) {
                continue;
            }
            if name == "WebcastControlMessage" && body.int(2) == 3 {
                return Err("le direct est terminé");
            }
            out.extend(message(&name, &body, id, channel, time));
        }
        Ok(out)
    }
}

fn message(name: &str, m: &Msg<'_>, id: u64, channel: &str, time: SystemTime) -> Vec<Item> {
    let platform = Platform::TikTok;
    let ch = || channel.to_owned();
    let event = |user: String, kind: EventKind| {
        vec![Item::Event(Event { platform, channel: ch(), user, kind, message: String::new(), time })]
    };
    let chat = |u: User, parts: Vec<Part>| {
        if parts.is_empty() {
            return Vec::new();
        }
        vec![Item::Message(Message {
            platform,
            channel: ch(),
            id: id.to_string(),
            user_id: u.id,
            user: u.name,
            color: None,
            badges: u.badges,
            parts,
            bits: 0,
            time,
        })]
    };
    match name {
        "WebcastChatMessage" => {
            let emotes: Vec<(usize, String, String)> = m
                .all(13)
                .map(|e| {
                    let e = Msg::new(e);
                    let emote = e.sub(2);
                    (e.int(1) as usize, emote.text(1), emote.sub(2).text(1))
                })
                .filter(|(_, _, url)| url.starts_with("https://"))
                .collect();
            let mut list = parts(&m.text(3), &emotes);
            for p in &mut list {
                if let Part::Text(t) = p {
                    *t = emojis(t);
                }
            }
            chat(user(&m.sub(2)), list)
        }
        "WebcastEmoteChatMessage" => {
            let list = m
                .all(3)
                .map(|e| {
                    let e = Msg::new(e);
                    Part::Emote { id: e.sub(2).text(1), code: format!(":{}:", e.text(1)) }
                })
                .filter(|p| matches!(p, Part::Emote { id, .. } if id.starts_with("https://")))
                .collect();
            chat(user(&m.sub(2)), list)
        }
        "WebcastGiftMessage" => {
            let gift = m.sub(15);
            // `type` 1 : cadeau en rafale, répété jusqu'à `repeatEnd` ; seul
            // le total final compte.
            if gift.int(11) == 1 && m.int(9) == 0 {
                return Vec::new();
            }
            let count = m.int(5).clamp(1, 1_000_000) as u32;
            let name = match gift.text(16) {
                n if n.is_empty() => "cadeau".to_owned(),
                n => n,
            };
            let coins = (gift.int(12).min(1_000_000) as u32).saturating_mul(count);
            event(user(&m.sub(7)).name, EventKind::Present { name, count, coins })
        }
        "WebcastSocialMessage" => {
            let u = user(&m.sub(2)).name;
            let key = m.sub(1).sub(8).text(1);
            if key.contains("follow") || (key.is_empty() && m.int(4) == 1) {
                event(u, EventKind::Follow)
            } else if key.contains("share") || key.contains("repost") || matches!(m.int(4), 3 | 4) {
                event(u, EventKind::Share)
            } else {
                Vec::new()
            }
        }
        "WebcastSubNotifyMessage" => {
            let months = m.int(4).min(10_000) as u32;
            let kind = if months > 1 { EventKind::Resub { tier: 1, months } } else { EventKind::Sub { tier: 1 } };
            event(user(&m.sub(2)).name, kind)
        }
        "WebcastRoomUserSeqMessage" => {
            vec![Item::Stats { platform, channel: ch(), viewers: Some(m.int(3)), likes: None, followers: None }]
        }
        "WebcastLikeMessage" => {
            vec![Item::Stats { platform, channel: ch(), viewers: None, likes: Some(m.int(3)), followers: None }]
        }
        "WebcastImDeleteMessage" => {
            let deleted = |user_id, message_id| Item::Deleted { platform, channel: ch(), user_id, message_id };
            let ids = |field: u32| -> Vec<u64> {
                let mut l = Vec::new();
                for (_, v) in m.0.iter().filter(|(f, _)| *f == field) {
                    match v {
                        Val::Int(n) => l.push(*n),
                        // Liste compacte (`packed`).
                        Val::Bytes(b) => {
                            let mut i = 0;
                            while let Some(n) = varint(b, &mut i) {
                                l.push(n);
                            }
                        }
                    }
                }
                l
            };
            let messages = ids(2).into_iter().map(|n| deleted(None, Some(n.to_string())));
            let users = ids(3).into_iter().map(|n| deleted(Some(n.to_string()), None));
            messages.chain(users).collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Écriture de messages d'essai.
    fn vint(mut n: u64) -> Vec<u8> {
        let mut o = Vec::new();
        loop {
            let b = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                o.push(b);
                return o;
            }
            o.push(b | 0x80);
        }
    }
    fn i(field: u64, n: u64) -> Vec<u8> {
        [vint(field << 3), vint(n)].concat()
    }
    fn b(field: u64, v: &[u8]) -> Vec<u8> {
        [vint((field << 3) | 2), vint(v.len() as u64), v.to_vec()].concat()
    }
    fn s(field: u64, v: &str) -> Vec<u8> {
        b(field, v.as_bytes())
    }
    fn person(id: u64, name: &str) -> Vec<u8> {
        // Badges : modérateur (1) et niveau (8, non montré).
        [i(1, id), s(3, name), b(64, &[i(1, 2), i(3, 1)].concat()), b(64, &i(3, 8))].concat()
    }
    fn common(id: u64, key: &str) -> Vec<u8> {
        [i(2, id), b(8, &s(1, key))].concat()
    }
    fn frame(list: &[(&str, Vec<u8>)], zip: bool) -> Vec<u8> {
        let payload: Vec<u8> = list.iter().flat_map(|(n, body)| b(1, &[s(1, n), b(2, body)].concat())).collect();
        let payload = if zip {
            use std::io::Write;
            let mut e = flate2::write::GzEncoder::new(Vec::new(), Default::default());
            e.write_all(&payload).unwrap();
            e.finish().unwrap()
        } else {
            payload
        };
        [i(1, 1), s(7, "msg"), b(8, &payload)].concat()
    }

    const T: SystemTime = SystemTime::UNIX_EPOCH;

    #[test]
    fn message_de_chat_une_seule_fois() {
        let chat = [b(1, &common(77, "")), b(2, &person(5, "Léa")), s(3, "bonjour toi")].concat();
        let f = frame(&[("WebcastChatMessage", chat)], true);
        let mut r = Reader::default();
        let out = r.frame(&f, "moi", T).unwrap();
        let Item::Message(m) = &out[0] else { panic!() };
        assert_eq!((m.user.as_str(), m.user_id.as_str(), m.id.as_str()), ("Léa", "5", "77"));
        assert_eq!((m.text().as_str(), m.badges.as_slice()), ("bonjour toi", &["moderator".to_owned()][..]));
        assert!(r.frame(&f, "moi", T).unwrap().is_empty());
    }

    #[test]
    fn emojis_en_lettres() {
        assert_eq!(emojis("trop bien[laughcry] [inconnu] [ [rose]"), "trop bien😂 [inconnu] [ 🌹");
        assert_eq!(emojis("[é[cool]"), "[é😎");
    }

    #[test]
    fn emotes_a_leur_place() {
        let p = parts("coucou toi", &[(6, "a".into(), "https://x/a".into())]);
        assert_eq!(
            p,
            vec![
                Part::Text("coucou".into()),
                Part::Emote { id: "https://x/a".into(), code: ":a:".into() },
                Part::Text(" toi".into())
            ]
        );
    }

    #[test]
    fn cadeaux_follows_partages_et_chiffres() {
        let gift = [i(11, 1), i(12, 5), s(16, "Rose")].concat();
        let running = [b(1, &common(1, "")), i(5, 3), b(7, &person(9, "Max")), b(15, &gift)].concat();
        let done = [b(1, &common(2, "")), i(5, 7), b(7, &person(9, "Max")), i(9, 1), b(15, &gift)].concat();
        let follow = [b(1, &common(3, "pm_main_follow_message_viewer_2")), b(2, &person(4, "Zoé")), i(4, 1)].concat();
        let share = [b(1, &common(4, "pm_mt_guidance_share")), b(2, &person(4, "Zoé")), i(4, 3)].concat();
        let seq = [b(1, &common(5, "")), i(3, 120)].concat();
        let likes = [b(1, &common(6, "")), i(2, 15), i(3, 30_841)].concat();
        let f = frame(
            &[
                ("WebcastGiftMessage", running),
                ("WebcastGiftMessage", done),
                ("WebcastSocialMessage", follow),
                ("WebcastSocialMessage", share),
                ("WebcastRoomUserSeqMessage", seq),
                ("WebcastLikeMessage", likes),
                ("WebcastInconnu", vec![]),
            ],
            false,
        );
        let out = Reader::default().frame(&f, "moi", T).unwrap();
        let kinds: Vec<_> = out
            .iter()
            .filter_map(|x| match x {
                Item::Event(e) => Some((e.user.as_str(), e.kind.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("Max", EventKind::Present { name: "Rose".into(), count: 7, coins: 35 }),
                ("Zoé", EventKind::Follow),
                ("Zoé", EventKind::Share),
            ]
        );
        assert!(out.iter().any(|x| matches!(x, Item::Stats { viewers: Some(120), .. })));
        assert!(out.iter().any(|x| matches!(x, Item::Stats { likes: Some(30_841), .. })));
    }

    #[test]
    fn suppressions_et_fin_du_direct() {
        let del = [b(1, &common(1, "")), b(2, &[vint(77), vint(78)].concat()), i(3, 5)].concat();
        let out = Reader::default().frame(&frame(&[("WebcastImDeleteMessage", del)], false), "moi", T).unwrap();
        assert!(matches!(&out[0], Item::Deleted { message_id: Some(m), .. } if m == "77"));
        assert!(matches!(&out[1], Item::Deleted { message_id: Some(m), .. } if m == "78"));
        assert!(matches!(&out[2], Item::Deleted { user_id: Some(u), .. } if u == "5"));
        let end = [b(1, &common(2, "")), i(2, 3)].concat();
        assert!(Reader::default().frame(&frame(&[("WebcastControlMessage", end)], false), "moi", T).is_err());
    }

    /// Des octets quelconques ne font jamais paniquer le lecteur.
    #[test]
    fn octets_quelconques() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        for n in 0..2000 {
            let bytes: Vec<u8> = (0..n % 97)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as u8
                })
                .collect();
            let _ = Reader::default().frame(&bytes, "x", T);
            let _ = Reader::default().frame(&[s(7, "msg"), b(8, &bytes)].concat(), "x", T);
            for k in ["WebcastImDeleteMessage", "WebcastChatMessage", "WebcastGiftMessage"] {
                let _ = message(k, &Msg::new(&bytes), 1, "x", T);
            }
        }
    }
}
