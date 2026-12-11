//! Chat Twitch, lu sans compte par le WebSocket IRC officiel
//! (`wss://irc-ws.chat.twitch.tv`), avec les étiquettes (`tags`) et les
//! commandes Twitch : couleur, badges, emotes, bits, abonnements, raids,
//! annonces, suppressions.

use crate::{Event, EventKind, Item, Message, Part, Platform, Status};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};
use tungstenite::stream::MaybeTlsStream;

const URL: &str = "wss://irc-ws.chat.twitch.tv:443";
/// Twitch envoie un PING toutes les cinq minutes environ.
const SILENCE_LIMIT: Duration = Duration::from_secs(6 * 60);

/// Une ligne IRC découpée.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub tags: HashMap<String, String>,
    /// Pseudo de l'auteur (`nick!user@host`).
    pub nick: Option<String>,
    pub command: String,
    pub params: Vec<String>,
}

impl Line {
    pub fn tag(&self, k: &str) -> &str {
        self.tags.get(k).map_or("", String::as_str)
    }

    /// Dernier paramètre (le texte après ` :`).
    pub fn trailing(&self) -> &str {
        self.params.last().map_or("", String::as_str)
    }
}

/// Valeur d'étiquette IRCv3 : `\s` espace, `\:` point-virgule, `\\`
/// barre oblique inverse, `\r` et `\n`.
fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('s') => out.push(' '),
            Some(':') => out.push(';'),
            Some('\\') => out.push('\\'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

/// Découpe une ligne IRC (sans le `\r\n` final).
pub fn parse(line: &str) -> Option<Line> {
    let mut rest = line;
    let mut tags = HashMap::new();
    if let Some(r) = rest.strip_prefix('@') {
        let (t, r) = r.split_once(' ')?;
        for kv in t.split(';') {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            tags.insert(k.to_owned(), unescape(v));
        }
        rest = r;
    }
    let mut nick = None;
    if let Some(r) = rest.strip_prefix(':') {
        let (prefix, r) = r.split_once(' ')?;
        nick = Some(prefix.split('!').next().unwrap_or(prefix).to_owned());
        rest = r;
    }
    let (command, mut rest) = match rest.split_once(' ') {
        Some((c, r)) => (c, r),
        None => (rest, ""),
    };
    let mut params = Vec::new();
    while !rest.is_empty() {
        if let Some(t) = rest.strip_prefix(':') {
            params.push(t.to_owned());
            break;
        }
        match rest.split_once(' ') {
            Some((p, r)) => {
                params.push(p.to_owned());
                rest = r;
            }
            None => {
                params.push(rest.to_owned());
                break;
            }
        }
    }
    if command.is_empty() {
        return None;
    }
    Some(Line { tags, nick, command: command.to_owned(), params })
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

/// Découpe le texte selon l'étiquette `emotes` (`25:0-4,12-16/1902:6-10`),
/// dont les positions comptent les caractères.
pub fn split_emotes(text: &str, emotes: &str) -> Vec<Part> {
    let mut spans: Vec<(usize, usize, String)> = Vec::new();
    for e in emotes.split('/').filter(|e| !e.is_empty()) {
        let Some((id, ranges)) = e.split_once(':') else { continue };
        for r in ranges.split(',') {
            if let Some((a, b)) = r.split_once('-')
                && let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>())
                && a <= b
            {
                spans.push((a, b, id.to_owned()));
            }
        }
    }
    spans.sort_by_key(|s| s.0);
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut at = 0;
    for (a, b, id) in spans {
        if a < at || b >= chars.len() {
            continue;
        }
        if a > at {
            parts.push(Part::Text(chars[at..a].iter().collect()));
        }
        parts.push(Part::Emote { id, code: chars[a..=b].iter().collect() });
        at = b + 1;
    }
    if at < chars.len() {
        parts.push(Part::Text(chars[at..].iter().collect()));
    }
    parts
}

/// `msg-param-sub-plan` : `Prime`, `1000`, `2000`, `3000`.
fn tier(plan: &str) -> u8 {
    match plan {
        "Prime" => 0,
        "2000" => 2,
        "3000" => 3,
        _ => 1,
    }
}

fn display_name(l: &Line) -> String {
    match l.tag("display-name") {
        "" if !l.tag("login").is_empty() => l.tag("login").to_owned(),
        "" => l.nick.clone().unwrap_or_default(),
        d => d.to_owned(),
    }
}

/// Ce qu'une ligne apporte au flux (rien pour PING, JOIN…).
pub fn items(channel: &str, l: &Line, time: SystemTime) -> Vec<Item> {
    let platform = Platform::Twitch;
    let ch = || channel.to_owned();
    let num = |k: &str| l.tag(k).parse::<u32>().unwrap_or(0);
    match l.command.as_str() {
        "PRIVMSG" => {
            let text = l.trailing();
            // `/me` arrive comme une action CTCP.
            let text = text.strip_prefix("\u{1}ACTION ").and_then(|t| t.strip_suffix('\u{1}')).unwrap_or(text);
            let bits = num("bits");
            let msg = Message {
                platform,
                channel: ch(),
                id: l.tag("id").to_owned(),
                user_id: l.tag("user-id").to_owned(),
                user: display_name(l),
                color: color(l.tag("color")),
                badges: l
                    .tag("badges")
                    .split(',')
                    .filter_map(|b| b.split('/').next())
                    .filter(|b| !b.is_empty())
                    .map(str::to_owned)
                    .collect(),
                parts: split_emotes(text, l.tag("emotes")),
                bits,
                time,
            };
            let mut out = Vec::new();
            if bits > 0 {
                out.push(Item::Event(Event {
                    platform,
                    channel: ch(),
                    user: msg.user.clone(),
                    kind: EventKind::Bits { amount: bits },
                    message: msg.text(),
                    time,
                }));
            }
            out.push(Item::Message(msg));
            out
        }
        "USERNOTICE" => {
            let plan = tier(l.tag("msg-param-sub-plan"));
            let kind = match l.tag("msg-id") {
                "sub" => EventKind::Sub { tier: plan },
                "resub" => EventKind::Resub { tier: plan, months: num("msg-param-cumulative-months") },
                // Les abonnements d'un don groupé arrivent un par un après
                // l'annonce du don : le don suffit.
                "subgift" if !l.tag("msg-param-community-gift-id").is_empty() => return Vec::new(),
                "subgift" => {
                    EventKind::Gift { tier: plan, recipient: l.tag("msg-param-recipient-display-name").to_owned() }
                }
                "submysterygift" => EventKind::GiftBomb { tier: plan, count: num("msg-param-mass-gift-count") },
                "raid" => EventKind::Raid { viewers: num("msg-param-viewerCount") },
                "announcement" => EventKind::Announcement,
                _ => return Vec::new(),
            };
            let user = match &kind {
                EventKind::Raid { .. } => match l.tag("msg-param-displayName") {
                    "" => display_name(l),
                    d => d.to_owned(),
                },
                _ => display_name(l),
            };
            vec![Item::Event(Event {
                platform,
                channel: ch(),
                user,
                kind,
                message: if l.params.len() > 1 { l.trailing().to_owned() } else { String::new() },
                time,
            })]
        }
        "CLEARCHAT" => {
            if l.params.len() > 1 {
                vec![Item::Deleted {
                    platform,
                    channel: ch(),
                    user_id: Some(l.tag("target-user-id").to_owned()),
                    message_id: None,
                }]
            } else {
                vec![Item::Cleared { platform, channel: ch() }]
            }
        }
        "CLEARMSG" => vec![Item::Deleted {
            platform,
            channel: ch(),
            user_id: None,
            message_id: Some(l.tag("target-msg-id").to_owned()),
        }],
        _ => Vec::new(),
    }
}

/// Lance la lecture d'une chaîne dans son propre fil.
pub fn spawn(channel: String, tx: Sender<Item>, stop: Arc<AtomicBool>) {
    let name = format!("twitch-{channel}");
    let _ = std::thread::Builder::new().name(name).spawn(move || run(channel, tx, stop));
}

fn status(tx: &Sender<Item>, channel: &str, status: Status) {
    let _ = tx.send(Item::Status { platform: Platform::Twitch, channel: channel.to_owned(), status });
}

fn run(channel: String, tx: Sender<Item>, stop: Arc<AtomicBool>) {
    let login = channel.trim().trim_start_matches('#').to_lowercase();
    let mut delay = Duration::from_secs(1);
    while !stop.load(Ordering::Acquire) {
        status(&tx, &channel, Status::Connecting);
        let started = Instant::now();
        let r = session(&login, &channel, &tx, &stop);
        if stop.load(Ordering::Acquire) {
            break;
        }
        // Une session qui a tenu une minute remet l'attente à zéro.
        if started.elapsed() > Duration::from_secs(60) {
            delay = Duration::from_secs(1);
        }
        let why = r.err().unwrap_or_else(|| "reconnexion demandée par Twitch".into());
        status(&tx, &channel, Status::Retrying(why));
        let until = Instant::now() + delay;
        while Instant::now() < until && !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(200));
        }
        delay = (delay * 2).min(Duration::from_secs(60));
    }
    status(&tx, &channel, Status::Stopped);
}

pub(crate) fn set_timeout(ws: &tungstenite::WebSocket<MaybeTlsStream<std::net::TcpStream>>) {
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
}

/// Une connexion, jusqu'à l'arrêt (`Ok`) ou une erreur.
fn session(login: &str, channel: &str, tx: &Sender<Item>, stop: &AtomicBool) -> Result<(), String> {
    use tungstenite::Message as Ws;
    let (mut ws, _) = tungstenite::connect(URL).map_err(|e| format!("connexion impossible : {e}"))?;
    set_timeout(&ws);
    // Pseudo anonyme : Twitch accepte `justinfan` suivi d'un nombre.
    let n = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() % 90000) + 10000;
    for cmd in [
        "CAP REQ :twitch.tv/tags twitch.tv/commands".to_owned(),
        "PASS SCHMOOPIIE".to_owned(),
        format!("NICK justinfan{n}"),
        format!("JOIN #{login}"),
    ] {
        ws.send(Ws::text(cmd)).map_err(|e| format!("envoi impossible : {e}"))?;
    }
    let mut last = Instant::now();
    loop {
        if stop.load(Ordering::Acquire) {
            let _ = ws.close(None);
            return Ok(());
        }
        if last.elapsed() > SILENCE_LIMIT {
            return Err("plus de nouvelles de Twitch depuis six minutes".into());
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
        let Ws::Text(text) = msg else { continue };
        for raw in text.lines() {
            let Some(l) = parse(raw.trim_end_matches('\r')) else { continue };
            match l.command.as_str() {
                "PING" => {
                    let _ = ws.send(Ws::text(format!("PONG :{}", l.trailing())));
                }
                "RECONNECT" => return Err("Twitch demande une reconnexion".into()),
                "ROOMSTATE" => {
                    status(tx, channel, Status::Connected);
                    let id = l.tag("room-id");
                    if !id.is_empty() {
                        let _ = tx.send(Item::Room {
                            platform: Platform::Twitch,
                            channel: channel.to_owned(),
                            id: id.to_owned(),
                        });
                    }
                }
                "NOTICE" if l.tag("msg-id").starts_with("msg_channel_suspended") => {
                    return Err("chaîne suspendue ou introuvable".into());
                }
                _ => {
                    for item in items(channel, &l, SystemTime::now()) {
                        let _ = tx.send(item);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Lignes au format de la documentation de Twitch (IRC tags).
    const PRIVMSG: &str = "@badge-info=subscriber/8;badges=moderator/1,subscriber/6;color=#0D4200;display-name=Ronni;emotes=25:0-4,12-16/1902:6-10;id=b34ccfc7-4977-403a-8a94-33c6bac34fb8;mod=1;room-id=1337;subscriber=1;tmi-sent-ts=1507246572675;turbo=1;user-id=1337;user-type=global_mod :ronni!ronni@ronni.tmi.twitch.tv PRIVMSG #ronni :Kappa Keepo Kappa";

    #[test]
    fn message_avec_emotes_et_badges() {
        let l = parse(PRIVMSG).unwrap();
        assert_eq!(l.command, "PRIVMSG");
        assert_eq!(l.nick.as_deref(), Some("ronni"));
        assert_eq!(l.params, vec!["#ronni".to_owned(), "Kappa Keepo Kappa".to_owned()]);
        let items = items("ronni", &l, SystemTime::UNIX_EPOCH);
        let Item::Message(m) = &items[0] else { panic!() };
        assert_eq!(m.user, "Ronni");
        assert_eq!(m.color, Some([0x0d, 0x42, 0x00]));
        assert_eq!(m.badges, vec!["moderator", "subscriber"]);
        assert_eq!(
            m.parts,
            vec![
                Part::Emote { id: "25".into(), code: "Kappa".into() },
                Part::Text(" ".into()),
                Part::Emote { id: "1902".into(), code: "Keepo".into() },
                Part::Text(" ".into()),
                Part::Emote { id: "25".into(), code: "Kappa".into() },
            ]
        );
        assert_eq!(m.text(), "Kappa Keepo Kappa");
    }

    #[test]
    fn emotes_apres_des_accents() {
        // Les positions comptent les caractères, pas les octets.
        let parts = split_emotes("éé Kappa", "25:3-7");
        assert_eq!(parts, vec![Part::Text("éé ".into()), Part::Emote { id: "25".into(), code: "Kappa".into() }]);
    }

    #[test]
    fn valeurs_echappees() {
        let l = parse(r"@system-msg=5\sraiders\sfrom\sX;login=x :tmi.twitch.tv USERNOTICE #y").unwrap();
        assert_eq!(l.tag("system-msg"), "5 raiders from X");
        assert_eq!(l.params, vec!["#y".to_owned()]);
    }

    #[test]
    fn abonnements_raids_et_bits() {
        let resub = parse("@display-name=Alice;login=alice;msg-id=resub;msg-param-cumulative-months=14;msg-param-sub-plan=2000 :tmi.twitch.tv USERNOTICE #chaine :Encore là !").unwrap();
        let Item::Event(e) = &items("chaine", &resub, SystemTime::UNIX_EPOCH)[0] else { panic!() };
        assert_eq!(e.kind, EventKind::Resub { tier: 2, months: 14 });
        assert_eq!(e.message, "Encore là !");

        let prime =
            parse("@display-name=Bob;msg-id=sub;msg-param-sub-plan=Prime :tmi.twitch.tv USERNOTICE #chaine").unwrap();
        let Item::Event(e) = &items("chaine", &prime, SystemTime::UNIX_EPOCH)[0] else { panic!() };
        assert_eq!(e.kind, EventKind::Sub { tier: 0 });
        assert_eq!(e.message, "");

        let bomb = parse("@display-name=Carl;msg-id=submysterygift;msg-param-mass-gift-count=5;msg-param-sub-plan=1000 :tmi.twitch.tv USERNOTICE #chaine").unwrap();
        let Item::Event(e) = &items("chaine", &bomb, SystemTime::UNIX_EPOCH)[0] else { panic!() };
        assert_eq!(e.kind, EventKind::GiftBomb { tier: 1, count: 5 });
        // Les cinq abonnements du don groupé ne sont pas répétés.
        let part = parse("@display-name=Carl;msg-id=subgift;msg-param-community-gift-id=123;msg-param-recipient-display-name=Dan :tmi.twitch.tv USERNOTICE #chaine").unwrap();
        assert!(items("chaine", &part, SystemTime::UNIX_EPOCH).is_empty());
        let single = parse("@display-name=Carl;msg-id=subgift;msg-param-sub-plan=1000;msg-param-recipient-display-name=Dan :tmi.twitch.tv USERNOTICE #chaine").unwrap();
        let Item::Event(e) = &items("chaine", &single, SystemTime::UNIX_EPOCH)[0] else { panic!() };
        assert_eq!(e.kind, EventKind::Gift { tier: 1, recipient: "Dan".into() });

        let raid = parse("@display-name=Eve;login=eve;msg-id=raid;msg-param-displayName=Eve;msg-param-viewerCount=42 :tmi.twitch.tv USERNOTICE #chaine").unwrap();
        let Item::Event(e) = &items("chaine", &raid, SystemTime::UNIX_EPOCH)[0] else { panic!() };
        assert_eq!(e.kind, EventKind::Raid { viewers: 42 });
        assert_eq!(e.user, "Eve");

        let bits = parse(
            "@bits=100;display-name=Fay;id=1;user-id=9 :fay!fay@fay.tmi.twitch.tv PRIVMSG #chaine :cheer100 bravo",
        )
        .unwrap();
        let out = items("chaine", &bits, SystemTime::UNIX_EPOCH);
        assert!(matches!(&out[0], Item::Event(e) if e.kind == EventKind::Bits { amount: 100 }));
        assert!(matches!(&out[1], Item::Message(m) if m.bits == 100));
    }

    #[test]
    fn suppressions_et_action() {
        let ban = parse("@target-user-id=77 :tmi.twitch.tv CLEARCHAT #chaine :troll").unwrap();
        assert!(
            matches!(&items("chaine", &ban, SystemTime::UNIX_EPOCH)[0], Item::Deleted { user_id: Some(u), .. } if u == "77")
        );
        let clear = parse(":tmi.twitch.tv CLEARCHAT #chaine").unwrap();
        assert!(matches!(&items("chaine", &clear, SystemTime::UNIX_EPOCH)[0], Item::Cleared { .. }));
        let one = parse("@login=x;target-msg-id=abc :tmi.twitch.tv CLEARMSG #chaine :texte").unwrap();
        assert!(
            matches!(&items("chaine", &one, SystemTime::UNIX_EPOCH)[0], Item::Deleted { message_id: Some(m), .. } if m == "abc")
        );
        let me = parse("@display-name=G;id=2 :g!g@g PRIVMSG #chaine :\u{1}ACTION salue\u{1}").unwrap();
        let Item::Message(m) = &items("chaine", &me, SystemTime::UNIX_EPOCH)[0] else { panic!() };
        assert_eq!(m.text(), "salue");
    }

    #[test]
    fn ping() {
        let l = parse("PING :tmi.twitch.tv").unwrap();
        assert_eq!(l.command, "PING");
        assert_eq!(l.trailing(), "tmi.twitch.tv");
    }
}
