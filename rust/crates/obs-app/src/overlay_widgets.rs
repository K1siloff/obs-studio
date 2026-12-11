//! Widgets des overlays, comme ceux de Streamlabs et de StreamElements :
//! chat à l'écran, liste d'événements, objectif, compteur, générique de
//! fin, roue et mur d'emotes. Chacun est une page du serveur local
//! ([`crate::overlay`]) montrée par une source Navigateur ; ils lisent leurs
//! réglages (`/reglages`), leurs données (`/etat`) et reçoivent le chat en
//! direct (`/ws`).

use crate::chat::{Piece, default_color, describe, readable};
use egui_phosphor::regular as icon;
use obs_chat::{Event, EventKind, Message};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

/// Une page des overlays.
pub struct Page {
    /// Chemin servi (`/chat`…).
    pub path: &'static str,
    /// Nom de l'onglet de la fenêtre, et son icône.
    pub title: &'static str,
    pub glyph: &'static str,
    /// Nom donné à la source Navigateur.
    pub source: &'static str,
    /// Taille de la source.
    pub size: (i64, i64),
    pub help: &'static str,
}

pub const PAGES: [Page; 14] = [
    Page {
        path: "alertes",
        title: "Alertes",
        glyph: icon::BELL_RINGING,
        source: "Boîte d'alertes",
        size: (800, 600),
        help: "Follows, abonnements, dons, cadeaux, raids et bits des chaînes suivies dans le Chat, \
               l'un après l'autre, avec image, son et texte.",
    },
    Page {
        path: "chat",
        title: "Chat à l'écran",
        glyph: icon::CHAT_CIRCLE_TEXT,
        source: "Chat à l'écran",
        size: (420, 640),
        help: "Les messages des chaînes suivies dans le Chat, avec les couleurs des pseudos et les emotes \
               (Twitch, YouTube, TikTok, 7TV, BTTV, FFZ). Les messages supprimés par la modération disparaissent.",
    },
    Page {
        path: "evenements",
        title: "Liste d'événements",
        glyph: icon::LIST_BULLETS,
        source: "Liste d'événements",
        size: (420, 420),
        help: "Les derniers événements de l'Activité : follows, abonnements, dons, cadeaux, raids et bits.",
    },
    Page {
        path: "objectif",
        title: "Objectif",
        glyph: icon::TARGET,
        source: "Objectif",
        size: (640, 140),
        help: "Une barre qui avance avec les abonnements, les follows, les dons, les bits ou les cadeaux reçus.",
    },
    Page {
        path: "compteur",
        title: "Compteur",
        glyph: icon::HASH,
        source: "Compteur",
        size: (560, 120),
        help: "Un compteur affiché (morts, victoires…), changé ici ou par une commande du chat tapée par le \
               streamer ou un modérateur.",
    },
    Page {
        path: "credits",
        title: "Générique de fin",
        glyph: icon::FILM_STRIP,
        source: "Générique de fin",
        size: (800, 600),
        help: "Le générique qui défile : follows, abonnés, dons, cadeaux, raids et bits depuis \
               le début du direct (ou de la session s'il n'y a pas de direct).",
    },
    Page {
        path: "roue",
        title: "Roue",
        glyph: icon::SPINNER_GAP,
        source: "Roue",
        size: (640, 720),
        help: "Une roue de choix : le tirage est fait au hasard par le logiciel, la roue tourne jusqu'à lui.",
    },
    Page {
        path: "emotes",
        title: "Mur d'emotes",
        glyph: icon::SMILEY,
        source: "Mur d'emotes",
        size: (1920, 1080),
        help: "Les emotes envoyées dans le chat montent à l'écran.",
    },
    Page {
        path: "musique",
        title: "Musique",
        glyph: icon::MUSIC_NOTES,
        source: "Musique",
        size: (640, 440),
        help: "Les vidéos YouTube demandées par le chat (Outils > Bot de chat > Musique), jouées l'une après l'autre \
               par le lecteur de YouTube.",
    },
    Page {
        path: "boss",
        title: "Boss",
        glyph: icon::SWORD,
        source: "Boss",
        size: (560, 150),
        help: "Un boss avec une barre de vie : abonnements, follows, dons, bits et cadeaux lui font des dégâts, \
               celui qui l'abat prend sa place.",
    },
    Page {
        path: "bandeau",
        title: "Bandeau",
        glyph: icon::TEXT_T,
        source: "Bandeau",
        size: (1920, 64),
        help: "Un bandeau de texte qui défile : vos phrases, puis les derniers événements si vous le voulez.",
    },
    Page {
        path: "sponsors",
        title: "Sponsors",
        glyph: icon::HANDSHAKE,
        source: "Sponsors",
        size: (420, 200),
        help: "Vos images de sponsors, l'une après l'autre, en fondu.",
    },
    Page {
        path: "sondage",
        title: "Sondage",
        glyph: icon::CHART_BAR,
        source: "Sondage",
        size: (520, 420),
        help: "Le sondage en cours (Outils > Bot de chat > Sondage) : tout le chat vote en tapant un numéro, \
               toutes plateformes confondues. Il disparaît peu après la fin.",
    },
    Page {
        path: "concours",
        title: "Concours",
        glyph: icon::GIFT,
        source: "Concours",
        size: (640, 220),
        help: "Le concours en cours (Outils > Bot de chat > Concours) : mot à taper, participants, puis le tirage.",
    },
];

/// Ce qui fait avancer l'objectif.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoalKind {
    Subs,
    Bits,
    Follows,
    /// Dons et Super Chats, en unités de la monnaie.
    Tips,
    /// Pièces des cadeaux TikTok.
    Presents,
}

impl GoalKind {
    pub const ALL: [GoalKind; 5] =
        [GoalKind::Subs, GoalKind::Follows, GoalKind::Tips, GoalKind::Bits, GoalKind::Presents];

    pub fn label(self) -> &'static str {
        match self {
            GoalKind::Subs => "Abonnements (offerts compris)",
            GoalKind::Follows => "Follows",
            GoalKind::Tips => "Dons et Super Chats (montant)",
            GoalKind::Bits => "Bits",
            GoalKind::Presents => "Pièces des cadeaux TikTok",
        }
    }

    /// Unité écrite après le nombre.
    pub fn unit(self) -> &'static str {
        match self {
            GoalKind::Bits => " bits",
            GoalKind::Presents => " pièces",
            _ => "",
        }
    }
}

/// Réglages des widgets (rangés avec ceux des alertes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widgets {
    /// Chat : taille du texte, messages gardés, disparition (s, 0 : jamais).
    pub chat_font: u32,
    pub chat_max: u32,
    pub chat_fade: u32,
    /// Événements montrés.
    pub events_max: u32,
    pub goal_title: String,
    pub goal_kind: GoalKind,
    pub goal_target: u32,
    pub goal_current: u32,
    /// Centimes des dons pas encore comptés dans l'objectif.
    pub goal_cents: u32,
    pub counter_title: String,
    pub counter_value: i64,
    /// Commande du chat qui ajoute 1 (vide : aucune).
    pub counter_command: String,
    pub credits_title: String,
    /// Vitesse du défilement, en pixels par seconde.
    pub credits_speed: u32,
    pub wheel: Vec<String>,
    pub emote_size: u32,
    /// Emotes au plus par message.
    pub emote_max: u32,
    /// Durée de la montée, en secondes.
    pub emote_duration: f32,
    pub boss_name: String,
    pub boss_max: u32,
    pub boss_hp: u32,
    /// Dégâts : abonnement, follow, unité de monnaie, bit, pièce TikTok.
    pub boss_damage: [u32; 5],
    /// Celui qui abat le boss prend sa place.
    pub boss_takeover: bool,
    /// Phrases du bandeau, vitesse (pixels par seconde), derniers événements
    /// à la suite.
    pub ticker: Vec<String>,
    pub ticker_speed: u32,
    pub ticker_events: bool,
    /// Images des sponsors, et secondes pour chacune.
    pub sponsors: Vec<String>,
    pub sponsor_seconds: u32,
}

impl Default for Widgets {
    fn default() -> Self {
        Self {
            chat_font: 22,
            chat_max: 12,
            chat_fade: 0,
            events_max: 6,
            goal_title: "Objectif d'abonnements".into(),
            goal_kind: GoalKind::Subs,
            goal_target: 10,
            goal_current: 0,
            goal_cents: 0,
            counter_title: "Morts".into(),
            counter_value: 0,
            counter_command: "!mort".into(),
            credits_title: "Merci d'avoir regardé !".into(),
            credits_speed: 60,
            wheel: ["Pompes", "Chanson", "Défi", "Joker"].map(str::to_owned).to_vec(),
            emote_size: 72,
            emote_max: 6,
            emote_duration: 5.0,
            boss_name: "Boss".into(),
            boss_max: 5000,
            boss_hp: 5000,
            boss_damage: [500, 100, 100, 1, 1],
            boss_takeover: true,
            ticker: vec!["Bienvenue sur le direct !".into()],
            ticker_speed: 90,
            ticker_events: false,
            sponsors: Vec::new(),
            sponsor_seconds: 10,
        }
    }
}

/// De combien un événement fait avancer l'objectif.
pub fn goal_gain(kind: GoalKind, e: &EventKind) -> u32 {
    match (kind, e) {
        (GoalKind::Subs, EventKind::Sub { .. } | EventKind::Resub { .. } | EventKind::Gift { .. }) => 1,
        (GoalKind::Subs, EventKind::GiftBomb { count, .. }) => *count,
        (GoalKind::Bits, EventKind::Bits { amount }) => *amount,
        (GoalKind::Follows, EventKind::Follow) => 1,
        (GoalKind::Presents, EventKind::Present { coins, .. }) => *coins,
        _ => 0,
    }
}

/// Fait avancer l'objectif. Les dons s'ajoutent au centime près, sans
/// changer de monnaie.
pub fn goal_add(w: &mut Widgets, e: &EventKind) {
    let mut gain = goal_gain(w.goal_kind, e);
    if let (GoalKind::Tips, EventKind::Tip { amount }) = (w.goal_kind, e) {
        let total = u64::from(w.goal_cents) + obs_chat::socket::cents(amount);
        w.goal_cents = (total % 100) as u32;
        gain = u32::try_from(total / 100).unwrap_or(u32::MAX);
    }
    w.goal_current = w.goal_current.saturating_add(gain);
}

/// Dégâts d'un événement au boss.
pub fn boss_hit(w: &Widgets, e: &EventKind) -> u32 {
    let [sub, follow, tip, bit, coin] = w.boss_damage;
    match e {
        EventKind::Sub { .. } | EventKind::Resub { .. } | EventKind::Gift { .. } => sub,
        EventKind::GiftBomb { count, .. } => sub.saturating_mul(*count),
        EventKind::Follow => follow,
        EventKind::Tip { amount } => {
            u32::try_from(obs_chat::socket::cents(amount) * u64::from(tip) / 100).unwrap_or(u32::MAX)
        }
        EventKind::Bits { amount } => bit.saturating_mul(*amount),
        EventKind::Present { coins, .. } => coin.saturating_mul(*coins),
        _ => 0,
    }
}

/// Un événement frappe le boss (ou le soigne, si c'est lui qui donne) ; le
/// message pour la page, `None` s'il ne se passe rien.
pub fn boss_event(w: &mut Widgets, e: &Event) -> Option<Value> {
    let n = boss_hit(w, &e.kind);
    if n == 0 {
        return None;
    }
    let max = w.boss_max.max(1);
    let own = w.boss_takeover && e.user.eq_ignore_ascii_case(&w.boss_name);
    let mut killed = false;
    if own {
        w.boss_hp = w.boss_hp.saturating_add(n).min(max);
    } else {
        w.boss_hp = w.boss_hp.min(max).saturating_sub(n);
        if w.boss_hp == 0 {
            killed = true;
            w.boss_hp = max;
            if w.boss_takeover {
                w.boss_name = e.user.clone();
            }
        }
    }
    Some(json!({"type": "boss", "user": e.user, "n": n, "heal": own, "killed": killed}))
}

/// Le message est-il la commande du compteur, tapée par le streamer ou un
/// modérateur ?
pub fn counter_command(w: &Widgets, m: &Message) -> bool {
    let cmd = w.counter_command.trim();
    !cmd.is_empty()
        && m.text().trim().eq_ignore_ascii_case(cmd)
        && m.badges.iter().any(|b| b == "broadcaster" || b == "moderator")
}

fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Un message pour le chat à l'écran et le mur d'emotes.
pub fn chat_json(m: &Message, parts: &[Piece]) -> Value {
    let [r, g, b] = readable(m.color.unwrap_or_else(|| default_color(&m.user)));
    let parts: Vec<Value> = parts
        .iter()
        .map(|p| match p {
            Piece::Text(t) => json!({"text": t}),
            Piece::Emote { code, url } => json!({"emote": url, "code": code}),
        })
        .collect();
    json!({
        "type": "chat",
        "id": m.id,
        "channel": m.channel,
        "user_id": m.user_id,
        "user": m.user,
        "color": format!("#{r:02x}{g:02x}{b:02x}"),
        "parts": parts,
    })
}

/// Les derniers événements, du plus récent au plus ancien.
pub fn event_list<'a>(events: impl DoubleEndedIterator<Item = &'a Event>, n: usize) -> Value {
    Value::Array(
        events
            .rev()
            .take(n)
            .map(
                |e| json!({"key": format!("{}-{}", millis(e.time), e.user), "user": e.user, "text": describe(&e.kind)}),
            )
            .collect(),
    )
}

/// Les noms du générique depuis `since`, par rubrique, chacun une fois
/// (avec son total pour les offerts, les raids et les bits).
pub fn credits<'a>(events: impl Iterator<Item = &'a Event>, since: SystemTime) -> Value {
    let mut subs: Vec<String> = Vec::new();
    let mut resubs: Vec<String> = Vec::new();
    let mut gifts: Vec<(String, u32)> = Vec::new();
    let mut raids: Vec<(String, u32)> = Vec::new();
    let mut bits: Vec<(String, u32)> = Vec::new();
    let mut follows: Vec<String> = Vec::new();
    let mut tips: Vec<String> = Vec::new();
    let mut presents: Vec<(String, u32)> = Vec::new();
    fn once(list: &mut Vec<String>, name: &str) {
        if !list.iter().any(|n| n == name) {
            list.push(name.to_owned());
        }
    }
    fn add(list: &mut Vec<(String, u32)>, name: &str, n: u32) {
        match list.iter_mut().find(|(k, _)| k == name) {
            Some((_, v)) => *v += n,
            None => list.push((name.to_owned(), n)),
        }
    }
    for e in events.filter(|e| e.time >= since) {
        match &e.kind {
            EventKind::Sub { .. } => once(&mut subs, &e.user),
            EventKind::Resub { .. } => once(&mut resubs, &e.user),
            EventKind::Gift { .. } => add(&mut gifts, &e.user, 1),
            EventKind::GiftBomb { count, .. } => add(&mut gifts, &e.user, *count),
            EventKind::Raid { viewers } => add(&mut raids, &e.user, *viewers),
            EventKind::Bits { amount } => add(&mut bits, &e.user, *amount),
            EventKind::Follow => once(&mut follows, &e.user),
            EventKind::Tip { amount } => tips.push(format!("{} ({amount})", e.user)),
            EventKind::Present { coins, .. } => add(&mut presents, &e.user, *coins),
            EventKind::Announcement | EventKind::Share => {}
        }
    }
    let with = |l: Vec<(String, u32)>, unit: &str| -> Vec<String> {
        l.into_iter().map(|(n, v)| format!("{n} ({v} {unit})")).collect()
    };
    let sections = [
        ("Nouveaux abonnés", subs),
        ("Réabonnés", resubs),
        ("Abonnements offerts", with(gifts, "offerts")),
        ("Nouveaux follows", follows),
        ("Dons", tips),
        ("Cadeaux", with(presents, "pièces")),
        ("Raids", with(raids, "spectateurs")),
        ("Bits", with(bits, "bits")),
    ];
    Value::Array(
        sections
            .into_iter()
            .filter(|(_, names)| !names.is_empty())
            .map(|(title, names)| json!({"title": title, "names": names}))
            .collect(),
    )
}

/// Tirage de la roue : une case au hasard, et où l'aiguille s'arrête dans
/// la case (de -0,35 à 0,35 de sa largeur autour du milieu).
pub fn spin(entries: &[String]) -> Option<(usize, f32)> {
    if entries.is_empty() {
        return None;
    }
    let r = getrandom::u64().ok()?;
    let index = (r % entries.len() as u64) as usize;
    let jitter = ((r >> 32) % 1000) as f32 / 1000.0 * 0.7 - 0.35;
    Some((index, jitter))
}

/// Partagé par toutes les pages : réglages, données et flux en direct.
const COMMON_JS: &str = r#"
let R = null, ETAT = {};
const hooks = { reglages: [], etat: {}, msg: {} };
function onReglages(f) { hooks.reglages.push(f); if (R) f(R); }
function onEtat(k, f) { (hooks.etat[k] = hooks.etat[k] || []).push(f); if (k in ETAT) f(ETAT[k]); }
function onMsg(t, f) { (hooks.msg[t] = hooks.msg[t] || []).push(f); }
function loadReglages() {
  return fetch('/reglages').then(r => r.json()).then(v => {
    R = v;
    document.documentElement.style.setProperty('--accent', v.accent);
    document.documentElement.style.setProperty('--text', v.text_color);
    hooks.reglages.forEach(f => f(v));
  }).catch(() => {});
}
function loadEtat() {
  return fetch('/etat').then(r => r.json()).then(v => {
    ETAT = v;
    for (const k in v) (hooks.etat[k] || []).forEach(f => f(v[k]));
  }).catch(() => {});
}
function ecouter() {
  const ws = new WebSocket('ws://' + location.host + '/ws');
  ws.onopen = () => { loadReglages(); loadEtat(); };
  ws.onmessage = e => {
    const m = JSON.parse(e.data);
    if (m.type === 'reglages') loadReglages();
    else if (m.type === 'etat') { ETAT[m.cle] = m.valeur; (hooks.etat[m.cle] || []).forEach(f => f(m.valeur)); }
    else (hooks.msg[m.type] || []).forEach(f => f(m));
  };
  ws.onclose = () => setTimeout(ecouter, 2000);
}
"#;

const BASE_CSS: &str = r#"
html, body { margin: 0; background: transparent; overflow: hidden; width: 100%; height: 100%; }
body { font-family: "Segoe UI", system-ui, sans-serif; color: var(--text, #fff); }
.ombre { text-shadow: 0 2px 6px rgba(0,0,0,.75), 0 0 2px rgba(0,0,0,.9); }
@keyframes entree { from { opacity: 0; transform: translateY(14px); } to { opacity: 1; transform: none; } }
"#;

const CHAT: (&str, &str, &str) = (
    r#"
#list { position: absolute; left: 0; right: 0; bottom: 0; display: flex; flex-direction: column;
  justify-content: flex-end; padding: 12px; gap: 6px; }
.m { font-weight: 600; line-height: 1.35; overflow-wrap: anywhere; animation: entree .3s ease-out; }
.m .n { font-weight: 800; }
.m img { height: 1.6em; vertical-align: middle; margin: 0 2px; }
.m.sort { transition: opacity .6s; opacity: 0; }
"#,
    r#"<div id="list"></div>"#,
    r#"
const list = document.getElementById('list');
function trim() { const max = R ? R.widgets.chat_max : 12; while (list.children.length > max) list.firstChild.remove(); }
onReglages(r => { document.body.style.fontSize = r.widgets.chat_font + 'px'; trim(); });
onMsg('chat', m => {
  const d = document.createElement('div'); d.className = 'm ombre';
  d.dataset.id = m.id; d.dataset.user = m.user_id; d.dataset.channel = m.channel;
  const n = document.createElement('span'); n.className = 'n'; n.style.color = m.color; n.textContent = m.user;
  d.appendChild(n); d.appendChild(document.createTextNode(' : '));
  for (const p of m.parts) {
    if (p.emote) { const i = new Image(); i.src = p.emote; i.alt = p.code; d.appendChild(i); }
    else d.appendChild(document.createTextNode(p.text));
  }
  list.appendChild(d); trim();
  const fade = R ? R.widgets.chat_fade : 0;
  if (fade > 0) setTimeout(() => { d.classList.add('sort'); setTimeout(() => d.remove(), 700); }, fade * 1000);
});
onMsg('suppr', m => {
  for (const d of [...list.children])
    if ((m.id && d.dataset.id === m.id) || (m.user_id && d.dataset.user === m.user_id)) d.remove();
});
onMsg('vide', m => { for (const d of [...list.children]) if (d.dataset.channel === m.channel) d.remove(); });
ecouter();
"#,
);

const EVENTS: (&str, &str, &str) = (
    r#"
#list { display: flex; flex-direction: column; gap: 8px; padding: 12px; }
.e { background: rgba(0,0,0,.6); border-left: 5px solid var(--accent); border-radius: 6px; padding: 9px 14px;
  font-weight: 600; font-size: 20px; }
.e.neuf { animation: entree .35s ease-out; }
.e b { color: var(--accent); font-weight: 800; }
"#,
    r#"<div id="list"></div>"#,
    r#"
const list = document.getElementById('list');
let seen = new Set(), first = true;
function draw() {
  const v = ETAT.evenements || [], max = R ? R.widgets.events_max : 6;
  list.textContent = '';
  const now = new Set();
  for (const e of v.slice(0, max)) {
    const d = document.createElement('div'); d.className = 'e ombre' + (first || seen.has(e.key) ? '' : ' neuf');
    const b = document.createElement('b'); b.textContent = e.user;
    d.appendChild(b); d.appendChild(document.createTextNode(' ' + e.text));
    list.appendChild(d); now.add(e.key);
  }
  seen = now; first = false;
}
onReglages(draw);
onEtat('evenements', draw);
ecouter();
"#,
);

const GOAL: (&str, &str, &str) = (
    r#"
body { padding: 14px 18px; box-sizing: border-box; }
#t { font-weight: 800; font-size: 28px; margin: 0 0 8px 4px; white-space: nowrap; }
#bar { position: relative; height: 48px; border-radius: 24px; background: rgba(0,0,0,.6); overflow: hidden;
  border: 2px solid rgba(255,255,255,.25); }
#fill { position: absolute; left: 0; top: 0; bottom: 0; width: 0; background: var(--accent);
  transition: width .8s cubic-bezier(.2,.8,.2,1); }
#v { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center;
  font-weight: 800; font-size: 22px; }
"#,
    r#"<div id="t" class="ombre"></div><div id="bar"><div id="fill"></div><div id="v" class="ombre"></div></div>"#,
    r#"
onReglages(r => {
  const w = r.widgets;
  document.getElementById('t').textContent = w.goal_title;
  const p = w.goal_target > 0 ? Math.min(1, w.goal_current / w.goal_target) : 0;
  document.getElementById('fill').style.width = (p * 100) + '%';
  document.getElementById('v').textContent =
    w.goal_current + ' / ' + w.goal_target + ({ bits: ' bits', presents: ' pièces' }[w.goal_kind] || '');
});
ecouter();
"#,
);

const COUNTER: (&str, &str, &str) = (
    r#"
#c { font-weight: 800; padding: 12px 16px; white-space: nowrap; }
#v { color: var(--accent); display: inline-block; }
#v.saut { animation: saut .45s ease-out; }
@keyframes saut { 40% { transform: scale(1.4); } }
"#,
    r#"<div id="c" class="ombre"><span id="t"></span> <span id="v"></span></div>"#,
    r#"
let last = null;
onReglages(r => {
  const w = r.widgets, v = document.getElementById('v');
  document.getElementById('c').style.fontSize = r.font_size + 'px';
  document.getElementById('t').textContent = w.counter_title + ' :';
  v.textContent = w.counter_value;
  if (last !== null && last !== w.counter_value) { v.classList.remove('saut'); void v.offsetWidth; v.classList.add('saut'); }
  last = w.counter_value;
});
ecouter();
"#,
);

const CREDITS: (&str, &str, &str) = (
    r#"
#roll { position: absolute; left: 0; right: 0; top: 0; text-align: center; font-weight: 600; will-change: transform; }
h1 { font-size: 1.5em; font-weight: 800; margin: 0 0 30px; }
h2 { font-size: .8em; font-weight: 800; color: var(--accent); margin: 40px 0 12px; text-transform: uppercase;
  letter-spacing: .1em; }
.n { margin: 6px 0; }
"#,
    r#"<div id="roll" class="ombre"></div>"#,
    r#"
const roll = document.getElementById('roll');
let y = null, t0 = null;
function build() {
  roll.textContent = '';
  const h = document.createElement('h1'); h.textContent = R ? R.widgets.credits_title : ''; roll.appendChild(h);
  for (const s of ETAT.credits || []) {
    const t = document.createElement('h2'); t.textContent = s.title; roll.appendChild(t);
    for (const n of s.names) { const d = document.createElement('div'); d.className = 'n'; d.textContent = n; roll.appendChild(d); }
  }
}
function frame(t) {
  if (R) {
    document.body.style.fontSize = Math.round(R.font_size * 0.75) + 'px';
    if (y === null || y < -roll.offsetHeight) { build(); y = innerHeight; }
    else if (t0 !== null) y -= (t - t0) / 1000 * R.widgets.credits_speed;
    roll.style.transform = 'translateY(' + y + 'px)';
  }
  t0 = t;
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
ecouter();
"#,
);

const WHEEL: (&str, &str, &str) = (
    r#"
#w { display: block; margin: 0 auto; }
#res { text-align: center; font-weight: 800; font-size: 40px; color: var(--accent); min-height: 56px;
  opacity: 0; transition: opacity .3s; }
#res.on { opacity: 1; }
"#,
    r#"<canvas id="w" width="620" height="620"></canvas><div id="res" class="ombre"></div>"#,
    r#"
const cv = document.getElementById('w'), g = cv.getContext('2d'), res = document.getElementById('res');
let angle = 0, entries = null, hideAt = 0;
const COLORS = ['#2dd4bf', '#f59e0b', '#ef4444', '#3b82f6', '#22c55e', '#ec4899', '#eab308', '#64748b'];
function draw() {
  const e = entries || (R ? R.widgets.wheel : []), n = Math.max(e.length, 1), seg = Math.PI * 2 / n;
  const c = 310, rad = 290;
  g.clearRect(0, 0, cv.width, cv.height);
  for (let i = 0; i < n; i++) {
    const a0 = angle - Math.PI / 2 + i * seg;
    g.beginPath(); g.moveTo(c, c); g.arc(c, c, rad, a0, a0 + seg); g.closePath();
    g.fillStyle = i === 0 && R ? R.accent : COLORS[i % COLORS.length]; g.fill();
    g.strokeStyle = 'rgba(0,0,0,.35)'; g.lineWidth = 2; g.stroke();
    // Texte le long du rayon, jamais à l'envers (moitié gauche retournée).
    const mid = a0 + seg / 2, left = Math.cos(mid) < 0;
    g.save(); g.translate(c, c); g.rotate(left ? mid + Math.PI : mid);
    g.fillStyle = '#fff'; g.font = '800 26px "Segoe UI", system-ui, sans-serif';
    g.textAlign = left ? 'left' : 'right'; g.textBaseline = 'middle';
    g.shadowColor = 'rgba(0,0,0,.6)'; g.shadowBlur = 4;
    g.fillText(e[i] || '', left ? -(rad - 20) : rad - 20, 0, rad - 70); g.restore();
  }
  g.beginPath(); g.arc(c, c, 34, 0, Math.PI * 2); g.fillStyle = '#16161a'; g.fill();
  g.lineWidth = 4; g.strokeStyle = '#fff'; g.stroke();
  g.beginPath(); g.moveTo(c - 20, 4); g.lineTo(c + 20, 4); g.lineTo(c, 46); g.closePath();
  g.fillStyle = '#fff'; g.fill(); g.strokeStyle = 'rgba(0,0,0,.5)'; g.lineWidth = 2; g.stroke();
}
onReglages(() => { if (!entries) draw(); });
onMsg('roue', m => {
  entries = m.entries;
  const n = entries.length, seg = Math.PI * 2 / n;
  const goal = -((m.index + 0.5 + m.jitter) * seg);
  const from = angle, turns = Math.PI * 2 * 6;
  let to = goal; while (to < from + turns) to += Math.PI * 2;
  const t0 = performance.now(), dur = 5500;
  res.classList.remove('on');
  function step(t) {
    const p = Math.min(1, (t - t0) / dur), k = 1 - Math.pow(1 - p, 3);
    angle = from + (to - from) * k; draw();
    if (p < 1) requestAnimationFrame(step);
    else { angle = to % (Math.PI * 2); res.textContent = entries[m.index]; res.classList.add('on');
      hideAt = performance.now() + 8000; setTimeout(() => { if (performance.now() >= hideAt) res.classList.remove('on'); }, 8000); }
  }
  requestAnimationFrame(step);
});
draw();
ecouter();
"#,
);

const EMOTES: (&str, &str, &str) = (
    r#"
.em { position: absolute; bottom: 0; object-fit: contain; }
"#,
    "",
    r#"
onMsg('chat', m => {
  if (!R) return;
  const w = R.widgets, size = w.emote_size;
  let k = 0;
  for (const p of m.parts) {
    if (!p.emote) continue;
    if (k++ >= w.emote_max) break;
    const i = new Image(); i.src = p.emote; i.className = 'em';
    i.style.width = size + 'px'; i.style.height = size + 'px';
    i.style.left = Math.round(Math.random() * Math.max(0, innerWidth - size)) + 'px';
    document.body.appendChild(i);
    const drift = (Math.random() - 0.5) * 160;
    i.animate([
      { transform: 'translate(0, ' + size + 'px) scale(.5)', opacity: 0 },
      { transform: 'translate(' + drift / 4 + 'px, -' + innerHeight * 0.15 + 'px) scale(1)', opacity: 1, offset: 0.15 },
      { transform: 'translate(' + drift + 'px, -' + innerHeight * 0.85 + 'px) scale(1)', opacity: 1, offset: 0.85 },
      { transform: 'translate(' + drift + 'px, -' + innerHeight + 'px) scale(1)', opacity: 0 },
    ], { duration: w.emote_duration * 1000, easing: 'linear', delay: k * 120, fill: 'backwards' }).onfinish = () => i.remove();
  }
});
ecouter();
"#,
);

const BOSS: (&str, &str, &str) = (
    r#"
body { padding: 12px 18px; box-sizing: border-box; }
#haut { display: flex; justify-content: space-between; align-items: baseline; font-weight: 800; font-size: 28px;
  margin: 0 4px 8px; white-space: nowrap; }
#pv { font-size: 20px; opacity: .9; }
#bar { position: relative; height: 40px; border-radius: 8px; background: rgba(0,0,0,.65); overflow: hidden;
  border: 2px solid rgba(255,255,255,.25); }
#perdu, #vie { position: absolute; left: 0; top: 0; bottom: 0; width: 100%; }
#perdu { background: #fff; opacity: .55; transition: width 1.1s ease-out .25s; }
#vie { background: var(--accent); transition: width .35s cubic-bezier(.2,.8,.2,1); }
#coup { height: 34px; font-weight: 700; font-size: 20px; margin: 6px 4px 0; opacity: 0; transition: opacity .3s; }
#coup.on { opacity: 1; }
#coup b { color: var(--accent); }
.choc { animation: choc .4s; }
@keyframes choc { 20% { transform: translateX(-7px); } 45% { transform: translateX(6px); } 70% { transform: translateX(-3px); } }
"#,
    r#"<div id="haut" class="ombre"><span id="nom"></span><span id="pv"></span></div>
<div id="bar"><div id="perdu"></div><div id="vie"></div></div><div id="coup" class="ombre"></div>"#,
    r#"
const $ = id => document.getElementById(id);
let cache = null;
onReglages(r => {
  const w = r.widgets, max = Math.max(1, w.boss_max), p = Math.min(1, w.boss_hp / max) * 100 + '%';
  $('nom').textContent = w.boss_name;
  $('pv').textContent = w.boss_hp.toLocaleString('fr-FR') + ' / ' + max.toLocaleString('fr-FR');
  $('vie').style.width = p; $('perdu').style.width = p;
});
onMsg('boss', m => {
  const c = $('coup'); c.textContent = '';
  const b = document.createElement('b'); b.textContent = m.user; c.appendChild(b);
  c.appendChild(document.createTextNode(m.killed ? ' abat le boss !' : (m.heal ? ' se soigne de ' : ' frappe : −') + m.n.toLocaleString('fr-FR')));
  c.classList.add('on'); clearTimeout(cache); cache = setTimeout(() => c.classList.remove('on'), 4500);
  if (!m.heal) { $('bar').classList.remove('choc'); void $('bar').offsetWidth; $('bar').classList.add('choc'); }
});
ecouter();
"#,
);

const TICKER: (&str, &str, &str) = (
    r#"
body { background: rgba(0,0,0,.6); border-left: 6px solid var(--accent); box-sizing: border-box; }
#t { position: absolute; top: 0; height: 100%; display: flex; align-items: center; gap: 28px; white-space: nowrap;
  font-weight: 700; font-size: 26px; will-change: transform; }
#t i { width: 8px; height: 8px; border-radius: 50%; background: var(--accent); flex: none; }
#t b { color: var(--accent); font-weight: 800; }
"#,
    r#"<div id="t" class="ombre"></div>"#,
    r#"
const t = document.getElementById('t');
let x = null, t0 = null;
// Le texte est refait quand il est entièrement sorti, jamais en route.
function build() {
  t.textContent = '';
  const add = f => { if (t.children.length) t.appendChild(document.createElement('i')); const s = document.createElement('span'); f(s); t.appendChild(s); };
  for (const l of R.widgets.ticker) if (l.trim()) add(s => s.textContent = l);
  if (R.widgets.ticker_events) for (const e of (ETAT.evenements || []).slice(0, 8)) add(s => {
    const b = document.createElement('b'); b.textContent = e.user; s.appendChild(b); s.appendChild(document.createTextNode(' ' + e.text));
  });
}
function frame(n) {
  if (R) {
    if (x === null || x < -t.offsetWidth) { build(); x = innerWidth; }
    else if (t0 !== null) x -= Math.min(.1, (n - t0) / 1000) * R.widgets.ticker_speed;
    t.style.transform = 'translateX(' + x + 'px)';
  }
  t0 = n; requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
ecouter();
"#,
);

const SPONSORS: (&str, &str, &str) = (
    r#"
img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; opacity: 0;
  transition: opacity .8s; }
img.on { opacity: 1; }
"#,
    "",
    r#"
let list = '', at = 0, timer = null;
function show() {
  clearTimeout(timer);
  const imgs = document.querySelectorAll('img');
  if (!imgs.length) return;
  at %= imgs.length;
  imgs.forEach((m, i) => m.classList.toggle('on', i === at));
  at++;
  timer = setTimeout(show, Math.max(1, R.widgets.sponsor_seconds) * 1000);
}
onReglages(r => {
  const now = JSON.stringify(r.widgets.sponsors);
  if (now === list) return;
  list = now; at = 0;
  document.body.querySelectorAll('img').forEach(m => m.remove());
  r.widgets.sponsors.forEach((f, i) => {
    const m = new Image(); m.src = '/fichier/sponsor/' + i + '?' + encodeURIComponent(f); document.body.appendChild(m);
  });
  setTimeout(show, 60);
});
ecouter();
"#,
);

const POLL: (&str, &str, &str) = (
    r#"
#s { margin: 12px; padding: 18px 20px; background: rgba(12,14,18,.86); border-radius: 12px;
  border-top: 5px solid var(--accent); opacity: 0; transform: translateY(16px); transition: opacity .4s, transform .4s; }
#s.on { opacity: 1; transform: none; }
#q { font-weight: 800; font-size: 26px; margin-bottom: 12px; overflow-wrap: anywhere; }
.o { margin: 8px 0; position: relative; height: 40px; border-radius: 8px; background: rgba(255,255,255,.1); overflow: hidden; }
.o .f { position: absolute; left: 0; top: 0; bottom: 0; width: 0; background: var(--accent); opacity: .75;
  transition: width .5s ease-out; }
.o .l, .o .p { position: absolute; top: 0; line-height: 40px; font-weight: 700; font-size: 20px; white-space: nowrap; }
.o .l { left: 12px; right: 90px; overflow: hidden; text-overflow: ellipsis; }
.o .p { right: 12px; }
.o.gagne { outline: 3px solid #fff; }
#n { margin-top: 10px; font-weight: 600; font-size: 17px; opacity: .85; }
"#,
    r#"<div id="s"><div id="q" class="ombre"></div><div id="l"></div><div id="n"></div></div>"#,
    r#"
const $ = id => document.getElementById(id);
let cache = null, shown = '';
onEtat('sondage', v => {
  clearTimeout(cache);
  if (!v) { $('s').classList.remove('on'); return; }
  $('q').textContent = v.question;
  const key = JSON.stringify(v.options.map(o => o.text));
  if (key !== shown) {
    shown = key; $('l').textContent = '';
    v.options.forEach(() => {
      const d = document.createElement('div'); d.className = 'o';
      for (const c of ['f', 'l ombre', 'p ombre']) { const s = document.createElement('div'); s.className = c; d.appendChild(s); }
      $('l').appendChild(d);
    });
  }
  const best = Math.max(...v.options.map(o => o.votes));
  v.options.forEach((o, i) => {
    const d = $('l').children[i], p = v.total ? Math.round(100 * o.votes / v.total) : 0;
    d.children[0].style.width = p + '%'; d.children[1].textContent = (i + 1) + '. ' + o.text;
    d.children[2].textContent = p + ' %'; d.classList.toggle('gagne', !v.open && best > 0 && o.votes === best);
  });
  $('n').textContent = v.total + (v.total > 1 ? ' votes' : ' vote') + (v.open ? ' · tapez le numéro dans le chat' : ' · terminé');
  $('s').classList.add('on');
  if (!v.open) cache = setTimeout(() => $('s').classList.remove('on'), 15000);
});
ecouter();
"#,
);

const RAFFLE: (&str, &str, &str) = (
    r#"
#s { margin: 12px; padding: 18px 22px; background: rgba(12,14,18,.86); border-radius: 12px; text-align: center;
  border-top: 5px solid var(--accent); opacity: 0; transform: translateY(16px); transition: opacity .4s, transform .4s; }
#s.on { opacity: 1; transform: none; }
#t { font-weight: 800; font-size: 26px; }
#n { font-weight: 800; font-size: 46px; color: var(--accent); margin: 8px 0; white-space: nowrap; overflow: hidden;
  text-overflow: ellipsis; }
#n.fin { animation: fin .6s cubic-bezier(.2,1.6,.4,1); }
@keyframes fin { from { transform: scale(.6); } }
#p { font-weight: 600; font-size: 18px; opacity: .85; }
"#,
    r#"<div id="s"><div id="t" class="ombre"></div><div id="n" class="ombre"></div><div id="p"></div></div>"#,
    r#"
const $ = id => document.getElementById(id);
let cache = null, vu = 0;
const pers = n => n + (n > 1 ? ' participants' : ' participant');
onEtat('concours', v => {
  clearTimeout(cache);
  if (!v) { $('s').classList.remove('on'); return; }
  $('p').textContent = pers(v.entries);
  $('t').textContent = v.prize || 'Concours';
  if (v.winner) return tirage(v);
  $('n').className = ''; $('n').textContent = v.open ? 'Tapez ' + v.keyword : 'Inscriptions fermées';
  $('s').classList.add('on');
});
function tirage(v) {
  $('s').classList.add('on');
  if (vu === v.draw) { $('n').textContent = v.winner; return; }
  vu = v.draw;
  const n = $('n'), noms = v.names.length ? v.names : [v.winner], t0 = performance.now();
  n.className = '';
  (function roule(i) {
    if (performance.now() - t0 > 3200) {
      n.textContent = v.winner; n.className = 'fin'; $('p').textContent = 'gagne parmi ' + pers(v.entries);
      cache = setTimeout(() => $('s').classList.remove('on'), 20000); return;
    }
    n.textContent = noms[i % noms.length];
    setTimeout(() => roule(i + 1), 60 + (performance.now() - t0) / 18);
  })(0);
}
ecouter();
"#,
);

/// La page d'un widget (`None` : pas un widget).
pub fn html(path: &str) -> Option<String> {
    let (css, body, js) = match path {
        "chat" => CHAT,
        "evenements" => EVENTS,
        "objectif" => GOAL,
        "compteur" => COUNTER,
        "credits" => CREDITS,
        "roue" => WHEEL,
        "emotes" => EMOTES,
        "musique" => crate::music::PAGE,
        "boss" => BOSS,
        "bandeau" => TICKER,
        "sponsors" => SPONSORS,
        "sondage" => POLL,
        "concours" => RAFFLE,
        _ => return None,
    };
    Some(format!(
        "<!DOCTYPE html><html lang=\"fr\"><head><meta charset=\"utf-8\"><style>{BASE_CSS}{css}</style></head>\
         <body>{body}<script>{COMMON_JS}{js}</script></body></html>"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_chat::Platform;

    fn ev(user: &str, kind: EventKind, t: SystemTime) -> Event {
        Event {
            platform: Platform::Twitch,
            channel: "c".into(),
            user: user.into(),
            kind,
            message: String::new(),
            time: t,
        }
    }

    #[test]
    fn objectif_et_generique() {
        assert_eq!(goal_gain(GoalKind::Subs, &EventKind::GiftBomb { tier: 1, count: 5 }), 5);
        assert_eq!(goal_gain(GoalKind::Subs, &EventKind::Resub { tier: 1, months: 3 }), 1);
        assert_eq!(goal_gain(GoalKind::Subs, &EventKind::Bits { amount: 100 }), 0);
        assert_eq!(goal_gain(GoalKind::Bits, &EventKind::Bits { amount: 100 }), 100);
        assert_eq!(goal_gain(GoalKind::Follows, &EventKind::Follow), 1);
        let mut w = Widgets { goal_kind: GoalKind::Tips, ..Widgets::default() };
        for amount in ["2,50 €", "2,75 €", "$1"] {
            goal_add(&mut w, &EventKind::Tip { amount: amount.into() });
        }
        assert_eq!((w.goal_current, w.goal_cents), (6, 25));
        let t0 = SystemTime::now();
        let old = t0 - std::time::Duration::from_secs(60);
        let list = [
            ev("Ancien", EventKind::Sub { tier: 1 }, old),
            ev("Alice", EventKind::Sub { tier: 1 }, t0),
            ev("Alice", EventKind::Sub { tier: 1 }, t0),
            ev("Carl", EventKind::GiftBomb { tier: 1, count: 5 }, t0),
            ev("Carl", EventKind::Gift { tier: 1, recipient: "Dan".into() }, t0),
            ev("Eve", EventKind::Bits { amount: 100 }, t0),
            ev("Eve", EventKind::Bits { amount: 50 }, t0),
            ev("Fan", EventKind::Follow, t0),
            ev("Don", EventKind::Tip { amount: "5 €".into() }, t0),
            ev("Eve", EventKind::Bits { amount: 50 }, t0),
        ];
        let c = credits(list.iter(), t0);
        assert_eq!(
            c,
            json!([
                {"title": "Nouveaux abonnés", "names": ["Alice"]},
                {"title": "Abonnements offerts", "names": ["Carl (6 offerts)"]},
                {"title": "Nouveaux follows", "names": ["Fan"]},
                {"title": "Dons", "names": ["Don (5 €)"]},
                {"title": "Bits", "names": ["Eve (200 bits)"]},
            ])
        );
        let l = event_list(list.iter(), 2);
        assert_eq!(l[0]["user"], "Eve");
        assert_eq!(l[0]["text"], "envoie 50 bits");
        assert_eq!(l.as_array().unwrap().len(), 2);
    }

    #[test]
    fn boss_du_direct() {
        let t = SystemTime::now();
        let mut w = Widgets { boss_max: 600, boss_hp: 600, ..Widgets::default() };
        assert!(boss_event(&mut w, &ev("Max", EventKind::Announcement, t)).is_none());
        let v = boss_event(&mut w, &ev("Léa", EventKind::Sub { tier: 1 }, t)).unwrap();
        assert_eq!((w.boss_hp, v["killed"].as_bool()), (100, Some(false)));
        // 1,50 € à 100 de dégâts l'unité : 150, le boss tombe et Max le remplace.
        let v = boss_event(&mut w, &ev("Max", EventKind::Tip { amount: "1,50 €".into() }, t)).unwrap();
        assert_eq!(v["killed"], true);
        assert_eq!((w.boss_name.as_str(), w.boss_hp), ("Max", 600));
        // Le boss se soigne, sans dépasser son maximum.
        boss_event(&mut w, &ev("Léa", EventKind::Bits { amount: 50 }, t));
        let v = boss_event(&mut w, &ev("max", EventKind::Follow, t)).unwrap();
        assert_eq!((w.boss_hp, v["heal"].as_bool()), (600, Some(true)));
    }

    #[test]
    fn commande_du_compteur() {
        let w = Widgets::default();
        let mut m = Message {
            platform: Platform::Twitch,
            channel: "c".into(),
            id: "1".into(),
            user_id: "1".into(),
            user: "Mod".into(),
            color: Some([0, 255, 0]),
            badges: vec!["moderator".into()],
            parts: vec![obs_chat::Part::Text(" !MORT ".into())],
            bits: 0,
            time: SystemTime::now(),
        };
        assert!(counter_command(&w, &m));
        m.badges = vec!["subscriber".into()];
        assert!(!counter_command(&w, &m), "seuls le streamer et les modérateurs");
        m.badges = vec!["broadcaster".into()];
        m.parts = vec![obs_chat::Part::Text("!mort encore".into())];
        assert!(!counter_command(&w, &m));
        let j = chat_json(&m, &[Piece::Text("salut ".into()), Piece::Emote { code: "Kappa".into(), url: "u".into() }]);
        assert_eq!(j["color"], "#00ff00");
        assert_eq!(j["parts"][1]["emote"], "u");
    }

    #[test]
    fn roue_au_hasard() {
        let e: Vec<String> = ["a", "b", "c"].map(str::to_owned).to_vec();
        let mut seen = [false; 3];
        for _ in 0..200 {
            let (i, j) = spin(&e).unwrap();
            assert!((-0.35..=0.35).contains(&j));
            seen[i] = true;
        }
        assert_eq!(seen, [true; 3]);
        assert!(spin(&[]).is_none());
        for p in &PAGES[1..] {
            assert!(html(p.path).unwrap().contains("ecouter();"), "{}", p.path);
        }
    }
}
