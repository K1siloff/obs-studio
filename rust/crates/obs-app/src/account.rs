//! Compte du site : le logiciel se connecte au site de l'éditeur (sur le
//! modèle de StreamElements), qui garde les comptes Twitch, YouTube, Kick
//! et TikTok liés. Le contrat attendu du site est décrit dans
//! `rust/docs/compte-site.md`.
//!
//! Connexion par code d'appareil (OAuth 2, RFC 8628) : le logiciel montre
//! un code, la personne l'entre sur la page du site où elle est connectée,
//! le logiciel reçoit ses jetons. Rien n'est demandé dans le logiciel (ni
//! mot de passe ni clé). Les jetons sont rangés dans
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

impl Api {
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

    fn failed(v: &serde_json::Value, status: u16) -> String {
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
            path,
        };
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

    /// Bouton « Se connecter » : l'adresse saisie est gardée, puis la
    /// demande de code part.
    pub fn sign_in(&mut self) {
        let site = match validate_site(&self.site_edit) {
            Ok(s) => s,
            Err(e) => {
                self.state = State::Error(e.to_owned());
                return;
            }
        };
        self.site_edit.clone_from(&site);
        self.site.clone_from(&site);
        self.save();
        self.state = State::Starting;
        self.spawn(move |tx, cancel| device_flow(&site, tx, cancel));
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
    pub fn page(&mut self, ui: &mut egui::Ui) {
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
        let busy = matches!(self.state, State::Starting | State::Code { .. } | State::Loading);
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
                    if ui.add_enabled(ok, b).clicked() {
                        action = Some(0);
                    }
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
            std::thread::spawn(move || {
                let titles = t2;
                let mut pending = 1;
                for s in l.incoming().flatten() {
                    let mut r = BufReader::new(s);
                    let mut line = String::new();
                    if r.read_line(&mut line).is_err() {
                        continue;
                    }
                    let mut len = 0;
                    let mut auth = String::new();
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
                    }
                    let mut body = vec![0; len];
                    let _ = r.read_exact(&mut body);
                    let body = String::from_utf8_lossy(&body).into_owned();
                    let path = line.split(' ').nth(1).unwrap_or("").to_owned();
                    c.lock().unwrap().push(format!("{path} {body}"));
                    let (status, json) = match path.as_str() {
                        "/oauth/device_authorization" => (
                            200,
                            r#"{"device_code":"dc1","user_code":"WDJB-MJHT","verification_uri":"https://site.test/activer","verification_uri_complete":"https://site.test/activer?code=WDJB-MJHT","expires_in":600,"interval":1}"#.to_owned(),
                        ),
                        "/oauth/token" if body.contains("device_code=dc1") && pending > 0 => {
                            pending -= 1;
                            (400, r#"{"error":"authorization_pending"}"#.to_owned())
                        }
                        "/oauth/token" if body.contains("device_code=dc1") => (
                            200,
                            r#"{"access_token":"acces-secret","refresh_token":"rafraichir","token_type":"Bearer","expires_in":3600}"#.to_owned(),
                        ),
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
            Self { url, calls, titles }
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
