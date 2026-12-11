//! Widgets des overlays, comme ceux de Streamlabs et de StreamElements :
//! chat à l'écran, liste d'événements, objectif, compteur, générique de
//! fin, roue et mur d'emotes. Chacun est une page du serveur local
//! ([`crate::overlay`]) montrée par une source Navigateur ; ils lisent leurs
//! réglages (`/reglages`), leurs données (`/etat`) et reçoivent le chat en
//! direct (`/ws`).

use crate::chat::{Piece, default_color, describe, readable};
use obs_chat::{Event, EventKind, Message};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

/// Une page des overlays.
pub struct Page {
    /// Chemin servi (`/chat`…).
    pub path: &'static str,
    /// Nom de l'onglet de la fenêtre.
    pub title: &'static str,
    /// Nom donné à la source Navigateur.
    pub source: &'static str,
    /// Taille de la source.
    pub size: (i64, i64),
    pub help: &'static str,
}

pub const PAGES: [Page; 9] = [
    Page {
        path: "alertes",
        title: "Alertes",
        source: "Boîte d'alertes",
        size: (800, 600),
        help: "Follows, abonnements, dons, cadeaux, raids et bits des chaînes suivies dans le Chat, \
               l'un après l'autre, avec image, son et texte.",
    },
    Page {
        path: "chat",
        title: "Chat à l'écran",
        source: "Chat à l'écran",
        size: (420, 640),
        help: "Les messages des chaînes suivies dans le Chat, avec les couleurs des pseudos et les emotes \
               (Twitch, YouTube, TikTok, 7TV, BTTV, FFZ). Les messages supprimés par la modération disparaissent.",
    },
    Page {
        path: "evenements",
        title: "Liste d'événements",
        source: "Liste d'événements",
        size: (420, 420),
        help: "Les derniers événements de l'Activité : follows, abonnements, dons, cadeaux, raids et bits.",
    },
    Page {
        path: "objectif",
        title: "Objectif",
        source: "Objectif",
        size: (640, 140),
        help: "Une barre qui avance avec les abonnements, les follows, les dons, les bits ou les cadeaux reçus.",
    },
    Page {
        path: "compteur",
        title: "Compteur",
        source: "Compteur",
        size: (560, 120),
        help: "Un compteur affiché (morts, victoires…), changé ici ou par une commande du chat tapée par le \
               streamer ou un modérateur.",
    },
    Page {
        path: "credits",
        title: "Générique de fin",
        source: "Générique de fin",
        size: (800, 600),
        help: "Le générique qui défile : follows, abonnés, dons, cadeaux, raids et bits depuis \
               le début du direct (ou de la session s'il n'y a pas de direct).",
    },
    Page {
        path: "roue",
        title: "Roue",
        source: "Roue",
        size: (640, 720),
        help: "Une roue de choix : le tirage est fait au hasard par le logiciel, la roue tourne jusqu'à lui.",
    },
    Page {
        path: "emotes",
        title: "Mur d'emotes",
        source: "Mur d'emotes",
        size: (1920, 1080),
        help: "Les emotes envoyées dans le chat montent à l'écran.",
    },
    Page {
        path: "musique",
        title: "Musique",
        source: "Musique",
        size: (640, 440),
        help: "Les vidéos YouTube demandées par le chat (Outils > Bot de chat > Musique), jouées l'une après l'autre \
               par le lecteur de YouTube.",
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
