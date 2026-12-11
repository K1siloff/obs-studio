//! Overlays servis par le logiciel, comme les widgets de Streamlabs et de
//! StreamElements : des pages web locales (`http://127.0.0.1:<port>/…`)
//! affichées par une source Navigateur, qui reçoivent les événements du
//! chat en direct par WebSocket (`/ws`). Pas de flux `text/event-stream`
//! pour les pages : Chromium n'ouvre que 6 connexions HTTP à la fois vers un
//! même hôte, et chaque flux en garde une ; au-delà de 6 widgets, les
//! suivants attendraient sans fin. `/flux` reste pour les autres clients.
//!
//! La boîte d'alertes (`/alertes`) — abonnements, réabonnements,
//! abonnements offerts, raids et bits, chacun avec son message, son image
//! (GIF animé compris), son son et sa durée — et les widgets
//! ([`crate::overlay_widgets`]). Les réglages sont gardés dans `%APPDATA%\obs-rs-studio\alertes.json` ; le
//! serveur ne sert que les fichiers qui y sont choisis.

use obs_chat::{Event, EventKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// Port par défaut (obs-websocket est sur 4455).
pub const DEFAULT_PORT: u16 = 4460;

/// Les sortes d'alertes, dans l'ordre de la fenêtre.
pub const KINDS: [(&str, &str); 8] = [
    ("follow", "Follow"),
    ("sub", "Abonnement"),
    ("resub", "Réabonnement"),
    ("gift", "Abonnements offerts"),
    ("tip", "Don ou Super Chat"),
    ("present", "Cadeau TikTok"),
    ("raid", "Raid"),
    ("bits", "Bits"),
];

/// Une sorte d'alerte.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alert {
    pub enabled: bool,
    /// Message, avec `{nom}`, `{mois}`, `{nombre}`, `{destinataire}`,
    /// `{spectateurs}`, `{montant}`, `{niveau}`, `{cadeau}`, `{pieces}`.
    pub message: String,
    /// Image ou GIF (chemin sur le disque), vide pour aucune.
    pub image: String,
    /// Son (chemin sur le disque), vide pour aucun.
    pub sound: String,
    /// Volume du son, de 0 à 100.
    pub volume: u8,
    /// Durée d'affichage, en secondes.
    pub duration: f32,
    /// La voix lit cette alerte.
    pub spoken: bool,
}

impl Default for Alert {
    fn default() -> Self {
        Self {
            enabled: true,
            message: String::new(),
            image: String::new(),
            sound: String::new(),
            volume: 80,
            duration: 6.0,
            spoken: false,
        }
    }
}

/// Réglages des alertes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub port: u16,
    pub sub: Alert,
    pub resub: Alert,
    pub gift: Alert,
    pub raid: Alert,
    pub bits: Alert,
    pub follow: Alert,
    pub tip: Alert,
    pub present: Alert,
    /// Bits en dessous desquels rien ne s'affiche.
    pub min_bits: u32,
    /// Pièces TikTok en dessous desquelles un cadeau ne s'affiche pas.
    pub min_coins: u32,
    /// Taille du texte, en pixels.
    pub font_size: u32,
    /// Couleur du texte et des mots mis en valeur (`#rrggbb`).
    pub text_color: String,
    pub accent: String,
    pub voice: Voice,
    /// Étiquettes écrites dans des fichiers texte.
    pub labels: bool,
    pub widgets: crate::overlay_widgets::Widgets,
}

/// La voix qui lit les alertes (synthèse vocale de Windows).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub enabled: bool,
    /// Identifiant de la voix, vide pour celle de Windows.
    pub id: String,
    /// De -10 (lente) à 10 (rapide).
    pub rate: i32,
    /// Volume, de 0 à 100.
    pub volume: u8,
    /// Seulement le message de la personne, sans la phrase de l'alerte.
    pub message_only: bool,
    /// Lettres lues au plus.
    pub max: u32,
    /// Don en dessous duquel la voix se tait, en centimes.
    pub min_cents: u32,
}

impl Default for Voice {
    fn default() -> Self {
        Self { enabled: false, id: String::new(), rate: 0, volume: 80, message_only: false, max: 200, min_cents: 0 }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let a = |m: &str| Alert { message: m.to_owned(), ..Alert::default() };
        Self {
            port: DEFAULT_PORT,
            sub: a("{nom} vient de s'abonner !"),
            resub: a("{nom} se réabonne : {mois} mois !"),
            gift: a("{nom} offre {nombre} abonnement(s) !"),
            raid: a("{nom} arrive en raid avec {spectateurs} spectateurs !"),
            bits: Alert { spoken: true, ..a("{nom} envoie {montant} bits !") },
            follow: a("{nom} suit la chaîne !"),
            tip: Alert { spoken: true, ..a("{nom} donne {montant} !") },
            present: a("{nom} offre {nombre} × {cadeau} !"),
            min_bits: 1,
            min_coins: 10,
            font_size: 42,
            text_color: "#ffffff".into(),
            accent: "#a970ff".into(),
            voice: Voice::default(),
            labels: false,
            widgets: Default::default(),
        }
    }
}

impl Settings {
    pub fn kind(&self, k: &str) -> Option<&Alert> {
        match k {
            "sub" => Some(&self.sub),
            "resub" => Some(&self.resub),
            "gift" => Some(&self.gift),
            "raid" => Some(&self.raid),
            "bits" => Some(&self.bits),
            "follow" => Some(&self.follow),
            "tip" => Some(&self.tip),
            "present" => Some(&self.present),
            _ => None,
        }
    }

    pub fn kind_mut(&mut self, k: &str) -> Option<&mut Alert> {
        match k {
            "sub" => Some(&mut self.sub),
            "resub" => Some(&mut self.resub),
            "gift" => Some(&mut self.gift),
            "raid" => Some(&mut self.raid),
            "bits" => Some(&mut self.bits),
            "follow" => Some(&mut self.follow),
            "tip" => Some(&mut self.tip),
            "present" => Some(&mut self.present),
            _ => None,
        }
    }

    fn path() -> Option<PathBuf> {
        Some(crate::journal::data_dir()?.join("alertes.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path().ok_or_else(|| std::io::Error::other("dossier de données introuvable"))?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, p)
    }
}

/// `&`, `<`, `>`, `"` et `'` échappés pour le HTML.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Message en HTML : le texte échappé, les valeurs mises en valeur.
pub fn render(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&escape(&rest[..start]));
        let after = &rest[start + 1..];
        match after.find('}').map(|end| (&after[..end], end)) {
            Some((key, end)) if values.iter().any(|(k, _)| *k == key) => {
                let v = &values.iter().find(|(k, _)| *k == key).expect("clé trouvée").1;
                out.push_str(&format!("<span class=\"hl\">{}</span>", escape(v)));
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(&escape(rest));
    out
}

/// Message d'une alerte en texte simple, valeurs remplacées.
fn plain(template: &str, values: &[(&str, String)]) -> String {
    values.iter().fold(template.to_owned(), |t, (k, v)| t.replace(&format!("{{{k}}}"), v))
}

/// Ce que la voix lit d'une alerte, ou `None` si elle se tait : les
/// adresses sont retirées, les répétitions de lettres raccourcies.
pub fn spoken(s: &Settings, kind: &str, values: &[(&str, String)], message: &str) -> Option<String> {
    let (v, a) = (&s.voice, s.kind(kind)?);
    if !v.enabled || !a.enabled || !a.spoken {
        return None;
    }
    if kind == "tip" {
        let amount = values.iter().find(|(k, _)| *k == "montant").map_or("", |(_, v)| v.as_str());
        if obs_chat::socket::cents(amount) < u64::from(v.min_cents) {
            return None;
        }
    }
    let mut text = if v.message_only { String::new() } else { plain(&a.message, values) };
    for w in message.split_whitespace() {
        let low = w.to_lowercase();
        if low.contains("://") || low.starts_with("www.") {
            continue;
        }
        text.push(' ');
        let (mut last, mut run) = (' ', 0);
        for c in w.chars() {
            run = if c == last { run + 1 } else { 1 };
            last = c;
            if run <= 3 {
                text.push(c);
            }
        }
    }
    let text: String = text.trim().chars().take(v.max.clamp(20, 500) as usize).collect();
    text.chars().any(char::is_alphanumeric).then_some(text)
}

/// Sorte d'alerte et valeurs d'un événement du chat (`None` : pas
/// d'alerte, comme une annonce).
pub fn values_of(e: &Event) -> Option<(&'static str, Vec<(&'static str, String)>)> {
    let tier = |t: u8| if t == 0 { "Prime".to_owned() } else { t.to_string() };
    let name = ("nom", e.user.clone());
    Some(match &e.kind {
        EventKind::Sub { tier: t } => ("sub", vec![name, ("niveau", tier(*t))]),
        EventKind::Resub { tier: t, months } => {
            ("resub", vec![name, ("niveau", tier(*t)), ("mois", months.to_string())])
        }
        EventKind::GiftBomb { tier: t, count } => {
            ("gift", vec![name, ("niveau", tier(*t)), ("nombre", count.to_string()), ("destinataire", String::new())])
        }
        EventKind::Gift { tier: t, recipient } => {
            ("gift", vec![name, ("niveau", tier(*t)), ("nombre", "1".into()), ("destinataire", recipient.clone())])
        }
        EventKind::Raid { viewers } => ("raid", vec![name, ("spectateurs", viewers.to_string())]),
        EventKind::Bits { amount } => ("bits", vec![name, ("montant", amount.to_string())]),
        EventKind::Follow => ("follow", vec![name]),
        EventKind::Tip { amount } => ("tip", vec![name, ("montant", amount.clone())]),
        EventKind::Present { name: gift, count, coins } => (
            "present",
            vec![name, ("nombre", count.to_string()), ("cadeau", gift.clone()), ("pieces", coins.to_string())],
        ),
        EventKind::Announcement | EventKind::Share => return None,
    })
}

/// L'alerte envoyée à la page, ou `None` si cette sorte est coupée.
pub fn alert_json(s: &Settings, kind: &str, values: &[(&str, String)], message: &str) -> Option<Value> {
    let a = s.kind(kind).filter(|a| a.enabled)?;
    let number =
        |key: &str| values.iter().find(|(k, _)| *k == key).and_then(|(_, v)| v.parse::<u32>().ok()).unwrap_or(0);
    if (kind == "bits" && number("montant") < s.min_bits) || (kind == "present" && number("pieces") < s.min_coins) {
        return None;
    }
    let file = |path: &str, what: &str| (!path.is_empty()).then(|| format!("/fichier/{kind}/{what}"));
    Some(json!({
        "kind": kind,
        "html": render(&a.message, values),
        "message": escape(message),
        "image": file(&a.image, "image"),
        "sound": file(&a.sound, "son"),
        "volume": f32::from(a.volume.min(100)) / 100.0,
        "duration": a.duration.clamp(1.0, 60.0),
    }))
}

/// Exemple pour le bouton « Tester ».
pub fn sample(kind: &str) -> Vec<(&'static str, String)> {
    let name = ("nom", "Spectateur".to_owned());
    match kind {
        "resub" => vec![name, ("niveau", "1".into()), ("mois", "12".into())],
        "gift" => vec![name, ("niveau", "1".into()), ("nombre", "5".into()), ("destinataire", String::new())],
        "raid" => vec![name, ("spectateurs", "42".into())],
        "bits" => vec![name, ("montant", "500".into())],
        "tip" => vec![name, ("montant", "5,00 €".into())],
        "present" => {
            vec![name, ("nombre", "3".into()), ("cadeau", "Rose".into()), ("pieces", u32::MAX.to_string())]
        }
        "follow" => vec![name],
        _ => vec![name, ("niveau", "1".into())],
    }
}

/// Message à toutes les pages ouvertes ; une page fermée (ou trop lente)
/// quitte la liste.
fn broadcast(subs: &Subscribers, v: &Value) {
    let line = v.to_string();
    subs.lock().unwrap_or_else(|e| e.into_inner()).retain(|tx| tx.try_send(line.clone()).is_ok());
}

/// Pages abonnées au flux.
type Subscribers = Arc<Mutex<Vec<SyncSender<String>>>>;

/// Le serveur des overlays.
pub struct Server {
    pub port: u16,
    subs: Subscribers,
    settings: Arc<RwLock<Settings>>,
    /// Données des widgets (`/etat`), par clé.
    state: State,
    reports: Reports,
    /// Voix des dernières alertes : numéro et fichier WAV.
    voices: Voices,
    stop: Arc<AtomicBool>,
}

type State = Arc<RwLock<serde_json::Map<String, Value>>>;

/// Ce que la page « Musique » dit au logiciel (`12/fini`).
type Reports = Arc<Mutex<Vec<String>>>;

type Voices = Arc<Mutex<VecDeque<(u64, Vec<u8>)>>>;

/// Voix gardées pour les pages.
const VOICES_KEPT: usize = 12;

impl Server {
    /// Écoute sur `127.0.0.1:port` (0 : un port libre, pour les essais).
    pub fn start(port: u16, settings: Settings) -> Result<Self, String> {
        let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port} indisponible : {e}"))?;
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let subs: Subscribers = Arc::default();
        let settings = Arc::new(RwLock::new(settings));
        let stop = Arc::new(AtomicBool::new(false));
        let state: State = Arc::default();
        let reports = Reports::default();
        let (s2, set2, st2, stop2) = (subs.clone(), settings.clone(), state.clone(), stop.clone());
        let voices = Voices::default();
        let (r2, v2) = (reports.clone(), voices.clone());
        std::thread::Builder::new()
            .name("overlays".into())
            .spawn(move || {
                for c in l.incoming() {
                    if stop2.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(c) = c else { continue };
                    let (s3, set3, st3, r3) = (s2.clone(), set2.clone(), st2.clone(), r2.clone());
                    let v3 = v2.clone();
                    let _ = std::thread::Builder::new()
                        .name("overlay".into())
                        .spawn(move || serve(c, &s3, &set3, &st3, &r3, &v3));
                }
            })
            .map_err(|e| e.to_string())?;
        log::info!("Overlays: http://127.0.0.1:{port}/alertes");
        Ok(Self { port, subs, settings, state, reports, voices, stop })
    }

    pub fn url(&self, page: &str) -> String {
        format!("http://127.0.0.1:{}/{page}", self.port)
    }

    pub fn set_settings(&self, s: Settings) {
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = s;
        self.send(&json!({"type": "reglages"}));
    }

    /// Donnée d'un widget, gardée pour les pages qui s'ouvrent ensuite.
    pub fn publish(&self, key: &str, v: Value) {
        self.state.write().unwrap_or_else(|e| e.into_inner()).insert(key.to_owned(), v.clone());
        self.send(&json!({"type": "etat", "cle": key, "valeur": v}));
    }

    /// Message à toutes les pages ouvertes.
    pub fn send(&self, v: &Value) {
        broadcast(&self.subs, v);
    }

    /// Ce que la page « Musique » a dit depuis l'appel précédent.
    pub fn reports(&self) -> Vec<String> {
        std::mem::take(&mut *self.reports.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Pages ouvertes sur le flux.
    pub fn listeners(&self) -> usize {
        self.subs.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Alerte d'un événement du chat ; vrai si elle part.
    pub fn event(&self, e: &Event) -> bool {
        let Some((kind, values)) = values_of(e) else { return false };
        self.alert(kind, &values, &e.message)
    }

    /// Alerte d'une sorte, avec ses valeurs.
    pub fn alert(&self, kind: &str, values: &[(&str, String)], message: &str) -> bool {
        let s = self.settings.read().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(mut a) = alert_json(&s, kind, values, message) else { return false };
        a["type"] = json!("alerte");
        let Some(text) = spoken(&s, kind, values, message) else {
            self.send(&a);
            return true;
        };
        // La voix est faite à part ; l'alerte part avec elle.
        let (subs, voices) = (self.subs.clone(), self.voices.clone());
        let start = std::thread::Builder::new().name("voix".into()).spawn(move || {
            match obs_platform::tts::to_wav(&text, &s.voice.id, s.voice.rate) {
                Ok(wav) => {
                    let secs = obs_platform::tts::wav_seconds(&wav);
                    let mut v = voices.lock().unwrap_or_else(|e| e.into_inner());
                    let id = v.back().map_or(1, |(id, _)| id + 1);
                    v.push_back((id, wav));
                    while v.len() > VOICES_KEPT {
                        v.pop_front();
                    }
                    a["voix"] = json!(format!("/voix/{id}"));
                    a["voix_volume"] = json!(f32::from(s.voice.volume.min(100)) / 100.0);
                    a["voix_duree"] = json!(secs);
                }
                Err(e) => log::warn!("Voix des alertes : {e}"),
            }
            broadcast(&subs, &a);
        });
        start.is_ok()
    }

    /// Pause, reprise, alerte passée, file vidée, son coupé ou remis : pour
    /// les boîtes d'alertes ouvertes.
    pub fn alerts_command(&self, action: &str) {
        self.send(&json!({"type": "commande-alertes", "action": action}));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Réveille l'attente d'`accept`.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        self.subs.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn respond(s: &mut TcpStream, status: &str, kind: &str, body: &[u8]) {
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(body);
}

fn mime(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "gif" => "image/gif",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}

/// Une requête : la page, son flux, ses réglages, ses fichiers.
fn serve(
    stream: TcpStream,
    subs: &Subscribers,
    settings: &RwLock<Settings>,
    state: &State,
    reports: &Reports,
    voices: &Voices,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    if r.read_line(&mut line).is_err() {
        return;
    }
    let mut ws_key = None;
    let mut same_origin = false;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).map_or(true, |n| n == 0) || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "sec-websocket-key" => ws_key = Some(v.trim().to_owned()),
                // Posé par le navigateur, qu'une page ne peut pas falsifier.
                "sec-fetch-site" => same_origin = v.trim() == "same-origin",
                _ => {}
            }
        }
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let path = path.split('?').next().unwrap_or("");
    let mut s = r.into_inner();
    if method != "GET" {
        return respond(&mut s, "405 Method Not Allowed", "text/plain", b"");
    }
    match path {
        "/alertes" => respond(&mut s, "200 OK", "text/html; charset=utf-8", ALERTS_HTML.as_bytes()),
        "/reglages" => {
            let st = settings.read().unwrap_or_else(|e| e.into_inner()).clone();
            let v = json!({"font_size": st.font_size, "text_color": st.text_color, "accent": st.accent,
                           "widgets": st.widgets});
            respond(&mut s, "200 OK", "application/json", v.to_string().as_bytes());
        }
        "/etat" => {
            let v = Value::Object(state.read().unwrap_or_else(|e| e.into_inner()).clone());
            respond(&mut s, "200 OK", "application/json", v.to_string().as_bytes());
        }
        "/ws" => {
            let Some(key) = ws_key else {
                return respond(&mut s, "400 Bad Request", "text/plain", b"");
            };
            let _ = s.set_read_timeout(None);
            let head = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {}\r\n\r\n",
                tungstenite::handshake::derive_accept_key(key.as_bytes())
            );
            if s.write_all(head.as_bytes()).is_err() {
                return;
            }
            let mut ws = tungstenite::WebSocket::from_raw_socket(s, tungstenite::protocol::Role::Server, None);
            let (tx, rx): (SyncSender<String>, Receiver<String>) = sync_channel(64);
            subs.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
            loop {
                let out = match rx.recv_timeout(Duration::from_secs(15)) {
                    Ok(m) => tungstenite::Message::text(m),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => tungstenite::Message::Ping(Vec::new().into()),
                    Err(_) => return,
                };
                if ws.send(out).is_err() {
                    return;
                }
            }
        }
        "/flux" => {
            let _ = s.set_read_timeout(None);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\
                        Connection: keep-alive\r\n\r\n: ouvert\n\n";
            if s.write_all(head.as_bytes()).is_err() {
                return;
            }
            let (tx, rx): (SyncSender<String>, Receiver<String>) = sync_channel(64);
            subs.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
            loop {
                let out = match rx.recv_timeout(Duration::from_secs(15)) {
                    Ok(m) => format!("data: {m}\n\n"),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => ": ping\n\n".to_owned(),
                    Err(_) => return,
                };
                if s.write_all(out.as_bytes()).and_then(|_| s.flush()).is_err() {
                    return;
                }
            }
        }
        p if p.starts_with("/musique/") => {
            // Seule notre page peut parler : un site ouvert ailleurs sur la
            // machine ne peut pas passer les musiques.
            if !same_origin {
                return respond(&mut s, "403 Forbidden", "text/plain", b"");
            }
            let mut r = reports.lock().unwrap_or_else(|e| e.into_inner());
            if r.len() < 100 {
                r.push(p["/musique/".len()..].to_owned());
            }
            drop(r);
            respond(&mut s, "204 No Content", "text/plain", b"");
        }
        p if p.starts_with("/voix/") => {
            let id: u64 = p["/voix/".len()..].parse().unwrap_or(0);
            let wav = voices.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(i, _)| *i == id).cloned();
            match wav {
                Some((_, b)) => respond(&mut s, "200 OK", "audio/wav", &b),
                None => respond(&mut s, "404 Not Found", "text/plain", b""),
            }
        }
        p if p.starts_with("/fichier/sponsor/") => {
            let i = p["/fichier/sponsor/".len()..].split('?').next().unwrap_or_default();
            let i: usize = i.parse().unwrap_or(usize::MAX);
            let file = settings.read().unwrap_or_else(|e| e.into_inner()).widgets.sponsors.get(i).cloned();
            match file.and_then(|f| std::fs::read(&f).ok().map(|b| (f, b))) {
                Some((f, bytes)) => respond(&mut s, "200 OK", mime(&f), &bytes),
                None => respond(&mut s, "404 Not Found", "text/plain", b""),
            }
        }
        p if p.starts_with("/fichier/") => {
            let mut it = p["/fichier/".len()..].split('/');
            let (kind, what) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
            let file = {
                let st = settings.read().unwrap_or_else(|e| e.into_inner());
                st.kind(kind).map(|a| match what {
                    "image" => a.image.clone(),
                    "son" => a.sound.clone(),
                    _ => String::new(),
                })
            };
            match file.filter(|f| !f.is_empty()).and_then(|f| std::fs::read(&f).ok().map(|b| (f, b))) {
                Some((f, bytes)) => respond(&mut s, "200 OK", mime(&f), &bytes),
                None => respond(&mut s, "404 Not Found", "text/plain", b""),
            }
        }
        p => match p
            .strip_prefix('/')
            .and_then(|p| crate::overlay_widgets::html(p).or_else(|| crate::overlay_themes::html(p)))
        {
            Some(page) => respond(&mut s, "200 OK", "text/html; charset=utf-8", page.as_bytes()),
            None => respond(&mut s, "404 Not Found", "text/plain", b""),
        },
    }
}

/// La page de la boîte d'alertes : fond transparent, une alerte à la fois
/// (file d'attente), image au-dessus du texte, entrée et sortie animées,
/// son au volume choisi.
const ALERTS_HTML: &str = r#"<!DOCTYPE html>
<html lang="fr"><head><meta charset="utf-8"><title>Alertes</title>
<style>
html, body { margin: 0; height: 100%; background: transparent; overflow: hidden; }
#box { position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center;
  justify-content: center; text-align: center; opacity: 0; transform: translateY(40px) scale(0.96);
  transition: opacity 0.5s ease, transform 0.5s cubic-bezier(.2,.9,.3,1.2); }
#box.on { opacity: 1; transform: none; }
#img { max-width: 90%; max-height: 60%; object-fit: contain; }
#img[hidden] { display: none; }
#text { margin-top: 16px; padding: 0 24px; font-family: "Segoe UI", system-ui, sans-serif; font-weight: 800;
  line-height: 1.15; text-shadow: 0 2px 6px rgba(0,0,0,.85), 0 0 2px rgba(0,0,0,.9); }
#msg { margin-top: 10px; padding: 0 24px; font-family: "Segoe UI", system-ui, sans-serif; font-weight: 600;
  text-shadow: 0 2px 4px rgba(0,0,0,.85); }
</style></head>
<body><div id="box"><img id="img" hidden alt=""><div id="text"></div><div id="msg"></div></div>
<script>
const box = document.getElementById('box'), img = document.getElementById('img');
const text = document.getElementById('text'), msg = document.getElementById('msg');
const queue = []; let busy = false, pause = false, muet = false, sons = [], fin = null; let style = document.createElement('style');
document.head.appendChild(style);
function settings() {
  fetch('/reglages').then(r => r.json()).then(s => {
    style.textContent = '#text { font-size: ' + s.font_size + 'px; color: ' + s.text_color + '; } ' +
      '#text .hl { color: ' + s.accent + '; } #msg { font-size: ' + Math.round(s.font_size * 0.55) +
      'px; color: ' + s.text_color + '; }';
  }).catch(() => {});
}
function jouer(url, volume) {
  const s = new Audio(url); s.volume = volume; s.muted = muet; sons.push(s); s.play().catch(() => {});
  return s;
}
function fermer() {
  clearTimeout(fin); fin = null;
  sons.forEach(s => s.pause()); sons = [];
  box.classList.remove('on');
  setTimeout(() => { busy = false; next(); }, 600);
}
function commande(a) {
  if (a === 'pause') pause = true;
  if (a === 'reprise') { pause = false; next(); }
  if (a === 'passer' && busy && fin) fermer();
  if (a === 'vider') { queue.length = 0; if (busy && fin) fermer(); }
  if (a === 'muet' || a === 'son') { muet = a === 'muet'; sons.forEach(s => s.muted = muet); }
}
function next() {
  if (busy || pause || !queue.length) return;
  busy = true;
  const a = queue.shift();
  text.innerHTML = a.html;
  msg.innerHTML = a.message || '';
  if (a.image) { img.src = a.image + '?t=' + Date.now(); img.hidden = false; } else { img.hidden = true; }
  let duree = a.duration;
  if (a.sound) jouer(a.sound, a.volume);
  if (a.voix) {
    // La voix commence après le son, et l'alerte l'attend.
    const attente = a.sound ? 1.5 : 0.4;
    duree = Math.max(duree, attente + a.voix_duree + 0.8);
    setTimeout(() => { if (fin) jouer(a.voix, a.voix_volume); }, attente * 1000);
  }
  requestAnimationFrame(() => box.classList.add('on'));
  fin = setTimeout(fermer, duree * 1000);
}
function listen() {
  const ws = new WebSocket('ws://' + location.host + '/ws');
  ws.onopen = () => settings();
  ws.onmessage = e => {
    const a = JSON.parse(e.data);
    if (a.type === 'reglages') settings();
    if (a.type === 'alerte') { queue.push(a); next(); }
    if (a.type === 'commande-alertes') commande(a.action);
    if (a.type === 'etat' && a.cle === 'alertes') etat(a.valeur);
  };
  ws.onclose = () => setTimeout(listen, 2000);
}
function etat(v) {
  if (!v) return;
  commande(v.muet ? 'muet' : 'son');
  commande(v.pause ? 'pause' : 'reprise');
}
settings();
fetch('/etat').then(r => r.json()).then(v => etat(v.alertes)).catch(() => {});
listen();
</script></body></html>"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn get(port: u16, path: &str) -> (String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).unwrap();
        let at = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        (String::from_utf8_lossy(&buf[..at]).into_owned(), buf[at + 4..].to_vec())
    }

    #[test]
    fn messages_echappes() {
        let v = [("nom", "<b>Léa</b>".to_owned()), ("mois", "3".to_owned())];
        assert_eq!(
            render("{nom} : {mois} mois & {inconnu}", &v),
            "<span class=\"hl\">&lt;b&gt;Léa&lt;/b&gt;</span> : <span class=\"hl\">3</span> mois &amp; {inconnu}"
        );
        let e = Event {
            platform: obs_chat::Platform::Twitch,
            channel: "c".into(),
            user: "Zed".into(),
            kind: EventKind::Bits { amount: 50 },
            message: "salut <3".into(),
            time: std::time::SystemTime::now(),
        };
        let (kind, values) = values_of(&e).unwrap();
        let mut s = Settings::default();
        let a = alert_json(&s, kind, &values, &e.message).unwrap();
        assert_eq!(a["html"], "<span class=\"hl\">Zed</span> envoie <span class=\"hl\">50</span> bits !");
        assert_eq!(a["message"], "salut &lt;3");
        assert!(a["image"].is_null());
        s.min_bits = 100;
        assert!(alert_json(&s, kind, &values, "").is_none(), "sous le minimum");
        // Un cadeau sous le minimum de pièces n'a pas d'alerte, un don si.
        let present = |coins| {
            let k = EventKind::Present { name: "Rose".into(), count: 1, coins };
            let (kind, v) = values_of(&Event { kind: k, ..e.clone() }).unwrap();
            alert_json(&Settings::default(), kind, &v, "")
        };
        assert!(present(9).is_none());
        assert!(present(10).unwrap()["html"].as_str().unwrap().contains("Rose"));
        let (kind2, v) = values_of(&Event { kind: EventKind::Tip { amount: "5 €".into() }, ..e.clone() }).unwrap();
        assert!(alert_json(&s, kind2, &v, "").unwrap()["html"].as_str().unwrap().contains("5 €"));
        for (k, _) in KINDS {
            assert!(Settings::default().kind(k).is_some_and(|a| !a.message.is_empty()), "{k}");
            assert!(alert_json(&Settings::default(), k, &sample(k), "").is_some(), "{k}");
        }
        s.bits.enabled = false;
        s.min_bits = 1;
        assert!(alert_json(&s, kind, &values, "").is_none(), "coupée");
    }

    #[test]
    fn voix_des_alertes() {
        let mut s = Settings::default();
        let v = [("nom", "Léa".to_owned()), ("montant", "5,00 €".to_owned())];
        assert!(spoken(&s, "tip", &v, "salut").is_none(), "coupée");
        s.voice.enabled = true;
        let text = spoken(&s, "tip", &v, "Salut https://x.y www.z   looooool").unwrap();
        assert_eq!(text, "Léa donne 5,00 € ! Salut loool");
        assert!(spoken(&s, "follow", &v, "").is_none());
        s.voice.min_cents = 501;
        assert!(spoken(&s, "tip", &v, "salut").is_none(), "don trop petit");
        s.voice.min_cents = 500;
        s.voice.message_only = true;
        assert_eq!(spoken(&s, "tip", &v, "Salut").as_deref(), Some("Salut"));
        assert!(spoken(&s, "tip", &v, " ... ").is_none(), "rien à lire");
        if obs_platform::tts::voices().is_empty() {
            eprintln!("aucune voix : fin du test");
            return;
        }
        // L'alerte part avec l'adresse de sa voix, que le serveur donne.
        let srv = Server::start(0, s).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        write!(c, "GET /flux HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        while srv.listeners() == 0 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(srv.alert("tip", &v, "Merci pour le direct"));
        let mut lines = BufReader::new(c).lines();
        let line = lines.find(|l| l.as_ref().unwrap().contains("alerte")).unwrap().unwrap();
        assert!(line.contains("\"voix\":\"/voix/1\""), "{line}");
        let (head, wav) = get(srv.port, "/voix/1");
        assert!(head.contains("200 OK") && head.contains("audio/wav"));
        assert!(wav.starts_with(b"RIFF") && wav.len() > 10_000);
        assert!(get(srv.port, "/voix/9").0.contains("404"));
    }

    /// Le serveur : la page, ses réglages, un fichier choisi (et rien
    /// d'autre), puis le flux qui reçoit l'alerte.
    #[test]
    fn serveur_et_flux() {
        let dir = std::env::temp_dir().join("obs-rs-overlay");
        std::fs::create_dir_all(&dir).unwrap();
        let gif = dir.join("alerte.gif");
        std::fs::write(&gif, b"GIF89a-essai").unwrap();
        let mut st = Settings::default();
        st.sub.image = gif.to_string_lossy().into_owned();
        let srv = Server::start(0, st).unwrap();
        let (head, body) = get(srv.port, "/alertes");
        assert!(head.starts_with("HTTP/1.1 200") && head.contains("text/html"));
        assert!(String::from_utf8_lossy(&body).contains("new WebSocket("));
        let (_, body) = get(srv.port, "/reglages");
        assert!(String::from_utf8_lossy(&body).contains("\"font_size\":42"));
        let (head, body) = get(srv.port, "/fichier/sub/image");
        assert!(head.contains("image/gif"), "{head}");
        assert_eq!(body, b"GIF89a-essai");
        assert!(get(srv.port, "/fichier/sub/son").0.starts_with("HTTP/1.1 404"), "son non choisi");
        assert!(get(srv.port, "/fichier/../alertes.json").0.starts_with("HTTP/1.1 404"));
        assert!(get(srv.port, "/C:/Windows/win.ini").0.starts_with("HTTP/1.1 404"));
        // Le flux.
        let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        write!(s, "GET /flux HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut r = BufReader::new(s);
        let mut line = String::new();
        while !line.starts_with(": ouvert") {
            line.clear();
            r.read_line(&mut line).unwrap();
        }
        let t0 = std::time::Instant::now();
        while srv.listeners() == 0 {
            assert!(t0.elapsed().as_secs() < 5);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(srv.alert("sub", &sample("sub"), ""));
        line.clear();
        while !line.starts_with("data: ") {
            line.clear();
            r.read_line(&mut line).unwrap();
        }
        let v: Value = serde_json::from_str(line["data: ".len()..].trim()).unwrap();
        assert_eq!(v["type"], "alerte");
        assert_eq!(v["image"], "/fichier/sub/image");
        assert_eq!(v["html"], "<span class=\"hl\">Spectateur</span> vient de s&#39;abonner !");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn websocket_des_pages() {
        let srv = Server::start(0, Settings::default()).unwrap();
        let mut pages = Vec::new();
        // Plus de 6 pages à la fois (la limite de Chromium pour les flux).
        for _ in 0..8 {
            let s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
            let (ws, resp) = tungstenite::client(format!("ws://127.0.0.1:{}/ws", srv.port), s).unwrap();
            assert_eq!(resp.status(), 101);
            pages.push(ws);
        }
        let t0 = std::time::Instant::now();
        while srv.listeners() < 8 {
            assert!(t0.elapsed().as_secs() < 5);
            std::thread::sleep(Duration::from_millis(10));
        }
        srv.publish("compte", json!(3));
        for ws in &mut pages {
            let m = ws.read().unwrap();
            let v: Value = serde_json::from_str(m.to_text().unwrap()).unwrap();
            assert_eq!(v, json!({"type": "etat", "cle": "compte", "valeur": 3}));
        }
        let (_, body) = get(srv.port, "/etat");
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"compte": 3}));
        let (head, body) = get(srv.port, "/roue");
        assert!(head.starts_with("HTTP/1.1 200") && String::from_utf8_lossy(&body).contains("<canvas"));
        assert!(get(srv.port, "/ws").0.starts_with("HTTP/1.1 400"), "sans poignée de main");
    }
}
