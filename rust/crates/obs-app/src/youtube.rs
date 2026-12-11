//! Actions YouTube, comme `OBSYoutubeActions` et `OBSBasic_YouTube.cpp` :
//! créer une diffusion (titre, description, confidentialité, catégorie,
//! miniature, latence, planification) ou en reprendre une, puis la lancer
//! et l'arrêter. Tout passe par le site du compte (`docs/compte-site.md`,
//! partie 5), qui seul parle à YouTube.

use crate::App;
use crate::account::{Api, Body, Category};
use crate::theme::*;
use crate::youtube_ui::{form_page, list_page, thumbnail};
use chrono::{Datelike, Local, TimeZone, Timelike, Utc};
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_config::{Config, OpenType};
use obs_data::Data;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Plus grande miniature acceptée par YouTube.
const THUMB_MAX: u64 = 2 * 1024 * 1024;
/// Catégorie « Jeux vidéo » (`IndexOfGamingCategory`).
const GAMING: &str = "20";
/// Essais avant d'abandonner un flux que YouTube ne reçoit pas.
const CHECKS: u32 = 14;

pub(crate) const PRIVACY: [(&str, &str); 3] =
    [("public", "Publique"), ("unlisted", "Non répertoriée"), ("private", "Privée")];
pub(crate) const LATENCY: [(&str, &str); 3] = [("normal", "Normale"), ("low", "Faible"), ("ultraLow", "Ultra faible")];

/// Une diffusion existante.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Broadcast {
    pub id: String,
    pub title: String,
    /// `lifeCycleStatus` de YouTube.
    pub status: String,
    /// RFC 3339 ; absent pour une diffusion créée par YouTube Studio.
    pub scheduled_start: Option<String>,
    pub auto_start: bool,
    pub auto_stop: bool,
}

/// Diffusion prête : sa clé de stream.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Bound {
    id: String,
    stream_id: String,
    server: String,
    key: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Channel {
    pub id: String,
    pub title: String,
}

/// `GET /api/v1/youtube`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Info {
    pub channel: Channel,
    pub categories: Vec<Category>,
    pub broadcasts: Vec<Broadcast>,
}

type Reply<T> = Receiver<(Result<T, String>, Api)>;

/// Appel du site dans un fil à part.
fn spawn<T: Send + 'static>(
    mut api: Api,
    f: impl FnOnce(&mut Api) -> Result<T, String> + Send + 'static,
) -> Option<Reply<T>> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("obs-rs youtube".into())
        .spawn(move || {
            let r = f(&mut api);
            let _ = tx.send((r, api));
        })
        .ok()?;
    Some(rx)
}

/// `GetTranslatedError` : les refus de YouTube qu'OBS explique.
fn explain(v: &serde_json::Value, status: u16) -> String {
    match v["error"].as_str().unwrap_or("") {
        "liveStreamingNotEnabled" => "La diffusion en direct n'est pas activée sur la chaîne YouTube sélectionnée.\n\n\
             Visitez youtube.com/features pour plus d'informations."
            .into(),
        "livePermissionBlocked" => "La diffusion en direct n'est pas disponible sur la chaîne YouTube sélectionnée.\n\
             Veuillez noter que cela peut prendre jusqu'à 24 heures pour que la diffusion en direct devienne \
             disponible après l'activation dans vos paramètres de chaîne.\n\nVisitez youtube.com/features pour plus \
             de détails."
            .into(),
        "errorExecutingTransition" => "La transition a échoué en raison d'une erreur dans l'infrastructure. Veuillez \
             réessayer dans quelques secondes."
            .into(),
        "errorStreamInactive" => NOT_RECEIVED.into(),
        "invalidTransition" => "La transition tentée était invalide. Cela peut être dû au fait que le stream n'a pas \
             terminé une transition précédente. Veuillez patienter quelques secondes et réessayer."
            .into(),
        _ => Api::failed(v, status),
    }
}

const NOT_RECEIVED: &str =
    "YouTube ne reçoit pas de données pour votre stream. Veuillez vérifier votre configuration et réessayer.";

/// Appel dont la réponse est lue en `T`.
fn ask<T: serde::de::DeserializeOwned>(api: &mut Api, method: &str, path: &str, body: &Body) -> Result<T, String> {
    let (status, v) = api.request(method, path, body)?;
    if !(200..300).contains(&status) {
        return Err(explain(&v, status));
    }
    serde_json::from_value(v).map_err(|e| format!("réponse illisible : {e}"))
}

fn act(api: &mut Api, path: &str, body: &Body) -> Result<(), String> {
    let (status, v) = api.request("POST", path, body)?;
    if (200..300).contains(&status) { Ok(()) } else { Err(explain(&v, status)) }
}

fn load_info(api: &mut Api) -> Result<Info, String> {
    let mut info: Info = ask(api, "GET", "/api/v1/youtube", &Body::None)?;
    let list: Info = ask(api, "GET", "/api/v1/youtube/broadcasts", &Body::None)?;
    info.broadcasts = list.broadcasts;
    Ok(info)
}

/// Date et heure choisies, à l'heure de l'ordinateur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct When {
    pub day: u32,
    pub month: u32,
    pub year: i32,
    pub hour: u32,
    pub minute: u32,
}

impl When {
    fn now() -> Self {
        let n = Local::now();
        Self { day: n.day(), month: n.month(), year: n.year(), hour: n.hour(), minute: n.minute() }
    }

    /// Heure universelle, si la date existe.
    pub fn utc(&self) -> Option<String> {
        let t = Local.with_ymd_and_hms(self.year, self.month, self.day, self.hour, self.minute, 0).earliest()?;
        Some(t.with_timezone(&Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    }
}

/// Page « Créer une nouvelle diffusion ».
pub(crate) struct Form {
    pub title: String,
    pub description: String,
    pub privacy: usize,
    pub category: String,
    pub kids: Option<bool>,
    pub latency: usize,
    pub auto_start: bool,
    pub auto_stop: bool,
    pub dvr: bool,
    pub video360: bool,
    pub later: bool,
    pub at: When,
    pub thumb: Option<PathBuf>,
    pub remember: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            title: String::new(),
            description: String::new(),
            privacy: 0,
            category: GAMING.into(),
            kids: None,
            latency: 0,
            auto_start: true,
            auto_stop: true,
            dvr: true,
            video360: false,
            later: false,
            at: When::now(),
            thumb: None,
            remember: false,
        }
    }
}

fn thumb_ok(p: &Path) -> Result<(), &'static str> {
    match std::fs::metadata(p) {
        Err(_) => Err("Le fichier sélectionné n'existe pas"),
        Ok(m) if m.len() > THUMB_MAX => Err("Le fichier sélectionné est trop volumineux (limite : 2 MiB)."),
        Ok(_) => Ok(()),
    }
}

impl Form {
    /// `LoadSettings` : réglages gardés dans le profil.
    fn load(c: &Config) -> Self {
        let mut f = Self::default();
        if !c.get_bool("YouTube", "RememberSettings") {
            return f;
        }
        let s = |k: &str| c.get_string("YouTube", k).unwrap_or("").to_owned();
        let of = |list: &[(&str, &str)], k: &str| list.iter().position(|(v, _)| *v == s(k)).unwrap_or(0);
        f.remember = true;
        f.title = s("Title");
        f.description = s("Description");
        f.privacy = of(&PRIVACY, "Privacy");
        f.category = s("CategoryID");
        f.latency = of(&LATENCY, "Latency");
        f.dvr = c.get_bool("YouTube", "DVR");
        f.kids = Some(c.get_bool("YouTube", "MadeForKids"));
        f.later = c.get_bool("YouTube", "ScheduleForLater");
        f.auto_start = c.get_bool("YouTube", "AutoStart");
        f.auto_stop = c.get_bool("YouTube", "AutoStop");
        f.video360 = s("Projection") == "360";
        f.thumb = Some(PathBuf::from(s("ThumbnailFile"))).filter(|p| !p.as_os_str().is_empty() && thumb_ok(p).is_ok());
        f
    }

    /// `SaveSettings`.
    fn save(&self, c: &mut Config) {
        let mut s = |k: &str, v: &str| c.set_string("YouTube", k, v);
        s("Title", &self.title);
        s("Description", &self.description);
        s("Privacy", PRIVACY[self.privacy].0);
        s("CategoryID", &self.category);
        s("Latency", LATENCY[self.latency].0);
        s("Projection", if self.video360 { "360" } else { "rectangular" });
        s("ThumbnailFile", &self.thumb.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
        c.set_bool("YouTube", "MadeForKids", self.kids == Some(true));
        c.set_bool("YouTube", "AutoStart", self.auto_start);
        c.set_bool("YouTube", "AutoStop", self.auto_stop);
        c.set_bool("YouTube", "DVR", self.dvr);
        c.set_bool("YouTube", "ScheduleForLater", self.later);
        c.set_bool("YouTube", "RememberSettings", true);
    }

    fn ready(&self) -> bool {
        !self.title.is_empty() && self.kids.is_some() && (!self.later || self.at.utc().is_some())
    }

    /// Démarrage et arrêt automatiques : toujours pour un direct immédiat.
    fn auto(&self) -> (bool, bool) {
        if self.later { (self.auto_start, self.auto_stop) } else { (true, true) }
    }

    /// Corps de la demande ; `bind` : créer aussi la clé de stream.
    fn fields(&self, bind: bool) -> Vec<(&'static str, String)> {
        let flag = |b: bool| if b { "1" } else { "0" }.to_owned();
        let (start, stop) = self.auto();
        let at = if self.later { self.at.utc() } else { None };
        vec![
            ("title", self.title.clone()),
            ("description", self.description.chars().take(5000).collect()),
            ("privacy", PRIVACY[self.privacy].0.into()),
            ("category_id", self.category.clone()),
            ("made_for_kids", flag(self.kids == Some(true))),
            ("latency", LATENCY[self.latency].0.into()),
            ("auto_start", flag(start)),
            ("auto_stop", flag(stop)),
            ("dvr", flag(self.dvr)),
            ("projection", if self.video360 { "360" } else { "rectangular" }.into()),
            ("scheduled_start", at.unwrap_or_else(|| Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))),
            ("bind", flag(bind)),
        ]
    }
}

/// `CreateEventAction` : la diffusion, sa miniature, sa clé.
fn create(api: &mut Api, fields: &[(&str, String)], thumb: Option<&Path>) -> Result<Bound, String> {
    let b: Bound = ask(api, "POST", "/api/v1/youtube/broadcasts", &Body::Form(fields))?;
    if let Some(p) = thumb {
        let bytes = std::fs::read(p).map_err(|_| "Impossible d'ouvrir le fichier sélectionné.".to_owned())?;
        let mime = match p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
            Some("png") => "image/png",
            Some("gif") => "image/gif",
            _ => "image/jpeg",
        };
        act(api, &format!("/api/v1/youtube/broadcasts/{}/thumbnail", b.id), &Body::Bytes(mime, &bytes))?;
    }
    Ok(b)
}

/// Ce que la demande en cours va donner.
#[derive(Clone, Copy, Debug)]
struct Then {
    auto_start: bool,
    auto_stop: bool,
    /// Commencer le streaming aussitôt.
    start: bool,
    /// Diffusion seulement planifiée : rien à sélectionner.
    planned: bool,
}

/// Fenêtre « Configuration de la diffusion YouTube ».
pub(crate) struct Window {
    loading: Option<Reply<Info>>,
    pub info: Info,
    pub existing: bool,
    pub form: Form,
    pub preview: Option<(PathBuf, Option<egui::TextureHandle>)>,
    pub selected: String,
    sending: Option<(Reply<Bound>, Then)>,
    error: Option<String>,
    /// « Évènement créé avec succès ».
    created: bool,
}

impl Window {
    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }
}

/// Où le profil diffuse sur YouTube.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Main,
    /// Destination du multistream.
    Extra(usize),
}

fn is_youtube(service: &str, server: &str) -> bool {
    service.starts_with("YouTube") || server.contains(".youtube.com")
}

fn place(profile_dir: &Path) -> Option<Place> {
    if let Ok(d) = Data::from_json_file_safe(profile_dir.join("service.json"), Some("bak"))
        && let Some(s) = d.get_obj("settings")
    {
        let name = if d.get_string("type") == "rtmp_common" { s.get_string("service") } else { "" };
        if is_youtube(name, s.get_string("server")) {
            return Some(Place::Main);
        }
    }
    let list = crate::multistream::load(profile_dir);
    list.iter().position(|d| d.enabled && is_youtube(&d.service, &d.server)).map(Place::Extra)
}

/// `YouTubeActionDialogOk` : la clé de la diffusion, dans le service ou la
/// destination qui va sur YouTube.
fn apply(profile_dir: &Path, b: &Bound) -> Result<(), String> {
    match place(profile_dir).ok_or("aucun service YouTube dans ce profil")? {
        Place::Main => {
            let path = profile_dir.join("service.json");
            let mut d = Data::from_json_file_safe(&path, Some("bak")).map_err(|e| format!("{e:?}"))?;
            let mut s = d.get_obj("settings").cloned().unwrap_or_default();
            s.set_string("key", &b.key);
            s.set_string("broadcast_id", &b.id);
            s.set_string("stream_id", &b.stream_id);
            if s.get_string("server").is_empty() {
                s.set_string("server", &b.server);
            }
            d.set_obj("settings", s);
            d.save_json_safe(path, "tmp", Some("bak")).map_err(|e| format!("service.json non écrit : {e:?}"))
        }
        Place::Extra(i) => {
            let mut list = crate::multistream::load(profile_dir);
            let Some(d) = list.get_mut(i) else { return Ok(()) };
            d.key.clone_from(&b.key);
            if d.server.is_empty() {
                d.server.clone_from(&b.server);
            }
            crate::multistream::save(profile_dir, &list).map_err(|e| format!("destinations non enregistrées : {e}"))
        }
    }
}

/// État de la diffusion (`broadcastReady`, `broadcastActive`…).
pub(crate) struct Youtube {
    pub window: Option<Window>,
    /// `broadcastReady`.
    pub ready: bool,
    /// `broadcastActive`.
    pub active: bool,
    auto_start: bool,
    auto_stop: bool,
    id: String,
    stream_id: String,
    /// YouTube reçoit le flux (`BroadcastStreamActive`).
    receiving: bool,
    check: Option<Reply<String>>,
    checks: u32,
    next_check: Option<Instant>,
    /// Passage en direct (vrai) ou arrêt (faux) demandé.
    transition: Option<(Reply<()>, bool)>,
    confirm_stop: bool,
    /// Boîte « Démarrage manuel requis », et sa case.
    warning: Option<bool>,
    place: Option<(Instant, PathBuf, bool)>,
}

impl Default for Youtube {
    fn default() -> Self {
        Self {
            window: None,
            ready: false,
            active: false,
            auto_start: true,
            auto_stop: true,
            id: String::new(),
            stream_id: String::new(),
            receiving: false,
            check: None,
            checks: 0,
            next_check: None,
            transition: None,
            confirm_stop: false,
            warning: None,
            place: None,
        }
    }
}

/// `YouTube.Actions.AutoStopStreamingWarning`.
pub(crate) const FINAL_STOP: &str =
    "Vous ne pourrez pas vous reconnecter.\nVotre diffusion s'arrêtera et vous ne serez plus en direct.";

impl App {
    fn youtube_dir(&self) -> Option<PathBuf> {
        self.profile_ini()?.parent().map(Path::to_path_buf)
    }

    /// `broadcastFlow` : le profil va sur YouTube et le compte du site a
    /// une chaîne YouTube.
    pub(crate) fn youtube_flow(&mut self) -> bool {
        if !self.account.profile().is_some_and(|p| p.platforms.iter().any(|l| l.platform == "youtube")) {
            return false;
        }
        let Some(dir) = self.youtube_dir() else { return false };
        // Fichiers relus au plus une fois par seconde.
        match &self.youtube.place {
            Some((at, d, r)) if *d == dir && at.elapsed() < Duration::from_secs(1) => *r,
            _ => {
                let r = place(&dir).is_some();
                self.youtube.place = Some((Instant::now(), dir, r));
                r
            }
        }
    }

    /// Une diffusion est à choisir avant de commencer ?
    pub(crate) fn youtube_missing(&mut self) -> bool {
        !self.youtube.ready && !self.youtube.active && self.youtube_flow()
    }

    /// Arrêt définitif d'une diffusion YouTube en cours (`autoStopBroadcast`).
    pub(crate) fn youtube_final_stop(&mut self) -> bool {
        self.youtube.active && self.youtube.auto_stop && self.youtube_flow()
    }

    /// `SetupBroadcast`.
    pub(crate) fn open_youtube(&mut self) {
        let form = self
            .profile_ini()
            .and_then(|i| Config::open(&i, OpenType::Always).ok())
            .map_or_else(Form::default, |c| Form::load(&c));
        self.youtube.window = Some(Window {
            loading: self.account.api().and_then(|a| spawn(a, load_info)),
            info: Info::default(),
            existing: self.youtube.ready,
            form,
            preview: None,
            selected: if self.youtube.ready { self.youtube.id.clone() } else { String::new() },
            sending: None,
            error: None,
            created: false,
        });
    }

    /// Le stream part (`StartStreaming`).
    pub(crate) fn youtube_started(&mut self) {
        let y = &mut self.youtube;
        (y.check, y.checks, y.next_check, y.receiving) = (None, 0, None, false);
        if !y.ready {
            return;
        }
        if y.auto_start {
            y.active = true;
            return;
        }
        let warned = self
            .dir
            .as_ref()
            .and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok())
            .is_some_and(|c| c.get_bool("General", "WarnedAboutYouTubeAutoStart"));
        if !warned {
            self.youtube.warning = Some(false);
        }
    }

    /// Le stream s'arrête (`StopStreaming`).
    pub(crate) fn youtube_stopped(&mut self) {
        let y = &mut self.youtube;
        (y.check, y.next_check, y.receiving) = (None, None, false);
        if !y.auto_start && !y.active {
            (y.auto_start, y.auto_stop, y.ready) = (true, true, false);
        }
        if y.auto_stop {
            (y.active, y.ready) = (false, false);
        }
    }

    /// Bouton du dock Commandes : « Gérer la diffusion », puis « Passer en
    /// direct » et « Arrêter le direct ».
    pub(crate) fn youtube_button(&mut self, ui: &mut egui::Ui, size: egui::Vec2) {
        if !self.youtube.active && !self.youtube_flow() {
            return;
        }
        let streaming = self.streaming_active();
        let y = &self.youtube;
        let setup = !y.ready || (!y.active && !streaming);
        let (label, enabled) = if setup {
            ("Gérer la diffusion", true)
        } else if !y.auto_start {
            ("Passer en direct", y.receiving && y.transition.is_none())
        } else if y.auto_stop {
            ("(Arrêt automatique)", false)
        } else {
            ("Arrêter le direct", y.transition.is_none())
        };
        let b = egui::Button::new(label)
            .fill(if y.ready { PRIMARY() } else { BORDER() })
            .stroke(egui::Stroke::new(1.0, if y.ready { ACCENT() } else { BORDER() }))
            .wrap_mode(egui::TextWrapMode::Truncate);
        if !ui.add_enabled(enabled, b.min_size(size)).clicked() {
            return;
        }
        if setup {
            self.open_youtube();
        } else if !self.youtube.auto_start {
            self.youtube_transition(true);
        } else if self.youtube_confirms() {
            self.youtube.confirm_stop = true;
        } else {
            self.youtube_transition(false);
        }
    }

    fn youtube_confirms(&self) -> bool {
        self.dir
            .as_ref()
            .and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok())
            .is_some_and(|c| c.get_bool("BasicWindow", "WarnBeforeStoppingStream"))
    }

    /// `StartLatestBroadcast`, `StopLatestBroadcast`.
    fn youtube_transition(&mut self, start: bool) {
        let Some(api) = self.account.api() else { return };
        let path = format!("/api/v1/youtube/broadcasts/{}/{}", self.youtube.id, if start { "start" } else { "stop" });
        self.youtube.transition = spawn(api, move |a| act(a, &path, &Body::None)).map(|r| (r, start));
    }

    /// Réponses des fils, suivi de la réception par YouTube.
    fn youtube_tick(&mut self, ctx: &egui::Context) {
        let live =
            self.stream_ui.stream.as_ref().is_some_and(|s| !s.stopping && s.stats.was_live.load(Ordering::Acquire));
        let y = &mut self.youtube;
        let mut busy = y.transition.is_some() || y.check.is_some();
        if let Some(((r, api), start)) = y.transition.as_ref().and_then(|(rx, s)| Some((rx.try_recv().ok()?, *s))) {
            y.transition = None;
            if r.is_ok() && start {
                (y.active, y.auto_start) = (true, true);
            }
            self.account.adopt(&api);
            if let Err(e) = r {
                let title =
                    if start { "Échec du démarrage de la diffusion." } else { "Échec de l'arrêt de la diffusion." };
                let more = "Si cette erreur persiste, ouvrez la diffusion dans YouTube Studio et essayez manuellement.";
                self.stream_ui.error = Some((title.into(), format!("{e}\n\n{more}")));
            }
            // L'arrêt va au bout même si YouTube le refuse, comme OBS.
            if !start {
                let y = &mut self.youtube;
                (y.active, y.ready, y.auto_stop) = (false, false, true);
                self.stop_streaming(false);
            }
        }
        // `YoutubeStreamCheck` : YouTube reçoit-il le flux ?
        let y = &mut self.youtube;
        if live && y.ready && !y.auto_start && !y.active && !y.receiving {
            busy = true;
            if let Some((r, api)) = y.check.as_ref().and_then(|rx| rx.try_recv().ok()) {
                y.check = None;
                y.checks += 1;
                y.next_check = Some(Instant::now() + Duration::from_secs(1));
                let stop = match r {
                    Ok(s) if s == "active" => {
                        y.receiving = true;
                        None
                    }
                    Ok(_) if y.checks < CHECKS => None,
                    Ok(_) => Some(NOT_RECEIVED.to_owned()),
                    Err(e) => Some(e),
                };
                self.account.adopt(&api);
                if let Some(e) = stop {
                    self.stream_ui.error = Some(("Impossible de démarrer le streaming".into(), e));
                    self.stop_streaming(true);
                }
            } else if y.check.is_none()
                && y.next_check.is_none_or(|t| t <= Instant::now())
                && let Some(api) = self.account.api()
            {
                let path = format!("/api/v1/youtube/streams/{}", y.stream_id);
                y.check = spawn(api, move |a| {
                    let v: serde_json::Value = ask(a, "GET", &path, &Body::None)?;
                    Ok(v["status"].as_str().unwrap_or("").to_owned())
                });
            }
        }
        if busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Réponses attendues par la fenêtre.
    fn youtube_poll(&mut self, ctx: &egui::Context) {
        let Some(w) = self.youtube.window.as_mut() else { return };
        if let Some((r, api)) = w.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            w.loading = None;
            match r {
                Ok(i) => w.info = i,
                Err(e) => w.error = Some(e),
            }
            self.account.adopt(&api);
        }
        let Some(w) = self.youtube.window.as_mut() else { return };
        if w.loading.is_some() || w.sending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        let Some((r, api, then)) = w.sending.as_ref().and_then(|(rx, t)| {
            let (r, api) = rx.try_recv().ok()?;
            Some((r, api, *t))
        }) else {
            return;
        };
        w.sending = None;
        self.account.adopt(&api);
        let r = match r {
            Ok(_) if then.planned => {
                w.created = true;
                return;
            }
            Ok(b) if b.key.is_empty() => Err("Aucune diffusion créée. Veuillez reconnecter votre compte.".to_owned()),
            Ok(b) => self.youtube_dir().ok_or("aucun profil chargé".to_owned()).and_then(|d| apply(&d, &b)).map(|()| b),
            Err(e) => Err(e),
        };
        match r {
            Err(e) => {
                if let Some(w) = self.youtube.window.as_mut() {
                    w.error = Some(e);
                }
            }
            Ok(b) => {
                let y = &mut self.youtube;
                (y.id, y.stream_id) = (b.id, b.stream_id);
                (y.auto_start, y.auto_stop, y.ready) = (then.auto_start, then.auto_stop, true);
                y.window = None;
                self.settings = None;
                log::info!("YouTube broadcast ready");
                if then.start && !self.streaming_active() {
                    self.stream_steps(1);
                }
            }
        }
    }

    pub(crate) fn youtube_window(&mut self, ctx: &egui::Context) {
        self.youtube_tick(ctx);
        self.youtube_dialogs(ctx);
        self.youtube_poll(ctx);
        let ini = self.youtube.window.is_some().then(|| self.profile_ini()).flatten();
        let Some(w) = self.youtube.window.as_mut() else { return };
        let title = if w.info.channel.title.is_empty() {
            "Configuration de la diffusion YouTube".to_owned()
        } else {
            format!("Configuration de la diffusion YouTube - Chaîne : {}", w.info.channel.title)
        };
        if w.preview.as_ref().map(|p| &p.0) != w.form.thumb.as_ref() {
            w.preview = w.form.thumb.clone().map(|p| {
                let tex = thumbnail(ctx, &p);
                (p, tex)
            });
        }
        let busy = w.sending.is_some();
        let (mut cancel, mut send, mut studio, mut pick, mut retry) = (false, None, false, false, false);
        let mut open = true;
        crate::fenetre::Window::new(title)
            .id(egui::Id::unique("youtube"))
            .modal(true)
            .open(&mut open)
            .resizable(false)
            .default_width(640.0)
            .show(ctx, |ui| {
                ui.set_width(640.0);
                if w.created {
                    ui.label(RichText::new("Évènement créé avec succès.").color(TITLE()));
                    ui.add_space(10.0);
                    cancel |= crate::fenetre::cancel(ui, "OK");
                    return;
                }
                let tabs = [(false, "Créer une nouvelle diffusion"), (true, "Sélectionner une diffusion existante")];
                ui.horizontal(|ui| {
                    for (on, label) in tabs {
                        if ui.selectable_label(w.existing == on, label).clicked() {
                            w.existing = on;
                        }
                    }
                    if w.existing && !w.info.channel.id.is_empty() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            studio = ui.button("Ouvrir le studio YouTube").clicked();
                        });
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().max_height(500.0).auto_shrink([false, false]).show(ui, |ui| {
                    if w.existing {
                        list_page(ui, w);
                    } else {
                        pick |= form_page(ui, w);
                    }
                });
                if let Some(e) = &w.error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(WARNING()));
                    if w.info.channel.id.is_empty() && w.loading.is_none() {
                        retry = ui.button("Réessayer").clicked();
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                let ready = !busy && if w.existing { !w.selected.is_empty() } else { w.form.ready() };
                let (save, ok) = match (w.existing, w.form.later) {
                    (true, _) => ("Sélectionner une diffusion", "Sélectionnez la diffusion et démarrez le streaming"),
                    (false, true) => ("Programmer et sélectionner la diffusion", "Programmer la diffusion"),
                    (false, false) => ("Créer une diffusion", "Créer une diffusion et commencer la diffusion"),
                };
                ui.horizontal(|ui| {
                    cancel |= crate::fenetre::cancel(ui, "Annuler");
                    if busy {
                        ui.spinner();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(ready, egui::Button::new(ok).fill(PRIMARY())).clicked() {
                            send = Some(true);
                        }
                        if ui.add_enabled(ready, egui::Button::new(save)).clicked() {
                            send = Some(false);
                        }
                    });
                });
            });
        if studio {
            let sort = "{\"columnType\"%3A\"date\"%2C\"sortOrder\"%3A\"DESCENDING\"}";
            let id = &w.info.channel.id;
            ctx.open_url(egui::OpenUrl::new_tab(format!(
                "https://studio.youtube.com/channel/{id}/videos/live?filter=[]&sort={sort}"
            )));
        }
        if pick {
            w.error = None;
            if w.form.thumb.take().is_none()
                && let Some(p) = rfd::FileDialog::new()
                    .set_title(crate::langue::tr("Sélectionner un fichier..."))
                    .add_filter("Images", &["png", "jpg", "jpeg", "gif"])
                    .pick_file()
            {
                match thumb_ok(&p) {
                    Ok(()) => w.form.thumb = Some(p),
                    Err(e) => w.error = Some(e.into()),
                }
            }
        }
        if cancel || !open {
            self.youtube.window = None;
            return;
        }
        if !retry && send.is_none() {
            return;
        }
        let Some(api) = self.account.api() else {
            w.error = Some("la connexion au site a expiré : reconnectez le compte".into());
            return;
        };
        w.error = None;
        let Some(ok) = send else {
            w.loading = spawn(api, load_info);
            return;
        };
        if w.existing {
            let id = w.selected.clone();
            let b = w.info.broadcasts.iter().find(|b| b.id == id);
            let then = Then {
                // Une diffusion déjà commencée reprend d'elle-même.
                auto_start: b.is_some_and(|b| b.status == "live" || b.auto_start),
                auto_stop: b.is_some_and(|b| b.auto_stop),
                start: ok,
                planned: false,
            };
            let path = format!("/api/v1/youtube/broadcasts/{id}/select");
            w.sending = spawn(api, move |a| ask(a, "POST", &path, &Body::None)).map(|r| (r, then));
            return;
        }
        let (auto_start, auto_stop) = w.form.auto();
        // « Programmer la diffusion » ne la sélectionne pas.
        let planned = w.form.later && ok;
        let then = Then { auto_start, auto_stop, start: ok, planned };
        let (fields, thumb) = (w.form.fields(!planned), w.form.thumb.clone());
        w.sending = spawn(api, move |a| create(a, &fields, thumb.as_deref())).map(|r| (r, then));
        if w.form.remember
            && let Some(ini) = ini
            && let Ok(mut c) = Config::open(&ini, OpenType::Always)
        {
            w.form.save(&mut c);
            if let Err(e) = c.save_safe("tmp", None) {
                self.notify(format!("basic.ini non écrit : {e:?}"));
            }
        }
    }

    /// Démarrage manuel requis, arrêt définitif.
    fn youtube_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(mut hide) = self.youtube.warning {
            let mut close = false;
            crate::fenetre::Modal::new(egui::Id::unique("youtube-manuel")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                crate::fenetre::heading(ui, "Démarrage manuel requis", 18.0);
                ui.add_space(8.0);
                ui.label(
                    "Le démarrage automatique est désactivé pour cet événement, cliquez sur \"Passer en direct\" \
                     pour démarrer votre diffusion.",
                );
                ui.add_space(8.0);
                ui.checkbox(&mut hide, "Ne plus afficher");
                ui.add_space(8.0);
                close |= crate::fenetre::cancel(ui, "OK");
            });
            self.youtube.warning = (!close).then_some(hide);
            if close
                && hide
                && let Some(dir) = self.dir.clone()
            {
                let r = Config::open(dir.join("user.ini"), OpenType::Always).and_then(|mut c| {
                    c.set_bool("General", "WarnedAboutYouTubeAutoStart", true);
                    c.save_safe("tmp", None)
                });
                if let Err(e) = r {
                    self.notify(format!("user.ini non écrit : {e:?}"));
                }
            }
        }
        if !self.youtube.confirm_stop {
            return;
        }
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique("youtube-arret")).show(ctx, |ui| {
            ui.set_max_width(440.0);
            crate::fenetre::heading(ui, "Arrêter le stream ?", 18.0);
            ui.add_space(8.0);
            ui.label(FINAL_STOP);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Oui").clicked() {
                    answer = Some(true);
                }
                if crate::fenetre::cancel(ui, "Non") {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            self.youtube.confirm_stop = false;
            if yes {
                self.youtube_transition(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heure_universelle() {
        let w = When { day: 31, month: 2, year: 2027, hour: 20, minute: 0 };
        assert_eq!(w.utc(), None);
        let w = When { day: 28, ..w };
        let t = chrono::DateTime::parse_from_rfc3339(&w.utc().unwrap()).unwrap();
        assert_eq!(t.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string(), "28/02/2027 20:00");
        assert!(w.utc().unwrap().ends_with('Z'));
    }

    #[test]
    fn reglages_memorises() {
        let mut c = Config::parse("");
        assert!(Form::load(&c).title.is_empty());
        let f = Form {
            title: "Soirée".into(),
            privacy: 2,
            latency: 1,
            kids: Some(false),
            later: true,
            auto_start: false,
            dvr: false,
            video360: true,
            ..Form::default()
        };
        f.save(&mut c);
        assert_eq!(c.get_string("YouTube", "Privacy"), Some("private"));
        let g = Form::load(&c);
        assert_eq!((g.title.as_str(), g.privacy, g.latency, g.kids), ("Soirée", 2, 1, Some(false)));
        assert!(g.later && !g.auto_start && g.auto_stop && !g.dvr && g.video360 && g.thumb.is_none());
        assert_eq!(g.auto(), (false, true));
        assert_eq!(Form { later: false, ..g }.auto(), (true, true));
    }

    /// La clé va au service principal, sinon à la destination YouTube.
    #[test]
    fn cle_rangee_au_bon_endroit() {
        let dir = std::env::temp_dir().join(format!("obs-rs-youtube-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let b = Bound { id: "b1".into(), stream_id: "s1".into(), server: "rtmp://x/y".into(), key: "neuve".into() };
        assert_eq!(place(&dir), None);
        assert!(apply(&dir, &b).is_err());
        let service = |name: &str, server: &str| {
            let v = serde_json::json!({ "type": "rtmp_common",
                "settings": { "service": name, "server": server, "key": "t" } });
            std::fs::write(dir.join("service.json"), v.to_string()).unwrap();
        };
        service("Twitch", "auto");
        let dest = crate::multistream::Destination {
            enabled: true,
            service: "YouTube - RTMPS".into(),
            key: "ancienne".into(),
            ..Default::default()
        };
        crate::multistream::save(&dir, &[dest]).unwrap();
        assert_eq!(place(&dir), Some(Place::Extra(0)));
        apply(&dir, &b).unwrap();
        let d = &crate::multistream::load(&dir)[0];
        assert_eq!((d.key.as_str(), d.server.as_str()), ("neuve", "rtmp://x/y"));
        service("YouTube - RTMPS", "rtmps://a.rtmps.youtube.com:443/live2");
        assert_eq!(place(&dir), Some(Place::Main));
        apply(&dir, &b).unwrap();
        let s = Data::from_json_file(dir.join("service.json")).unwrap();
        let s = s.get_obj("settings").unwrap();
        let get = |k: &str| s.get_string(k);
        assert_eq!((get("key"), get("broadcast_id"), get("stream_id")), ("neuve", "b1", "s1"));
        assert!(get("server").starts_with("rtmps://a.rtmps"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
