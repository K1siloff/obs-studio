//! Compte du site : le logiciel se connecte au site de l'éditeur (sur le
//! modèle de StreamElements), qui garde les comptes Twitch, YouTube, Kick
//! et TikTok liés. Le contrat attendu du site est décrit dans
//! `rust/docs/compte-site.md`.
//!
//! Connexion par le navigateur (OAuth 2 avec PKCE, RFC 7636 et 8252) : le
//! logiciel ouvre la page du site, la personne s'y connecte, le site la
//! renvoie vers le logiciel, qui écoute sur cette machine le temps de la
//! connexion. Sans navigateur ici (autre appareil), un code suffit
//! (RFC 8628). Rien n'est demandé dans le logiciel (ni mot de passe ni
//! clé). Les jetons sont rangés dans
//! `%APPDATA%\obs-rs-studio\compte.json`, chiffrés pour la session Windows
//! (DPAPI) ; l'adresse du site y est en clair.

use crate::theme::*;
use base64::Engine as _;
use eframe::egui::{self, FontId, RichText};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Identifiant du logiciel auprès du site (client public, sans secret).
pub const CLIENT_ID: &str = "obs-rs-studio";
/// Droits demandés au site.
pub const SCOPE: &str = "profile platforms chat events stream";
/// Adresse du site, donnée à la compilation (`OBS_RS_SITE`) ; sans elle, la
/// personne la saisit.
pub const DEFAULT_SITE: &str = match option_env!("OBS_RS_SITE") {
    Some(s) => s,
    None => "",
};
/// Temps laissé pour se connecter dans le navigateur.
const BROWSER_WAIT: Duration = Duration::from_secs(600);

/// Ce que `compte.json` garde.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    site: String,
    /// Jetons chiffrés (DPAPI), en base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tokens: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Tokens {
    access: String,
    #[serde(default)]
    refresh: Option<String>,
    /// Fin de validité du jeton d'accès (secondes Unix), 0 si inconnue.
    #[serde(default)]
    expires_at: u64,
}

/// Une plateforme liée au compte sur le site.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Linked {
    pub platform: String,
    #[serde(default)]
    pub login: String,
    #[serde(default)]
    pub display_name: String,
}

/// Le compte connecté (`GET /api/v1/me`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub platforms: Vec<Linked>,
}

/// Où en est la connexion.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    SignedOut,
    /// Demande du code au site.
    Starting,
    /// Page du site ouverte dans le navigateur.
    Browser {
        url: String,
    },
    /// Code à entrer sur la page du site.
    Code {
        user_code: String,
        uri: String,
        uri_complete: Option<String>,
        until: Instant,
    },
    /// Jetons reçus ou repris : lecture du profil.
    Loading,
    SignedIn(Profile),
    Error(String),
}

enum Msg {
    Browser(String),
    Code {
        user_code: String,
        uri: String,
        uri_complete: Option<String>,
        expires_in: u64,
    },
    Tokens(Tokens),
    Profile(Profile),
    /// Les jetons ne valent plus rien : déconnexion locale.
    Revoked(String),
    Error(String),
}

pub struct Account {
    /// Adresse du site (sans `/` final).
    pub site: String,
    /// Champ de l'adresse en cours de saisie.
    pub site_edit: String,
    pub state: State,
    tokens: Option<Tokens>,
    rx: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    /// Connexion par le navigateur : la fenêtre revient devant à la fin.
    from_browser: bool,
    /// `compte.json` ; `None` : rien n'est écrit (essais, captures).
    path: Option<PathBuf>,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Adresse du site acceptée : `https://…`, ou `http://` vers cette machine
/// (essais). Rendue sans `/` final.
pub fn validate_site(input: &str) -> Result<String, &'static str> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        return Err("adresse vide");
    }
    let rest = if let Some(r) = s.strip_prefix("https://") {
        r
    } else if let Some(r) = s.strip_prefix("http://") {
        let host = match r.strip_prefix('[') {
            Some(v6) => v6.split(']').next().unwrap_or(""),
            None => r.split(['/', ':']).next().unwrap_or(""),
        };
        if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
            return Err("le site doit être en https:// (http:// seulement vers cette machine)");
        }
        r
    } else {
        return Err("l'adresse commence par https://");
    };
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return Err("adresse invalide");
    }
    Ok(s.to_owned())
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("obs-rs-studio/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Réponse JSON d'un appel : statut et corps.
fn json(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(u16, serde_json::Value), String> {
    let mut r = r.map_err(|e| format!("site injoignable : {e}"))?;
    let status = r.status().as_u16();
    let body = r.body_mut().read_to_string().map_err(|e| format!("réponse illisible : {e}"))?;
    let v = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    Ok((status, v))
}

fn tokens_from(v: &serde_json::Value) -> Option<Tokens> {
    let access = v["access_token"].as_str()?.to_owned();
    let expires_at = v["expires_in"].as_u64().map_or(0, |s| now_secs() + s);
    Some(Tokens { access, refresh: v["refresh_token"].as_str().map(str::to_owned), expires_at })
}

/// Message d'erreur OAuth du site (`error_description`, sinon `error`).
fn oauth_error(v: &serde_json::Value, status: u16) -> String {
    let e = v["error"].as_str().unwrap_or("");
    let d = v["error_description"].as_str().unwrap_or("");
    match (e, d) {
        ("", "") => format!("réponse {status} du site"),
        (e, "") => format!("refus du site : {e}"),
        (_, d) => format!("refus du site : {d}"),
    }
}

/// `POST /oauth/token` avec `refresh_token`. `Err(None)` : jeton refusé.
fn refresh(a: &ureq::Agent, site: &str, t: &Tokens) -> Result<Tokens, Option<String>> {
    let Some(rt) = t.refresh.as_deref() else { return Err(None) };
    let (status, v) = json(a.post(format!("{site}/oauth/token")).send_form([
        ("grant_type", "refresh_token"),
        ("refresh_token", rt),
        ("client_id", CLIENT_ID),
    ]))
    .map_err(Some)?;
    if status == 200
        && let Some(mut n) = tokens_from(&v)
    {
        // Le site peut garder le même jeton de rafraîchissement.
        if n.refresh.is_none() {
            n.refresh = t.refresh.clone();
        }
        return Ok(n);
    }
    if v["error"] == "invalid_grant" || status == 401 {
        return Err(None);
    }
    Err(Some(oauth_error(&v, status)))
}

/// `GET /api/v1/me`.
fn me(a: &ureq::Agent, site: &str, t: &Tokens) -> Result<Option<Profile>, String> {
    let (status, v) =
        json(a.get(format!("{site}/api/v1/me")).header("Authorization", &format!("Bearer {}", t.access)).call())?;
    match status {
        200 => serde_json::from_value(v).map(Some).map_err(|e| format!("profil illisible : {e}")),
        401 => Ok(None),
        s => Err(format!("réponse {s} du site pour le profil")),
    }
}

/// Profil avec des jetons valides : rafraîchis s'ils ont expiré ou sont
/// refusés une fois.
fn load_profile(a: &ureq::Agent, site: &str, mut t: Tokens, tx: &Sender<Msg>) {
    let send = |m| {
        let _ = tx.send(m);
    };
    if t.expires_at != 0 && t.expires_at <= now_secs() + 30 {
        match refresh(a, site, &t) {
            Ok(n) => {
                t = n;
                send(Msg::Tokens(t.clone()));
            }
            Err(None) => return send(Msg::Revoked("la connexion au site a expiré".into())),
            Err(Some(e)) => return send(Msg::Error(e)),
        }
    }
    match me(a, site, &t) {
        Ok(Some(p)) => send(Msg::Profile(p)),
        Ok(None) => match refresh(a, site, &t) {
            Ok(n) => {
                send(Msg::Tokens(n.clone()));
                match me(a, site, &n) {
                    Ok(Some(p)) => send(Msg::Profile(p)),
                    Ok(None) => send(Msg::Revoked("le site refuse la connexion".into())),
                    Err(e) => send(Msg::Error(e)),
                }
            }
            Err(None) => send(Msg::Revoked("le site refuse la connexion".into())),
            Err(Some(e)) => send(Msg::Error(e)),
        },
        Err(e) => send(Msg::Error(e)),
    }
}

/// Une catégorie d'une plateforme (jeu de Twitch, catégorie de Kick…).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
}

/// Infos du direct d'une chaîne liée (`GET /api/v1/channels`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Channel {
    pub platform: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub category: Option<Category>,
}

/// Accès à l'API du site depuis un fil à part : jetons rafraîchis au
/// besoin (une fois sur un 401), rendus au compte par [`Account::adopt`].
#[derive(Clone)]
pub struct Api {
    site: String,
    tokens: Tokens,
    refreshed: bool,
}

/// Corps d'une demande à l'API.
pub enum Body<'a> {
    None,
    Form(&'a [(&'a str, String)]),
    /// Type et contenu d'un fichier.
    Bytes(&'a str, &'a [u8]),
}

impl Api {
    /// Demande authentifiée quelconque : statut et corps JSON.
    pub fn request(&mut self, method: &str, path: &str, body: &Body) -> Result<(u16, serde_json::Value), String> {
        self.call(|a, site, auth| {
            let url = format!("{site}{path}");
            if method == "GET" {
                return a.get(url).header("Authorization", auth).call();
            }
            let r = a.post(url).header("Authorization", auth);
            match body {
                Body::None => r.send_empty(),
                Body::Form(f) => r.send_form(f.iter().map(|(k, v)| (*k, v.as_str()))),
                Body::Bytes(mime, b) => r.header("Content-Type", *mime).send(*b),
            }
        })
    }

    /// Jeton d'accès, pour une connexion que le logiciel garde ouverte ;
    /// `renew` : le précédent est refusé.
    pub fn bearer(&mut self, renew: bool) -> Result<String, String> {
        if renew || (self.tokens.expires_at != 0 && self.tokens.expires_at <= now_secs() + 30) {
            self.renew(&agent())?;
        }
        Ok(self.tokens.access.clone())
    }

    fn renew(&mut self, a: &ureq::Agent) -> Result<(), String> {
        match refresh(a, &self.site, &self.tokens) {
            Ok(n) => {
                self.tokens = n;
                self.refreshed = true;
                Ok(())
            }
            Err(None) => Err("la connexion au site a expiré : reconnectez le compte".into()),
            Err(Some(e)) => Err(e),
        }
    }

    /// Appel authentifié : statut et corps JSON.
    fn call(
        &mut self,
        req: impl Fn(&ureq::Agent, &str, &str) -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<(u16, serde_json::Value), String> {
        let a = agent();
        if self.tokens.expires_at != 0 && self.tokens.expires_at <= now_secs() + 30 {
            self.renew(&a)?;
        }
        let bearer = |t: &Tokens| format!("Bearer {}", t.access);
        let r = json(req(&a, &self.site, &bearer(&self.tokens)))?;
        if r.0 != 401 {
            return Ok(r);
        }
        self.renew(&a)?;
        json(req(&a, &self.site, &bearer(&self.tokens)))
    }

    pub fn failed(v: &serde_json::Value, status: u16) -> String {
        oauth_error(v, status).replacen("refus du site : ", "", 1)
    }

    /// `GET /api/v1/channels` : titre et catégorie de chaque chaîne liée.
    pub fn channels(&mut self) -> Result<Vec<Channel>, String> {
        let (status, v) =
            self.call(|a, site, auth| a.get(format!("{site}/api/v1/channels")).header("Authorization", auth).call())?;
        if status != 200 {
            return Err(Self::failed(&v, status));
        }
        serde_json::from_value(v["channels"].clone()).map_err(|e| format!("réponse illisible : {e}"))
    }

    /// `GET /api/v1/categories?platform=…&query=…`.
    pub fn categories(&mut self, platform: &str, query: &str) -> Result<Vec<Category>, String> {
        let (status, v) = self.call(|a, site, auth| {
            a.get(format!("{site}/api/v1/categories"))
                .query("platform", platform)
                .query("query", query)
                .header("Authorization", auth)
                .call()
        })?;
        if status != 200 {
            return Err(Self::failed(&v, status));
        }
        serde_json::from_value(v["categories"].clone()).map_err(|e| format!("réponse illisible : {e}"))
    }

    /// Demande du chat (`/api/v1/chat/…`) : `POST` ou `DELETE`.
    pub fn act(&mut self, method: &str, path: &str, form: &[(&str, String)]) -> Result<(), String> {
        let (status, v) = self.call(|a, site, auth| {
            let url = format!("{site}{path}");
            if method == "DELETE" {
                a.delete(url).header("Authorization", auth).call()
            } else {
                let form: Vec<(&str, &str)> = form.iter().map(|(k, v)| (*k, v.as_str())).collect();
                a.post(url).header("Authorization", auth).send_form(form)
            }
        })?;
        match status {
            200 | 204 => Ok(()),
            s => Err(Self::failed(&v, s)),
        }
    }

    /// `POST /api/v1/channels/{platform}` : nouveau titre et catégorie.
    pub fn update(&mut self, platform: &str, title: &str, category: Option<&str>) -> Result<(), String> {
        let (status, v) = self.call(|a, site, auth| {
            let mut form = vec![("title", title)];
            if let Some(c) = category {
                form.push(("category_id", c));
            }
            a.post(format!("{site}/api/v1/channels/{platform}")).header("Authorization", auth).send_form(form)
        })?;
        match status {
            200 | 204 => Ok(()),
            s => Err(Self::failed(&v, s)),
        }
    }
}

/// Octets au hasard, en base64 pour une adresse.
fn secret() -> Option<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).ok()?;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b))
}

/// `code_challenge` d'un `code_verifier` (PKCE, méthode `S256`).
fn challenge(verifier: &str) -> String {
    use sha2::Digest as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()))
}

/// Valeur d'un paramètre de la page de retour.
fn param(query: &str, key: &str) -> Option<String> {
    let v = query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key))?.1;
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = v.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 2;
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Page montrée dans le navigateur à la fin.
fn browser_page(title: &str, text: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"fr\"><head><meta charset=\"utf-8\"><title>OBS Studio</title><style>\
         body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#1b1d23;color:#fefefe;\
         font:16px/1.5 'Segoe UI',system-ui,sans-serif}}main{{max-width:420px;padding:32px;text-align:center}}\
         h1{{font-size:24px;font-weight:600;margin:0 0 8px}}p{{margin:0;color:#b9bdc9}}</style></head>\
         <body><main><h1>{title}</h1><p>{text}</p></main></body></html>"
    )
}

/// Connexion dans le navigateur (code d'autorisation et PKCE), jusqu'au
/// profil. Le logiciel n'écoute que sur cette machine, le temps de la
/// connexion, et n'accepte que la réponse à sa propre demande (`state`).
fn browser_flow(site: &str, provider: Option<&str>, tx: &Sender<Msg>, cancel: &AtomicBool) {
    use std::io::{Read as _, Write as _};
    let send = |m| {
        let _ = tx.send(m);
    };
    let (Some(verifier), Some(state)) = (secret(), secret()) else {
        return send(Msg::Error("générateur de hasard indisponible".into()));
    };
    let listener = match std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| {
        l.set_nonblocking(true)?;
        Ok(l)
    }) {
        Ok(l) => l,
        Err(e) => return send(Msg::Error(format!("retour du navigateur impossible : {e}"))),
    };
    let Ok(port) = listener.local_addr().map(|a| a.port()) else { return };
    let redirect = format!("http://127.0.0.1:{port}/retour");
    let enc = crate::overlay_themes::encode;
    let mut url = format!(
        "{site}/oauth/authorize?response_type=code&client_id={CLIENT_ID}&redirect_uri={}&scope={}&state={state}\
         &code_challenge={}&code_challenge_method=S256",
        enc(&redirect),
        enc(SCOPE),
        challenge(&verifier),
    );
    if let Some(p) = provider {
        url.push_str(&format!("&provider={p}"));
    }
    send(Msg::Browser(url));
    let deadline = Instant::now() + BROWSER_WAIT;
    let code = loop {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if Instant::now() >= deadline {
            return send(Msg::Error("la connexion a expiré : recommencez".into()));
        }
        let Ok((mut s, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        // Les en-têtes, 8 Kio au plus.
        let mut req = Vec::new();
        let mut buf = [0u8; 1024];
        while req.len() < 8192 && !req.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf) {
                Ok(n) if n > 0 => req.extend_from_slice(&buf[..n]),
                _ => break,
            }
        }
        let line = String::from_utf8_lossy(&req);
        let target = line.strip_prefix("GET ").and_then(|l| l.split(' ').next()).unwrap_or("");
        let answer = target
            .strip_prefix("/retour?")
            .filter(|q| param(q, "state").as_deref() == Some(state.as_str()))
            .map(|q| match (param(q, "code"), param(q, "error")) {
                (Some(c), _) if !c.is_empty() => Ok(c),
                (_, Some(e)) if e == "access_denied" => Err("la connexion a été refusée sur le site".to_owned()),
                (_, e) => Err(param(q, "error_description").or(e).unwrap_or_else(|| "réponse incomplète".into())),
            });
        let (status, page) = match &answer {
            Some(Ok(_)) => {
                ("200 OK", browser_page("Connexion réussie", "Vous pouvez fermer cette page et revenir au logiciel."))
            }
            Some(Err(_)) => ("200 OK", browser_page("Connexion interrompue", "Revenez au logiciel pour recommencer.")),
            None => ("404 Not Found", browser_page("Page inconnue", "Cette adresse ne sert qu'à la connexion.")),
        };
        let _ = write!(
            s,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        match answer {
            Some(Ok(c)) => break c,
            Some(Err(e)) => return send(Msg::Error(format!("refus du site : {e}"))),
            // Icône de la page, autre programme : on attend toujours.
            None => {}
        }
    };
    drop(listener);
    let a = agent();
    let r = json(a.post(format!("{site}/oauth/token")).send_form([
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("client_id", CLIENT_ID),
        ("code_verifier", verifier.as_str()),
    ]));
    match r {
        Err(e) => send(Msg::Error(e)),
        Ok((200, v)) => match tokens_from(&v) {
            Some(t) => {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                send(Msg::Tokens(t.clone()));
                load_profile(&a, site, t, tx);
            }
            None => send(Msg::Error("réponse du site incomplète (access_token)".into())),
        },
        Ok((status, v)) => send(Msg::Error(oauth_error(&v, status))),
    }
}

/// Connexion par code d'appareil, jusqu'au profil.
fn device_flow(site: &str, tx: &Sender<Msg>, cancel: &AtomicBool) {
    let a = agent();
    let send = |m| {
        let _ = tx.send(m);
    };
    let r = json(
        a.post(format!("{site}/oauth/device_authorization")).send_form([("client_id", CLIENT_ID), ("scope", SCOPE)]),
    );
    let (status, v) = match r {
        Ok(x) => x,
        Err(e) => return send(Msg::Error(e)),
    };
    let (Some(device_code), Some(user_code), Some(uri)) =
        (v["device_code"].as_str(), v["user_code"].as_str(), v["verification_uri"].as_str())
    else {
        return send(Msg::Error(if status == 200 {
            "réponse du site incomplète (device_code, user_code, verification_uri)".into()
        } else {
            oauth_error(&v, status)
        }));
    };
    let expires_in = v["expires_in"].as_u64().unwrap_or(600);
    send(Msg::Code {
        user_code: user_code.to_owned(),
        uri: uri.to_owned(),
        uri_complete: v["verification_uri_complete"].as_str().map(str::to_owned),
        expires_in,
    });
    // Attente entre deux demandes : `interval` du site (5 s par défaut,
    // + 5 s à chaque `slow_down`).
    let mut interval = v["interval"].as_u64().unwrap_or(5).max(1);
    let deadline = Instant::now() + Duration::from_secs(expires_in);
    loop {
        let until = Instant::now() + Duration::from_secs(interval);
        while Instant::now() < until {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if Instant::now() >= deadline {
            return send(Msg::Error("le code a expiré : recommencez".into()));
        }
        let r = json(a.post(format!("{site}/oauth/token")).send_form([
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("device_code", device_code),
            ("client_id", CLIENT_ID),
        ]));
        let (status, v) = match r {
            Ok(x) => x,
            Err(e) => return send(Msg::Error(e)),
        };
        if status == 200
            && let Some(t) = tokens_from(&v)
        {
            send(Msg::Tokens(t.clone()));
            return load_profile(&a, site, t, tx);
        }
        match v["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => interval += 5,
            Some("access_denied") => return send(Msg::Error("connexion refusée sur le site".into())),
            Some("expired_token") => return send(Msg::Error("le code a expiré : recommencez".into())),
            _ => return send(Msg::Error(oauth_error(&v, status))),
        }
    }
}

impl Account {
    /// Compte lu dans `compte.json` (rien n'est lu ni écrit si
    /// `ephemeral`) ; des jetons gardés reprennent la connexion.
    pub fn new(ephemeral: bool) -> Self {
        let path = if ephemeral {
            None
        } else {
            std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("obs-rs-studio").join("compte.json"))
        };
        Self::with_path(path)
    }

    fn with_path(path: Option<PathBuf>) -> Self {
        let saved: Saved = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let tokens = saved
            .tokens
            .as_deref()
            .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
            .and_then(|c| obs_platform::system::unprotect(&c))
            .and_then(|j| serde_json::from_slice::<Tokens>(&j).ok());
        let mut a = Self {
            site_edit: saved.site.clone(),
            site: saved.site,
            state: State::SignedOut,
            tokens,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            from_browser: false,
            path,
        };
        if a.site.is_empty() {
            DEFAULT_SITE.clone_into(&mut a.site);
            DEFAULT_SITE.clone_into(&mut a.site_edit);
        }
        if a.tokens.is_some() && !a.site.is_empty() {
            a.resume();
        }
        a
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let tokens = self.tokens.as_ref().and_then(|t| {
            let j = serde_json::to_vec(t).ok()?;
            obs_platform::system::protect(&j).map(|c| base64::engine::general_purpose::STANDARD.encode(c))
        });
        let saved = Saved { site: self.site.clone(), tokens };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(&saved) {
            let _ = std::fs::write(path, text);
        }
    }

    fn spawn(&mut self, f: impl FnOnce(&Sender<Msg>, &AtomicBool) + Send + 'static) {
        self.cancel.store(true, Ordering::Release);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let _ = std::thread::Builder::new().name("compte".into()).spawn(move || f(&tx, &cancel));
    }

    /// Reprise avec les jetons gardés.
    fn resume(&mut self) {
        let Some(t) = self.tokens.clone() else { return };
        let site = self.site.clone();
        self.state = State::Loading;
        self.spawn(move |tx, _| load_profile(&agent(), &site, t, tx));
    }

    /// L'adresse saisie est gardée, si elle est bonne.
    fn keep_site(&mut self) -> Option<String> {
        match validate_site(&self.site_edit) {
            Ok(s) => {
                self.site_edit.clone_from(&s);
                self.site.clone_from(&s);
                self.save();
                self.state = State::Starting;
                Some(s)
            }
            Err(e) => {
                self.state = State::Error(e.to_owned());
                None
            }
        }
    }

    /// Le site est-il connu ?
    pub fn has_site(&self) -> bool {
        validate_site(&self.site_edit).is_ok()
    }

    /// Connexion par un code à recopier sur la page du site.
    pub fn sign_in(&mut self) {
        let Some(site) = self.keep_site() else { return };
        self.from_browser = false;
        self.spawn(move |tx, cancel| device_flow(&site, tx, cancel));
    }

    /// Connexion dans le navigateur. `provider` : la plateforme choisie
    /// (« Continuer avec Twitch »), que le site ouvre aussitôt.
    pub fn sign_in_browser(&mut self, provider: Option<&'static str>) {
        let Some(site) = self.keep_site() else { return };
        self.from_browser = true;
        self.spawn(move |tx, cancel| browser_flow(&site, provider, tx, cancel));
    }

    /// Abandon d'une connexion en cours.
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.rx = None;
        self.state = State::SignedOut;
    }

    /// Déconnexion : les jetons sont révoqués sur le site (RFC 7009) et
    /// effacés ici.
    pub fn sign_out(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.rx = None;
        if let Some(t) = self.tokens.take() {
            let site = self.site.clone();
            let _ = std::thread::Builder::new().name("compte-revocation".into()).spawn(move || {
                let a = agent();
                for tok in [Some(t.access), t.refresh].into_iter().flatten() {
                    let _ = a
                        .post(format!("{site}/oauth/revoke"))
                        .send_form([("token", tok.as_str()), ("client_id", CLIENT_ID)]);
                }
            });
        }
        self.state = State::SignedOut;
        self.save();
    }

    /// Accès à l'API pour un fil à part, si le compte est connecté.
    pub fn api(&self) -> Option<Api> {
        self.profile()?;
        Some(Api { site: self.site.clone(), tokens: self.tokens.clone()?, refreshed: false })
    }

    /// Reprend les jetons rafraîchis par un fil à part.
    pub fn adopt(&mut self, api: &Api) {
        if api.refreshed && self.tokens.is_some() && api.site == self.site {
            self.tokens = Some(api.tokens.clone());
            self.save();
        }
    }

    /// Plateformes liées, si le compte est connecté.
    pub fn profile(&self) -> Option<&Profile> {
        match &self.state {
            State::SignedIn(p) => Some(p),
            _ => None,
        }
    }

    /// Chaque image : réponses du fil de connexion.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Browser(url) => {
                    ctx.open_url(egui::OpenUrl::new_tab(&url));
                    self.state = State::Browser { url };
                }
                Msg::Code { user_code, uri, uri_complete, expires_in } => {
                    self.state = State::Code {
                        user_code,
                        uri,
                        uri_complete,
                        until: Instant::now() + Duration::from_secs(expires_in),
                    };
                }
                Msg::Tokens(t) => {
                    self.tokens = Some(t);
                    self.state = State::Loading;
                    self.save();
                }
                Msg::Profile(p) => {
                    self.state = State::SignedIn(p);
                    self.rx = None;
                    if std::mem::take(&mut self.from_browser) {
                        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                    }
                }
                Msg::Revoked(why) => {
                    self.tokens = None;
                    self.save();
                    self.state = State::Error(why);
                    self.rx = None;
                }
                Msg::Error(e) => {
                    self.state = State::Error(e);
                    self.rx = None;
                }
            }
        }
        if self.rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    /// La page « Compte ».
    /// `live` : le flux du chat et des événements des chaînes liées.
    pub fn page(&mut self, ui: &mut egui::Ui, live: Option<&obs_chat::Status>) {
        ui.label(RichText::new("Compte").font(FontId::proportional(22.0)).color(TITLE()));
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Connectez le logiciel à votre compte du site : c'est là que vos chaînes Twitch, YouTube, \
                 Kick et TikTok sont liées. Le logiciel n'a jamais vos mots de passe.",
            )
            .color(PARAGRAPH()),
        );
        ui.add_space(16.0);
        let busy = matches!(self.state, State::Starting | State::Browser { .. } | State::Code { .. } | State::Loading);
        let signed_in = matches!(self.state, State::SignedIn(_));
        egui::Frame::new().fill(SECTION()).corner_radius(6.0).inner_margin(16.0).show(ui, |ui| {
            ui.set_max_width(560.0);
            let lbl = ui.label(RichText::new("Adresse du site").color(ICON()));
            ui.add_enabled(
                !busy && !signed_in,
                egui::TextEdit::singleline(&mut self.site_edit).hint_text("https://…").desired_width(400.0),
            )
            .labelled_by(lbl.id);
            ui.add_space(12.0);
            let mut action = None;
            match &self.state {
                State::SignedOut | State::Error(_) => {
                    if let State::Error(e) = &self.state {
                        ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(WARNING()));
                        ui.add_space(6.0);
                    }
                    let ok = validate_site(&self.site_edit).is_ok();
                    let b = egui::Button::new(RichText::new(format!("{}  Se connecter", icon::SIGN_IN)).color(TITLE()))
                        .fill(ACCENT());
                    ui.horizontal(|ui| {
                        if ui.add_enabled(ok, b).on_hover_text("S'ouvre dans votre navigateur").clicked() {
                            action = Some(3);
                        }
                        let code = ui.add_enabled(ok, egui::Button::new("Avec un code"));
                        if code.on_hover_text("Pour se connecter depuis un téléphone ou un autre ordinateur").clicked()
                        {
                            action = Some(0);
                        }
                    });
                }
                State::Browser { url } => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Terminez la connexion dans votre navigateur.").color(PARAGRAPH()));
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(format!("{}  Rouvrir la page", icon::ARROW_SQUARE_OUT)).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                        }
                        if ui.button("Annuler").clicked() {
                            action = Some(1);
                        }
                    });
                }
                State::Starting | State::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Connexion au site…").color(PARAGRAPH()));
                    });
                }
                State::Code { user_code, uri, uri_complete, until } => {
                    ui.label(RichText::new("Entrez ce code sur la page du site :").color(PARAGRAPH()));
                    ui.add_space(6.0);
                    ui.label(RichText::new(user_code).font(FontId::monospace(30.0)).color(TITLE()));
                    ui.label(RichText::new(uri).small().color(ICON()));
                    let left = until.saturating_duration_since(Instant::now()).as_secs();
                    ui.label(
                        RichText::new(format!("Valable encore {} min {:02} s", left / 60, left % 60))
                            .small()
                            .color(ICON()),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let open = uri_complete.clone().unwrap_or_else(|| uri.clone());
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("{}  Ouvrir la page", icon::ARROW_SQUARE_OUT)).color(TITLE()),
                                )
                                .fill(ACCENT()),
                            )
                            .clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(open));
                        }
                        if ui.button("Copier le code").clicked() {
                            ui.ctx().copy_text(user_code.clone());
                        }
                        if ui.button("Annuler").clicked() {
                            action = Some(1);
                        }
                    });
                }
                State::SignedIn(p) => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::USER_CIRCLE).font(FontId::proportional(28.0)).color(ACCENT()));
                        ui.label(RichText::new(&p.name).font(FontId::proportional(18.0)).color(TITLE()));
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new("Chaînes liées sur le site").small().color(ICON()));
                    if p.platforms.is_empty() {
                        ui.label(
                            RichText::new("Aucune pour l'instant : liez vos chaînes sur le site.").color(PARAGRAPH()),
                        );
                    }
                    for l in &p.platforms {
                        let name = if l.display_name.is_empty() { &l.login } else { &l.display_name };
                        ui.label(
                            RichText::new(format!(
                                "{}  {}  {name}",
                                platform_glyph(&l.platform),
                                platform_label(&l.platform)
                            ))
                            .color(PARAGRAPH()),
                        );
                    }
                    if let Some(s) = live {
                        let (dot, text) = crate::chat::status_text(Some(s));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 18.0), egui::Sense::hover());
                            ui.painter().circle_filled(r.center(), 3.5, dot);
                            ui.label(RichText::new("Chat et événements de ces chaînes").color(PARAGRAPH()));
                            ui.label(RichText::new(text).small().color(dot));
                        });
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button(format!("{}  Gérer sur le site", icon::ARROW_SQUARE_OUT)).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(self.site.clone()));
                        }
                        if ui.button(format!("{}  Se déconnecter", icon::SIGN_OUT)).clicked() {
                            action = Some(2);
                        }
                    });
                }
            }
            match action {
                Some(0) => self.sign_in(),
                Some(1) => self.cancel(),
                Some(2) => self.sign_out(),
                Some(3) => self.sign_in_browser(None),
                _ => {}
            }
        });
    }
}

pub(crate) fn platform_label(p: &str) -> &str {
    match p {
        "twitch" => "Twitch",
        "youtube" => "YouTube",
        "kick" => "Kick",
        "tiktok" => "TikTok",
        other => other,
    }
}

pub(crate) fn platform_glyph(p: &str) -> &'static str {
    match p {
        "twitch" => icon::TWITCH_LOGO,
        "youtube" => icon::YOUTUBE_LOGO,
        "tiktok" => icon::TIKTOK_LOGO,
        _ => icon::BROADCAST,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// Site d'essai : le contrat de `docs/compte-site.md`, sur cette
    /// machine. Le premier `device_code` est en attente une fois.
    pub(crate) struct FakeSite {
        pub url: String,
        pub calls: Arc<Mutex<Vec<String>>>,
        /// Titre et catégorie de chaque chaîne, tels que le site les garde.
        pub titles: Arc<Mutex<HashMap<String, (String, String)>>>,
        /// Chaîne YouTube liée, dont la clé de stream est `cle`.
        pub youtube: Arc<AtomicBool>,
        /// Chaîne Kick liée, avec celle de Twitch.
        pub kick: Arc<AtomicBool>,
        /// Pages ouvertes du flux d'événements.
        feeds: Arc<Mutex<Vec<Sender<String>>>>,
    }

    impl FakeSite {
        pub(crate) fn start() -> Self {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", l.local_addr().unwrap());
            let calls = Arc::new(Mutex::new(Vec::new()));
            let c = calls.clone();
            let titles: Arc<Mutex<HashMap<String, (String, String)>>> = Arc::new(Mutex::new(HashMap::from([(
                "twitch".to_owned(),
                ("Ancien titre".to_owned(), "509658".to_owned()),
            )])));
            let t2 = titles.clone();
            let youtube = Arc::new(AtomicBool::new(false));
            let yt = youtube.clone();
            let kick = Arc::new(AtomicBool::new(false));
            let kk = kick.clone();
            let feeds: Arc<Mutex<Vec<Sender<String>>>> = Arc::default();
            let fe = feeds.clone();
            std::thread::spawn(move || {
                let titles = t2;
                // Le flux n'arrive à YouTube qu'à la deuxième question.
                let mut asked = 0;
                let mut pending = 1;
                for s in l.incoming().flatten() {
                    let mut r = BufReader::new(s);
                    let mut line = String::new();
                    if r.read_line(&mut line).is_err() {
                        continue;
                    }
                    let mut len = 0;
                    let mut auth = String::new();
                    let mut ws_key = String::new();
                    loop {
                        let mut h = String::new();
                        if r.read_line(&mut h).is_err() || h.trim().is_empty() {
                            break;
                        }
                        let lower = h.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap_or(0);
                        }
                        if lower.starts_with("authorization:") {
                            auth = h["authorization:".len()..].trim().to_owned();
                        }
                        if lower.starts_with("sec-websocket-key:") {
                            ws_key = h["sec-websocket-key:".len()..].trim().to_owned();
                        }
                    }
                    let mut body = vec![0; len];
                    let _ = r.read_exact(&mut body);
                    let body = String::from_utf8_lossy(&body).into_owned();
                    let path = line.split(' ').nth(1).unwrap_or("").to_owned();
                    c.lock().unwrap().push(format!("{path} {body}"));
                    if path == "/api/v1/events" && auth == "Bearer acces-secret" {
                        let mut s = r.into_inner();
                        let accept = tungstenite::handshake::derive_accept_key(ws_key.as_bytes());
                        let _ = write!(
                            s,
                            "HTTP/1.1 101 X\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                        );
                        let mut ws =
                            tungstenite::WebSocket::from_raw_socket(s, tungstenite::protocol::Role::Server, None);
                        let (tx, rx) = channel::<String>();
                        fe.lock().unwrap().push(tx);
                        std::thread::spawn(move || {
                            for t in rx {
                                if ws.send(tungstenite::Message::text(t)).is_err() {
                                    return;
                                }
                            }
                        });
                        continue;
                    }
                    let (status, json) = match path.as_str() {
                        "/oauth/device_authorization" => (
                            200,
                            r#"{"device_code":"dc1","user_code":"WDJB-MJHT","verification_uri":"https://site.test/activer","verification_uri_complete":"https://site.test/activer?code=WDJB-MJHT","expires_in":600,"interval":1}"#.to_owned(),
                        ),
                        "/oauth/token" if body.contains("grant_type=authorization_code") => {
                            // PKCE : le secret envoyé répond à l'empreinte
                            // de la page d'autorisation.
                            let form: HashMap<&str, String> = body
                                .split('&')
                                .filter_map(|kv| kv.split_once('='))
                                .map(|(k, v)| (k, decode(v)))
                                .collect();
                            let ok = form.get("code").is_some_and(|c| {
                                c.strip_prefix("bon-").is_some_and(|want| challenge(&form["code_verifier"]) == want)
                            });
                            if ok {
                                (
                                    200,
                                    r#"{"access_token":"acces-secret","refresh_token":"rafraichir","token_type":"Bearer","expires_in":3600}"#.to_owned(),
                                )
                            } else {
                                (400, r#"{"error":"invalid_grant"}"#.to_owned())
                            }
                        }
                        "/oauth/token" if body.contains("device_code=dc1") && pending > 0 => {
                            pending -= 1;
                            (400, r#"{"error":"authorization_pending"}"#.to_owned())
                        }
                        "/oauth/token" if body.contains("device_code=dc1") => (
                            200,
                            r#"{"access_token":"acces-secret","refresh_token":"rafraichir","token_type":"Bearer","expires_in":3600}"#.to_owned(),
                        ),
                        "/api/v1/me" if auth == "Bearer acces-secret" && yt.load(Ordering::Acquire) => (
                            200,
                            r#"{"id":"u1","name":"Kisiloff","platforms":[{"platform":"youtube","login":"chaine","display_name":"Ma chaîne"}]}"#.to_owned(),
                        ),
                        "/api/v1/me" if auth == "Bearer acces-secret" && kk.load(Ordering::Acquire) => (
                            200,
                            r#"{"id":"u1","name":"Kisiloff","platforms":[{"platform":"kick","login":"Moi_Kick","display_name":"Moi"},{"platform":"twitch","login":"moi_tv","display_name":""}]}"#.to_owned(),
                        ),
                        "/api/v1/stream?platform=twitch" if auth == "Bearer acces-secret" => {
                            (200, r#"{"key":"cle-du-compte"}"#.to_owned())
                        }
                        "/api/v1/events" => (401, r#"{"error":"invalid_token"}"#.to_owned()),
                        "/api/v1/youtube" if auth == "Bearer acces-secret" => (
                            200,
                            r#"{"channel":{"id":"UC1","title":"Ma chaîne"},"categories":[{"id":"20","name":"Jeux vidéo"},{"id":"24","name":"Divertissement"}]}"#.to_owned(),
                        ),
                        "/api/v1/youtube/broadcasts" if body.is_empty() => (
                            200,
                            r#"{"broadcasts":[{"id":"b7","title":"Soirée prévue","status":"ready","scheduled_start":"2030-06-01T18:00:00Z","auto_start":false,"auto_stop":false},{"id":"b8","title":"Coupée","status":"live","scheduled_start":"2030-06-01T18:00:00Z","auto_start":false,"auto_stop":true}]}"#.to_owned(),
                        ),
                        "/api/v1/youtube/broadcasts" if body.contains("title=refus") => {
                            (403, r#"{"error":"liveStreamingNotEnabled"}"#.to_owned())
                        }
                        "/api/v1/youtube/broadcasts" if body.contains("bind=0") => (200, r#"{"id":"b9"}"#.to_owned()),
                        "/api/v1/youtube/broadcasts" | "/api/v1/youtube/broadcasts/b7/select" => (
                            200,
                            r#"{"id":"b7","stream_id":"s7","server":"rtmp://a.rtmp.youtube.com/live2","key":"cle"}"#.to_owned(),
                        ),
                        "/api/v1/youtube/streams/s7" => {
                            asked += 1;
                            let s = if asked < 2 { "ready" } else { "active" };
                            (200, format!(r#"{{"status":"{s}"}}"#))
                        }
                        "/api/v1/youtube/broadcasts/b7/start"
                        | "/api/v1/youtube/broadcasts/b7/stop"
                        | "/api/v1/youtube/broadcasts/b7/thumbnail" => (204, String::new()),
                        "/api/v1/me" if auth == "Bearer acces-secret" => (
                            200,
                            r#"{"id":"u1","name":"Kisiloff","platforms":[{"platform":"tiktok","login":"moi","display_name":"Moi"},{"platform":"twitch","login":"moi_tv","display_name":""}]}"#.to_owned(),
                        ),
                        "/api/v1/me" => (401, r#"{"error":"invalid_token"}"#.to_owned()),
                        "/api/v1/channels" if auth == "Bearer acces-secret" => {
                            let t = titles.lock().unwrap();
                            let list: Vec<serde_json::Value> = ["twitch", "tiktok"]
                                .iter()
                                .map(|p| {
                                    let (title, cat) = t.get(*p).cloned().unwrap_or_default();
                                    let cat = (!cat.is_empty()).then(|| {
                                        let name = if cat == "27471" { "Minecraft" } else { "Just Chatting" };
                                        serde_json::json!({"id": cat, "name": name})
                                    });
                                    serde_json::json!({"platform": p, "title": title, "category": cat})
                                })
                                .collect();
                            (200, serde_json::json!({ "channels": list }).to_string())
                        }
                        p if p.starts_with("/api/v1/categories?") && auth == "Bearer acces-secret" => {
                            let all = [("27471", "Minecraft"), ("509658", "Just Chatting"), ("33214", "Fortnite")];
                            let q = p.split("query=").nth(1).unwrap_or("").to_ascii_lowercase();
                            let hits: Vec<serde_json::Value> = all
                                .iter()
                                .filter(|(_, n)| n.to_ascii_lowercase().starts_with(&q))
                                .map(|(id, n)| serde_json::json!({"id": id, "name": n}))
                                .collect();
                            (200, serde_json::json!({ "categories": hits }).to_string())
                        }
                        p if p.starts_with("/api/v1/channels/") && auth == "Bearer acces-secret" => {
                            let platform = &p["/api/v1/channels/".len()..];
                            if platform == "tiktok" && body.contains("title=refus") {
                                (400, r#"{"error":"invalid_request","error_description":"titre refusé par TikTok"}"#.to_owned())
                            } else {
                                let form: HashMap<String, String> = body
                                    .split('&')
                                    .filter_map(|kv| kv.split_once('='))
                                    .map(|(k, v)| (k.to_owned(), decode(v)))
                                    .collect();
                                titles.lock().unwrap().insert(
                                    platform.to_owned(),
                                    (
                                        form.get("title").cloned().unwrap_or_default(),
                                        form.get("category_id").cloned().unwrap_or_default(),
                                    ),
                                );
                                (204, String::new())
                            }
                        }
                        "/oauth/revoke" => (200, "{}".to_owned()),
                        p if p.starts_with("/api/v1/chat/") && auth == "Bearer acces-secret" => {
                            if body.contains("refus") {
                                (403, r#"{"error":"forbidden","error_description":"refusé par la plateforme"}"#.to_owned())
                            } else {
                                (204, String::new())
                            }
                        }
                        _ => (404, "{}".to_owned()),
                    };
                    let mut s = r.into_inner();
                    let _ = write!(
                        s,
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                        json.len()
                    );
                }
            });
            Self { url, calls, titles, youtube, kick, feeds }
        }

        /// Envoie un message à chaque logiciel branché sur le flux.
        pub(crate) fn push(&self, v: &serde_json::Value) {
            self.feeds.lock().unwrap().retain(|f| f.send(v.to_string()).is_ok());
        }
    }

    /// `application/x-www-form-urlencoded` décodé.
    fn decode(v: &str) -> String {
        let v = v.replace('+', " ");
        let b = v.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%'
                && i + 2 < b.len()
                && let Ok(x) = u8::from_str_radix(&v[i + 1..i + 3], 16)
            {
                out.push(x);
                i += 3;
                continue;
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn wait(a: &mut Account, ctx: &egui::Context, done: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !done(&a.state) {
            assert!(start.elapsed() < Duration::from_secs(15), "état : {:?}", a.state);
            a.poll(ctx);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn adresses_du_site() {
        assert_eq!(validate_site(" https://exemple.fr/ ").as_deref(), Ok("https://exemple.fr"));
        assert!(validate_site("http://exemple.fr").is_err());
        assert_eq!(validate_site("http://127.0.0.1:8080").as_deref(), Ok("http://127.0.0.1:8080"));
        assert!(validate_site("exemple.fr").is_err());
        assert!(validate_site("").is_err());
    }

    /// Connexion complète contre le site d'essai : code, attente, jetons,
    /// profil ; jetons chiffrés sur le disque et repris au lancement
    /// suivant ; déconnexion qui révoque.
    #[test]
    fn connexion_par_code() {
        let site = FakeSite::start();
        let dir = std::env::temp_dir().join("obs-rs-compte");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("compte.json");
        let ctx = egui::Context::default();
        let mut a = Account::with_path(Some(path.clone()));
        a.site_edit = format!("{}/", site.url);
        a.sign_in();
        wait(&mut a, &ctx, |s| matches!(s, State::Code { .. }));
        let State::Code { user_code, uri_complete, .. } = &a.state else { unreachable!() };
        assert_eq!(user_code, "WDJB-MJHT");
        assert_eq!(uri_complete.as_deref(), Some("https://site.test/activer?code=WDJB-MJHT"));
        wait(&mut a, &ctx, |s| matches!(s, State::SignedIn(_)));
        let p = a.profile().unwrap();
        assert_eq!(p.name, "Kisiloff");
        assert_eq!(p.platforms.len(), 2);
        assert_eq!(p.platforms[0].platform, "tiktok");
        let calls = site.calls.lock().unwrap().clone();
        assert!(calls[0].starts_with("/oauth/device_authorization client_id=obs-rs-studio&scope=profile"));
        assert_eq!(calls.iter().filter(|c| c.starts_with("/oauth/token")).count(), 2, "{calls:?}");
        // Sur le disque : l'adresse en clair, les jetons chiffrés.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&site.url));
        assert!(!text.contains("acces-secret") && !text.contains("rafraichir"));
        // Lancement suivant : la connexion reprend sans code.
        let mut b = Account::with_path(Some(path.clone()));
        assert_eq!(b.state, State::Loading);
        wait(&mut b, &ctx, |s| matches!(s, State::SignedIn(_)));
        // Déconnexion : révocation sur le site, plus de jetons sur le disque.
        b.sign_out();
        assert_eq!(b.state, State::SignedOut);
        let start = Instant::now();
        while site.calls.lock().unwrap().iter().filter(|c| c.starts_with("/oauth/revoke")).count() < 2 {
            assert!(start.elapsed() < Duration::from_secs(10), "révocation jamais reçue");
            std::thread::sleep(Duration::from_millis(20));
        }
        let saved: Saved = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.tokens.is_none());
        assert!(Account::with_path(Some(path)).profile().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Le navigateur : renvoie la personne vers le logiciel, comme le site.
    pub(crate) fn browser(url: &str, answer: impl Fn(&str, &str) -> String) -> String {
        let q = url.split_once('?').unwrap().1;
        let redirect = param(q, "redirect_uri").unwrap();
        let back = answer(&param(q, "state").unwrap(), &param(q, "code_challenge").unwrap());
        let a: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let mut r = a.get(format!("{redirect}?{back}")).call().unwrap();
        r.body_mut().read_to_string().unwrap()
    }

    /// « Continuer avec Twitch » : la page du site s'ouvre, une réponse qui
    /// n'est pas la sienne est ignorée, la bonne connecte le compte.
    #[test]
    fn connexion_par_le_navigateur() {
        let site = FakeSite::start();
        let ctx = egui::Context::default();
        let mut a = Account::with_path(None);
        a.site_edit = site.url.clone();
        a.sign_in_browser(Some("twitch"));
        wait(&mut a, &ctx, |s| matches!(s, State::Browser { .. }));
        let State::Browser { url } = a.state.clone() else { unreachable!() };
        assert!(url.starts_with(&format!("{}/oauth/authorize?response_type=code&client_id=obs-rs-studio", site.url)));
        assert!(url.contains("&code_challenge_method=S256") && url.ends_with("&provider=twitch"), "{url}");
        assert!(url.contains("&redirect_uri=http%3A%2F%2F127.0.0.1%3A"), "{url}");
        let page = browser(&url, |_, _| "code=vole&state=autre".into());
        assert!(page.contains("Page inconnue"), "{page}");
        a.poll(&ctx);
        assert!(matches!(a.state, State::Browser { .. }));
        let page = browser(&url, |state, want| format!("code=bon-{want}&state={state}"));
        assert!(page.contains("Connexion réussie"), "{page}");
        wait(&mut a, &ctx, |s| matches!(s, State::SignedIn(_)));
        assert_eq!(a.profile().unwrap().name, "Kisiloff");
    }

    /// La personne refuse sur le site ; puis un code que le site ne connaît
    /// pas ; puis l'abandon.
    #[test]
    fn navigateur_refuse() {
        let site = FakeSite::start();
        let ctx = egui::Context::default();
        let mut a = Account::with_path(None);
        a.site_edit = site.url.clone();
        for (back, want) in [("error=access_denied", "refusée"), ("code=faux", "invalid_grant")] {
            a.sign_in_browser(None);
            wait(&mut a, &ctx, |s| matches!(s, State::Browser { .. }));
            let State::Browser { url } = a.state.clone() else { unreachable!() };
            assert!(!url.contains("provider="));
            browser(&url, |state, _| format!("{back}&state={state}"));
            wait(&mut a, &ctx, |s| matches!(s, State::Error(_)));
            let State::Error(e) = &a.state else { unreachable!() };
            assert!(e.contains(want), "{e}");
        }
        a.sign_in_browser(None);
        wait(&mut a, &ctx, |s| matches!(s, State::Browser { .. }));
        a.cancel();
        assert_eq!(a.state, State::SignedOut);
    }

    /// Le site refuse : l'erreur est dite, rien n'est gardé.
    #[test]
    fn site_absent() {
        let ctx = egui::Context::default();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        drop(l);
        let mut a = Account::with_path(None);
        a.site_edit = url;
        a.sign_in();
        wait(&mut a, &ctx, |s| matches!(s, State::Error(_)));
        let State::Error(e) = &a.state else { unreachable!() };
        assert!(e.starts_with("site injoignable"), "{e}");
    }
}
