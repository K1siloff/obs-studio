//! Télécommande : une page pour le téléphone, servie par le logiciel sur le
//! réseau de la maison. Elle change de scène, coupe un son, montre ou cache
//! une source, lance le direct et l'enregistrement, pose un repère et tient
//! la boîte d'alertes.
//!
//! Coupée par défaut. Chaque demande porte une clé au hasard, donnée par le
//! QR code dans la partie de l'adresse que le navigateur n'envoie jamais
//! (`#clé`) ; une nouvelle clé déconnecte tous les téléphones. Les actions
//! sont une liste fermée, faites par les requêtes d'obs-websocket.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Corps d'une demande, au plus.
const MAX_BODY: usize = 4096;
/// Un téléphone qui n'a rien demandé depuis est parti.
const GONE: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub port: u16,
    pub key: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: false, port: 4461, key: String::new() }
    }
}

/// Clé de 128 bits, en hexadécimal.
fn new_key() -> Option<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Comparaison en temps constant.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// Ce que le serveur et l'application se partagent.
#[derive(Default)]
struct Shared {
    key: String,
    /// État du logiciel, déjà en JSON.
    state: String,
    commands: VecDeque<Value>,
    /// Dernière demande de chaque téléphone.
    seen: Vec<(std::net::IpAddr, Instant)>,
}

/// Le serveur ; s'arrête quand il disparaît.
pub struct Server {
    pub port: u16,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

fn lock(m: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Server {
    /// `host` : `0.0.0.0` pour le réseau, `127.0.0.1` dans les essais.
    pub fn start(host: &str, port: u16, key: &str, wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let l = TcpListener::bind((host, port)).map_err(|e| format!("port {port} indisponible : {e}"))?;
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let shared = Arc::new(Mutex::new(Shared { key: key.to_owned(), state: "{}".into(), ..Default::default() }));
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, stop2, wake) = (shared.clone(), stop.clone(), Arc::new(wake));
        std::thread::Builder::new()
            .name("remote".into())
            .spawn(move || {
                for c in l.incoming() {
                    if stop2.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(c) = c else { continue };
                    let (s3, wake) = (s2.clone(), wake.clone());
                    let _ = std::thread::Builder::new().name("remote-page".into()).spawn(move || serve(c, &s3, &*wake));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { port, shared, stop })
    }

    fn set_key(&self, key: &str) {
        let mut s = lock(&self.shared);
        s.key = key.to_owned();
        s.seen.clear();
    }

    /// Téléphones connectés.
    pub fn phones(&self) -> usize {
        let mut s = lock(&self.shared);
        s.seen.retain(|(_, t)| t.elapsed() < GONE);
        s.seen.len()
    }

    fn set_state(&self, v: &Value) {
        lock(&self.shared).state = v.to_string();
    }

    fn take(&self) -> Vec<Value> {
        lock(&self.shared).commands.drain(..).collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Réveille le fil qui attend une connexion.
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(200));
    }
}

fn respond(s: &mut TcpStream, status: &str, kind: &str, body: &[u8]) {
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; \
         connect-src 'self'\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(body);
}

fn serve(stream: TcpStream, shared: &Mutex<Shared>, wake: &(dyn Fn() + Send + Sync)) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let peer = stream.peer_addr().ok().map(|a| a.ip());
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    // En-têtes bornés : jamais plus de 16 Ko.
    let mut head = r.by_ref().take(16 * 1024);
    if head.read_line(&mut line).is_err() {
        return;
    }
    let (mut key, mut len) = (String::new(), 0usize);
    loop {
        let mut h = String::new();
        if head.read_line(&mut h).map_or(true, |n| n == 0) || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "x-cle" => key = v.trim().to_owned(),
                "content-length" => len = v.trim().parse().unwrap_or(usize::MAX),
                _ => {}
            }
        }
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let path = path.split('?').next().unwrap_or("");
    let body = if method == "POST" && len <= MAX_BODY {
        let mut b = vec![0; len];
        r.read_exact(&mut b).ok().map(|()| b)
    } else {
        None
    };
    let mut s = r.into_inner();
    if (method, path) == ("GET", "/") {
        return respond(&mut s, "200 OK", "text/html; charset=utf-8", PAGE.as_bytes());
    }
    {
        let mut sh = lock(shared);
        if sh.key.is_empty() || !same(&key, &sh.key) {
            drop(sh);
            return respond(&mut s, "403 Forbidden", "text/plain", b"");
        }
        if let Some(ip) = peer {
            sh.seen.retain(|(p, t)| *p != ip && t.elapsed() < GONE);
            sh.seen.push((ip, Instant::now()));
        }
    }
    match (method, path) {
        ("GET", "/etat") => {
            let state = lock(shared).state.clone();
            respond(&mut s, "200 OK", "application/json", state.as_bytes());
        }
        ("POST", "/faire") => {
            let v = body.and_then(|b| serde_json::from_slice::<Value>(&b).ok());
            match v {
                Some(v) if lock(shared).commands.len() < 64 => {
                    lock(shared).commands.push_back(v);
                    wake();
                    respond(&mut s, "204 No Content", "text/plain", b"");
                }
                _ => respond(&mut s, "400 Bad Request", "text/plain", b""),
            }
        }
        _ => respond(&mut s, "404 Not Found", "text/plain", b""),
    }
}

/// La télécommande dans l'application.
pub struct Remote {
    pub open: bool,
    pub settings: Settings,
    saved: Settings,
    persist: bool,
    pub server: Option<Server>,
    error: Option<String>,
    /// Le QR code est affiché (il contient la clé : jamais par défaut).
    show: bool,
    state_at: Option<Instant>,
}

fn file() -> Option<PathBuf> {
    Some(crate::journal::data_dir()?.join("telecommande.json"))
}

impl Remote {
    pub fn new(persist: bool) -> Self {
        let settings: Settings = file()
            .filter(|_| persist)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            open: false,
            saved: settings.clone(),
            settings,
            persist,
            server: None,
            error: None,
            show: false,
            state_at: None,
        }
    }

    fn commit(&mut self) {
        if !self.persist || self.settings == self.saved {
            return;
        }
        self.saved = self.settings.clone();
        let (Some(p), Ok(text)) = (file(), serde_json::to_string_pretty(&self.settings)) else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(p, text) {
            log::warn!("telecommande.json non écrit : {e}");
        }
    }

    /// Adresse du téléphone, clé comprise.
    fn url(&self, port: u16) -> String {
        format!("http://{}:{port}/#{}", crate::ws_server::local_address(), self.settings.key)
    }
}

impl App {
    /// À chaque image : serveur lancé ou arrêté, demandes des téléphones,
    /// état du logiciel pour eux.
    pub(crate) fn remote_tick(&mut self, ctx: &egui::Context) {
        let r = &mut self.remote;
        if !r.settings.enabled {
            (r.server, r.error) = (None, None);
        } else if r.server.is_none() && r.error.is_none() {
            if r.settings.key.is_empty() {
                r.settings.key = new_key().unwrap_or_default();
            }
            let ctx = ctx.clone();
            // Dans les essais, jamais sur le réseau.
            let host = if r.persist { "0.0.0.0" } else { "127.0.0.1" };
            let port = if r.persist { r.settings.port } else { 0 };
            match Server::start(host, port, &r.settings.key, move || ctx.request_repaint()) {
                Ok(s) => {
                    log::info!("Remote control listening on port {}", s.port);
                    r.server = Some(s);
                }
                Err(e) => r.error = Some(e),
            }
        }
        r.commit();
        let Some(s) = &r.server else { return };
        let todo = s.take();
        for v in &todo {
            self.remote_do(v);
        }
        let Some(s) = &self.remote.server else { return };
        let due = !todo.is_empty() || self.remote.state_at.is_none_or(|t| t.elapsed() > Duration::from_millis(250));
        if due && s.phones() > 0 {
            let state = self.remote_state();
            if let Some(s) = &self.remote.server {
                s.set_state(&state);
            }
            self.remote.state_at = Some(Instant::now());
        }
    }

    fn remote_get(&mut self, kind: &str, data: Value) -> Value {
        self.ws_call(kind, data).data.unwrap_or(Value::Null)
    }

    /// Ce que le téléphone affiche.
    fn remote_state(&mut self) -> Value {
        let scenes = self.remote_get("GetSceneList", json!({}));
        let current = scenes["currentProgramSceneName"].as_str().unwrap_or_default().to_owned();
        // obs-websocket donne les scènes du bas vers le haut.
        let list: Vec<Value> = scenes["scenes"]
            .as_array()
            .map(|l| l.iter().rev().map(|s| s["sceneName"].clone()).collect())
            .unwrap_or_default();
        let items = self.remote_get("GetSceneItemList", json!({"sceneName": current}));
        let sources: Vec<Value> = items["sceneItems"]
            .as_array()
            .map(|l| {
                l.iter()
                    .rev()
                    .map(|i| json!({"id": i["sceneItemId"], "name": i["sourceName"], "on": i["sceneItemEnabled"]}))
                    .collect()
            })
            .unwrap_or_default();
        let names: Vec<String> = self.strips.iter().map(|s| s.name.clone()).collect();
        let audio: Vec<Value> = names
            .into_iter()
            .map(|n| {
                let muted = self.remote_get("GetInputMute", json!({"inputName": n}))["inputMuted"].clone();
                let db = self.remote_get("GetInputVolume", json!({"inputName": n}))["inputVolumeDb"].clone();
                json!({"name": n, "muted": muted, "db": db})
            })
            .collect();
        let stream = self.remote_get("GetStreamStatus", json!({}));
        let record = self.remote_get("GetRecordStatus", json!({}));
        let replay = self.remote_get("GetReplayBufferStatus", json!({}));
        let seconds = |v: &Value| v["outputDuration"].as_f64().unwrap_or(0.0) / 1000.0;
        let events: Vec<Value> = self
            .chat
            .events()
            .rev()
            .take(6)
            .map(|e| json!({"user": e.user, "text": crate::chat::describe(&e.kind)}))
            .collect();
        json!({
            "scenes": list, "scene": current, "studio": self.studio, "sources": sources, "audio": audio,
            "stream": {"on": stream["outputActive"], "s": seconds(&stream), "lost": stream["outputSkippedFrames"],
                       "total": stream["outputTotalFrames"], "kbps": self.stream_ui.kbps},
            "record": {"on": record["outputActive"], "pause": record["outputPaused"], "s": seconds(&record)},
            "replay": replay["outputActive"], "viewers": self.chat.viewers(), "events": events,
            "alerts": {"on": self.chat.alerts.on, "pause": self.chat.alerts.paused, "muet": self.chat.alerts.muted},
        })
    }

    /// Une demande du téléphone. Ce qui n'est pas ici est ignoré.
    fn remote_do(&mut self, v: &Value) {
        use crate::chat::AlertAsk;
        let name = v["v"].as_str().unwrap_or_default();
        let (kind, data) = match v["a"].as_str().unwrap_or_default() {
            "scene" if self.studio => ("SetCurrentPreviewScene", json!({"sceneName": name})),
            "scene" => ("SetCurrentProgramScene", json!({"sceneName": name})),
            "transition" if self.studio => ("TriggerStudioModeTransition", json!({})),
            "mute" => ("ToggleInputMute", json!({"inputName": name})),
            "volume" => {
                let Some(db) = v["n"].as_f64().filter(|d| d.is_finite()) else { return };
                ("SetInputVolume", json!({"inputName": name, "inputVolumeDb": db.clamp(-100.0, 0.0)}))
            }
            "source" => {
                let scene = self.remote_get("GetCurrentProgramScene", json!({}))["sceneName"].clone();
                let data = json!({"sceneName": scene, "sceneItemId": v["id"], "sceneItemEnabled": v["on"]});
                ("SetSceneItemEnabled", data)
            }
            "stream" => ("ToggleStream", json!({})),
            "record" => ("ToggleRecord", json!({})),
            "pause" => ("ToggleRecordPause", json!({})),
            "replay" => ("ToggleReplayBuffer", json!({})),
            "replay-save" => ("SaveReplayBuffer", json!({})),
            "marker" => {
                self.add_marker(None);
                return;
            }
            "alert-pause" => {
                self.chat.alert_ask = Some(AlertAsk::Pause);
                return;
            }
            "alert-skip" => {
                self.chat.alert_ask = Some(AlertAsk::Skip);
                return;
            }
            "alert-mute" => {
                self.chat.alert_ask = Some(AlertAsk::Mute);
                return;
            }
            _ => return,
        };
        let r = self.ws_call(kind, data);
        if r.code != crate::ws_server::status::SUCCESS {
            log::info!("Remote control: {kind} refused ({})", r.code);
        }
    }

    /// La fenêtre « Télécommande ».
    pub(crate) fn remote_window(&mut self, ctx: &egui::Context) {
        if !self.remote.open {
            self.remote.show = false;
            return;
        }
        let mut open = true;
        let mut renew = false;
        let r = &mut self.remote;
        crate::fenetre::Window::new("Télécommande").open(&mut open).resizable(false).default_width(420.0).show(
            ctx,
            |ui| {
                ui.set_width(420.0);
                ui.label(
                    "Pilotez le direct depuis votre téléphone : scènes, sons, sources, enregistrement et alertes.",
                );
                ui.add_space(6.0);
                if ui.checkbox(&mut r.settings.enabled, "Activer la télécommande").changed() {
                    r.error = None;
                    r.show = false;
                }
                ui.horizontal(|ui| {
                    ui.label("Port");
                    let p = ui.add(egui::DragValue::new(&mut r.settings.port).range(1024..=65535));
                    p.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Port de la télécommande")
                    });
                    if p.changed() {
                        (r.server, r.error) = (None, None);
                    }
                });
                if let Some(e) = &r.error {
                    ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(WARNING()));
                }
                let Some(s) = &r.server else { return };
                let (port, phones) = (s.port, s.phones());
                ui.add_space(8.0);
                let state = match phones {
                    0 => "aucun téléphone connecté".to_owned(),
                    1 => "1 téléphone connecté".to_owned(),
                    n => format!("{n} téléphones connectés"),
                };
                let color = if phones > 0 { METER_GREEN() } else { ICON() };
                ui.label(RichText::new(format!("{}  {state}", icon::DEVICE_MOBILE)).color(color));
                ui.add_space(8.0);
                if r.show {
                    let url = r.url(port);
                    crate::ws_dialog::draw_qr(ui, &url);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(format!("{}  Copier l'adresse", icon::COPY)).clicked() {
                            ui.ctx().copy_text(url);
                        }
                        if ui.button("Cacher le code").clicked() {
                            r.show = false;
                        }
                        if ui.button("Nouvelle clé").on_hover_text("Déconnecte tous les téléphones").clicked() {
                            renew = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Scannez ce code avec l'appareil photo du téléphone, connecté au même Wi-Fi. Si Windows le \
                             demande, autorisez l'accès au réseau privé. Ne le montrez pas en direct : il donne la \
                             main sur le logiciel.",
                        )
                        .small()
                        .color(ICON()),
                    );
                } else if ui.button(format!("{}  Montrer le code à scanner", icon::QR_CODE)).clicked() {
                    r.show = true;
                }
            },
        );
        r.open = open;
        if renew && let Some(k) = new_key() {
            r.settings.key = k;
            if let Some(s) = &r.server {
                s.set_key(&r.settings.key);
            }
        }
        r.commit();
    }
}

/// La page du téléphone.
const PAGE: &str = include_str!("telecommande.html");

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(port: u16, method: &str, path: &str, key: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: x\r\nX-Cle: {key}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut t = String::new();
        s.read_to_string(&mut t).unwrap();
        let code = t.split_whitespace().nth(1).unwrap().parse().unwrap();
        (code, t.split_once("\r\n\r\n").unwrap().1.to_owned())
    }

    #[test]
    fn cle_exigee() {
        let key = new_key().unwrap();
        assert_eq!(key.len(), 32);
        let s = Server::start("127.0.0.1", 0, &key, || {}).unwrap();
        s.set_state(&json!({"scene": "A"}));
        // La page ne dit rien ; l'état et les actions demandent la clé.
        let (code, page) = ask(s.port, "GET", "/", "", "");
        assert!(code == 200 && !page.contains(&key));
        for k in ["", "0", &key[1..]] {
            assert_eq!(ask(s.port, "GET", "/etat", k, "").0, 403);
            assert_eq!(ask(s.port, "POST", "/faire", k, "{}").0, 403);
        }
        assert_eq!(s.phones(), 0);
        assert_eq!(ask(s.port, "GET", "/etat", &key, ""), (200, r#"{"scene":"A"}"#.into()));
        assert_eq!(s.phones(), 1);
        assert_eq!(ask(s.port, "POST", "/faire", &key, r#"{"a":"scene","v":"B"}"#).0, 204);
        assert_eq!(ask(s.port, "POST", "/faire", &key, "pas du json").0, 400);
        assert_eq!(ask(s.port, "GET", "/../x", &key, "").0, 404);
        assert_eq!(s.take(), [json!({"a": "scene", "v": "B"})]);
        // Nouvelle clé : l'ancienne ne marche plus.
        s.set_key(&new_key().unwrap());
        assert_eq!(ask(s.port, "GET", "/etat", &key, "").0, 403);
        let port = s.port;
        drop(s);
        std::thread::sleep(Duration::from_millis(50));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "port rendu");
    }
}
