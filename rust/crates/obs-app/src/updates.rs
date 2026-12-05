//! Mises à jour d'obs-rs-studio, à la manière d'OBS (`AutoUpdateThread`,
//! `TimedCheckForUpdates`, `OBSUpdate`, réparation, nouveautés).
//!
//! Les versions sont les releases GitHub du dépôt du programme dont le tag
//! est `rust-vX.Y.Z` (brouillons et préversions ignorés). Une release porte
//! le programme `obs-rs-studio….exe` ; GitHub donne son empreinte SHA-256,
//! vérifiée avant l'installation. L'installation renomme le programme en
//! cours en `obs-rs-studio.old.exe` (Windows le permet), pose le nouveau à
//! sa place, le relance et ferme celui-ci ; l'ancien est effacé au
//! lancement suivant.
//!
//! Comme OBS : vérification au démarrage tous les 4 jours si « Vérifier
//! automatiquement les mises à jour au démarrage » (`EnableAutoUpdates` de
//! `global.ini`) est coché, version ignorée (`SkipUpdateVersion`), et
//! nouveautés montrées une fois après une mise à jour. Ces valeurs sont
//! gardées dans `%APPDATA%\obs-rs-studio\mises-a-jour.ini`, pour ne pas
//! toucher à celles d'OBS.

use obs_config::{Config, OpenType};
use semver::Version;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const RELEASES_API: &str = "https://api.github.com/repos/K1siloff/obs-studio/releases";
pub const RELEASES_PAGE: &str = "https://github.com/K1siloff/obs-studio/releases";
pub const TAG_PREFIX: &str = "rust-v";
/// `UPDATE_CHECK_INTERVAL` : 4 jours.
pub const UPDATE_CHECK_INTERVAL: i64 = 60 * 60 * 24 * 4;

/// Programme joint à une release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// SHA-256 en hexadécimal (`digest` de GitHub, sans « sha256: »).
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    pub notes: String,
    pub page: String,
    pub asset: Option<Asset>,
}

/// Version de ce programme.
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// Releases publiées du programme, de la plus récente à la plus ancienne.
pub fn parse_releases(json: &str) -> Result<Vec<Release>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let list = v.as_array().ok_or("réponse inattendue")?;
    let mut out: Vec<Release> = list
        .iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(false) && !r["prerelease"].as_bool().unwrap_or(false))
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = Version::parse(tag.strip_prefix(TAG_PREFIX)?).ok()?;
            let asset = r["assets"].as_array().into_iter().flatten().find_map(|a| {
                let name = a["name"].as_str()?;
                let low = name.to_ascii_lowercase();
                (low.starts_with("obs-rs-studio") && low.ends_with(".exe")).then(|| Asset {
                    name: name.to_owned(),
                    url: a["browser_download_url"].as_str().unwrap_or_default().to_owned(),
                    size: a["size"].as_u64().unwrap_or(0),
                    sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_ascii_lowercase),
                })
            });
            Some(Release {
                version,
                tag: tag.to_owned(),
                notes: r["body"].as_str().unwrap_or_default().replace("\r\n", "\n"),
                page: r["html_url"].as_str().unwrap_or_default().to_owned(),
                asset,
            })
        })
        .collect();
    out.sort_by(|a, b| b.version.cmp(&a.version));
    Ok(out)
}

/// Liste des releases (une page de 100 suffit).
pub fn fetch(api: &str) -> Result<Vec<Release>, String> {
    let mut resp = ureq::get(&format!("{api}?per_page=100"))
        .header("User-Agent", "obs-rs-studio")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    parse_releases(&text)
}

/// Release plus récente que `current`, s'il y en a une.
pub fn newer<'a>(list: &'a [Release], current: &Version) -> Option<&'a Release> {
    list.first().filter(|r| r.version > *current)
}

/// Release de `version`.
pub fn of_version<'a>(list: &'a [Release], version: &Version) -> Option<&'a Release> {
    list.iter().find(|r| r.version == *version)
}

/// Empreinte SHA-256 d'un fichier, en hexadécimal.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Télécharge le programme dans `dest` ; `done` suit les octets reçus.
/// L'empreinte annoncée est vérifiée, un fichier différent est effacé.
pub fn download(asset: &Asset, dest: &Path, done: &AtomicU64) -> Result<(), String> {
    let mut resp = ureq::get(&asset.url).header("User-Agent", "obs-rs-studio").call().map_err(|e| e.to_string())?;
    let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
    let mut f = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done.fetch_add(n as u64, Ordering::Relaxed);
    }
    f.flush().map_err(|e| e.to_string())?;
    drop(f);
    let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if let Some(want) = &asset.sha256
        && *want != got
    {
        let _ = std::fs::remove_file(dest);
        return Err("Le fichier téléchargé ne correspond pas à l'empreinte publiée.".into());
    }
    Ok(())
}

/// Ancien programme laissé par une installation.
pub fn old_path(exe: &Path) -> PathBuf {
    exe.with_file_name("obs-rs-studio.old.exe")
}

/// Fichier téléchargé, à côté du programme (même disque).
pub fn new_path(exe: &Path) -> PathBuf {
    exe.with_file_name("obs-rs-studio.new.exe")
}

/// Pose `new` à la place de `exe` ; l'ancien devient `.old.exe`.
pub fn install(new: &Path, exe: &Path) -> Result<(), String> {
    let old = old_path(exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e.to_string());
    }
    Ok(())
}

/// Au lancement : l'ancien programme d'une installation part.
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_path(&exe));
        let _ = std::fs::remove_file(new_path(&exe));
    }
}

// ------------------------------------------------------------ état

/// Valeurs d'OBS pour les mises à jour, propres à ce programme.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateState {
    pub last_check: i64,
    pub skip: String,
    pub last_version: String,
}

fn state_path(base: &Path) -> PathBuf {
    base.join("mises-a-jour.ini")
}

impl UpdateState {
    pub fn load(base: &Path) -> Self {
        let Ok(c) = Config::open(state_path(base), OpenType::Existing) else { return Self::default() };
        Self {
            last_check: c.get_int("General", "LastUpdateCheck"),
            skip: c.get_string("General", "SkipUpdateVersion").unwrap_or_default().to_owned(),
            last_version: c.get_string("General", "LastVersion").unwrap_or_default().to_owned(),
        }
    }

    pub fn save(&self, base: &Path) -> Result<(), String> {
        std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
        let mut c = Config::open(state_path(base), OpenType::Always).map_err(|e| format!("{e:?}"))?;
        c.set_int("General", "LastUpdateCheck", self.last_check);
        c.set_string("General", "SkipUpdateVersion", &self.skip);
        c.set_string("General", "LastVersion", &self.last_version);
        c.save_safe("tmp", None).map_err(|e| format!("{e:?}"))
    }
}

/// Ce que le démarrage demande (`TimedCheckForUpdates`, nouveautés).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Startup {
    pub check: bool,
    pub news: bool,
}

/// `TimedCheckForUpdates` : une version plus récente que la dernière
/// lancée remet l'attente à zéro ; vérification au-delà de 4 jours. Les
/// nouveautés s'affichent une fois après un changement de version.
pub fn startup(state: &mut UpdateState, auto: bool, now: i64, current: &Version) -> Startup {
    let last = Version::parse(&state.last_version).ok();
    let upgraded = last.as_ref().is_some_and(|l| l < current);
    if last.as_ref().is_none_or(|l| l < current) {
        state.last_check = 0;
    }
    state.last_version = current.to_string();
    Startup { check: auto && now - state.last_check > UPDATE_CHECK_INTERVAL, news: upgraded }
}

/// `EnableAutoUpdates` de `global.ini` (vrai par défaut).
pub fn auto_updates_enabled() -> bool {
    crate::model::config_dir()
        .and_then(|d| Config::open(d.join("global.ini"), OpenType::Existing).ok())
        .is_none_or(|c| !c.has_user_value("General", "EnableAutoUpdates") || c.get_bool("General", "EnableAutoUpdates"))
}

/// Suivi d'un téléchargement : octets reçus et total.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub done: Arc<AtomicU64>,
    pub total: u64,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { self.done.load(Ordering::Relaxed) as f32 / self.total as f32 }
    }
}

// ------------------------------------------------------------ fenêtres

use crate::theme::*;
use eframe::egui::{self, RichText};
use std::sync::mpsc;

enum Job {
    /// `AutoUpdateThread` : recherche (manuelle ou non) ou réparation.
    Check { manual: bool, repair: bool, rx: mpsc::Receiver<Result<Vec<Release>, String>> },
    /// Téléchargement et installation (ou vérification puis réparation).
    Install { rx: mpsc::Receiver<Result<bool, String>>, progress: Progress, repair: bool },
    /// Nouveautés de cette version (menu ou après une mise à jour).
    News { manual: bool, rx: mpsc::Receiver<Result<Vec<Release>, String>> },
    /// Notes de version : page de la release de cette version.
    Notes { rx: mpsc::Receiver<Result<Vec<Release>, String>> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    Available { release: Release, manual: bool },
    RepairConfirm { release: Release },
    News(Option<Release>),
    Message { title: String, text: String },
}

/// Mises à jour du menu Aide et du démarrage.
pub struct Updater {
    base: Option<PathBuf>,
    api: String,
    exe: Option<PathBuf>,
    /// Relancer le programme après l'installation (pas pendant les tests).
    restart: bool,
    current: Version,
    pub state: UpdateState,
    job: Option<Job>,
    pub shown: Option<Shown>,
}

fn spawn_fetch(api: &str) -> mpsc::Receiver<Result<Vec<Release>, String>> {
    let (tx, rx) = mpsc::channel();
    let api = api.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(fetch(&api));
    });
    rx
}

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

fn msg(title: &str, text: impl Into<String>) -> Option<Shown> {
    Some(Shown::Message { title: title.to_owned(), text: text.into() })
}

impl Updater {
    pub fn new(base: Option<PathBuf>, api: &str, exe: Option<PathBuf>, restart: bool) -> Self {
        let state = base.as_deref().map(UpdateState::load).unwrap_or_default();
        Self { base, api: api.to_owned(), exe, restart, current: current_version(), state, job: None, shown: None }
    }

    /// Programme réel : dossier de l'application, service GitHub.
    pub fn for_app(base: Option<PathBuf>) -> Self {
        Self::new(base, RELEASES_API, std::env::current_exe().ok(), true)
    }

    #[cfg(test)]
    pub fn set_version(&mut self, v: Version) {
        self.current = v;
    }

    fn save(&self) {
        if let Some(b) = &self.base
            && let Err(e) = self.state.save(b)
        {
            log::warn!("Failed to save update state: {e}");
        }
    }

    /// Démarrage : `TimedCheckForUpdates` et nouveautés après mise à jour.
    pub fn on_startup(&mut self, auto: bool) {
        let s = startup(&mut self.state, auto, now(), &self.current);
        self.save();
        if s.news {
            self.job = Some(Job::News { manual: false, rx: spawn_fetch(&self.api) });
        } else if s.check {
            self.check(false, false);
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// « Rechercher des mises à jour » (`manual`) ou « Vérifier l'intégrité
    /// du fichier » (`repair`).
    pub fn check(&mut self, manual: bool, repair: bool) {
        if self.busy() {
            return;
        }
        self.job = Some(Job::Check { manual, repair, rx: spawn_fetch(&self.api) });
    }

    pub fn news(&mut self) {
        if !self.busy() {
            self.job = Some(Job::News { manual: true, rx: spawn_fetch(&self.api) });
        }
    }

    pub fn release_notes(&mut self) {
        if !self.busy() {
            self.job = Some(Job::Notes { rx: spawn_fetch(&self.api) });
        }
    }

    /// Téléchargement, vérification de l'empreinte et installation. En
    /// réparation, rien n'est téléchargé si le programme est intact.
    fn install(&mut self, release: &Release, repair: bool) {
        let (Some(asset), Some(exe)) = (release.asset.clone(), self.exe.clone()) else {
            self.shown =
                msg("Impossible de démarrer la mise à jour", "Cette version ne contient pas de programme à installer.");
            return;
        };
        let progress = Progress { done: Arc::default(), total: asset.size };
        let done = progress.done.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let r = (|| {
                if repair && asset.sha256.as_deref().is_some_and(|w| sha256_file(&exe).is_ok_and(|g| g == w)) {
                    return Ok(false);
                }
                let new = new_path(&exe);
                download(&asset, &new, &done)?;
                install(&new, &exe)?;
                Ok(true)
            })();
            let _ = tx.send(r);
        });
        log::info!("Downloading update {}", release.tag);
        self.job = Some(Job::Install { rx, progress, repair });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = self.job.take() else { return };
        macro_rules! take {
            ($rx:expr, $job:expr) => {
                match $rx.try_recv() {
                    Ok(r) => r,
                    Err(mpsc::TryRecvError::Empty) => {
                        self.job = Some($job);
                        return;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => Err("interrompu".to_owned()),
                }
            };
        }
        match job {
            Job::Check { manual, repair, rx } => {
                let r = take!(rx, Job::Check { manual, repair, rx });
                self.checked(r, manual, repair);
            }
            Job::Install { rx, progress, repair } => {
                let r = take!(rx, Job::Install { rx, progress, repair });
                match r {
                    Ok(false) => {
                        self.shown =
                            msg("Vérifier l'intégrité du fichier", "Aucun fichier endommagé : le programme est intact.")
                    }
                    Ok(true) => {
                        log::info!("Update installed, restarting");
                        if self.restart
                            && let Some(exe) = &self.exe
                        {
                            match std::process::Command::new(exe).spawn() {
                                Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                                Err(e) => self.shown = msg("Impossible de démarrer la mise à jour", e.to_string()),
                            }
                        } else {
                            self.shown = msg("Mise à jour installée", "Le nouveau programme est en place.");
                        }
                    }
                    Err(e) => {
                        let title = if repair {
                            "Vérifier l'intégrité du fichier"
                        } else {
                            "Impossible de démarrer la mise à jour"
                        };
                        self.shown = msg(title, e);
                    }
                }
            }
            Job::News { manual, rx } => {
                let r = take!(rx, Job::News { manual, rx });
                match r {
                    Ok(list) => {
                        let rel = of_version(&list, &self.current).cloned();
                        if manual || rel.is_some() {
                            self.shown = Some(Shown::News(rel));
                        }
                    }
                    Err(e) if manual => self.shown = msg("Nouveautés", e),
                    Err(e) => log::warn!("What's new check failed: {e}"),
                }
            }
            Job::Notes { rx } => {
                let r = take!(rx, Job::Notes { rx });
                let page = r
                    .ok()
                    .and_then(|l| of_version(&l, &self.current).map(|r| r.page.clone()))
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| RELEASES_PAGE.to_owned());
                ctx.open_url(egui::OpenUrl::new_tab(page));
            }
        }
    }

    /// Fin d'`AutoUpdateThread`.
    fn checked(&mut self, r: Result<Vec<Release>, String>, manual: bool, repair: bool) {
        let list = match r {
            Ok(l) => l,
            Err(e) => {
                log::warn!("Update check failed: {e}");
                if manual || repair {
                    self.shown = msg("Rechercher des mises à jour", format!("La recherche a échoué :\n\n{e}"));
                }
                return;
            }
        };
        let newer = newer(&list, &self.current).cloned();
        if repair {
            self.shown = if newer.is_some() {
                msg(
                    "Vérification de l'intégrité indisponible",
                    "La vérification de l'intégrité des fichiers n'est possible que pour la dernière version disponible. \
                     Utilisez Aide → Rechercher des mises à jour pour vérifier et mettre à jour votre installation.",
                )
            } else {
                match of_version(&list, &self.current).filter(|r| r.asset.as_ref().is_some_and(|a| a.sha256.is_some()))
                {
                    Some(r) => Some(Shown::RepairConfirm { release: r.clone() }),
                    None => msg(
                        "Vérification de l'intégrité indisponible",
                        format!(
                            "Aucune version publiée ne correspond à ce programme ({}) : son intégrité ne peut pas être vérifiée.",
                            self.current
                        ),
                    ),
                }
            };
            return;
        }
        match newer {
            None if manual => {
                self.shown = msg("Aucune mise à jour disponible", "Aucune mise à jour n’est actuellement disponible")
            }
            None => {}
            Some(r) if !manual && self.state.skip == r.version.to_string() => {}
            Some(r) => self.shown = Some(Shown::Available { release: r, manual }),
        }
    }

    /// Fenêtres ouvertes ; à appeler à chaque image.
    pub fn show(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        if self.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if let Some(Job::Install { progress, .. }) = &self.job {
            let f = progress.fraction();
            egui::Modal::new(egui::Id::unique("maj-telechargement")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new("Mise à jour").font(medium(15.0)).color(TITLE()));
                ui.add_space(8.0);
                ui.label("Téléchargement et vérification du programme…");
                ui.add(egui::ProgressBar::new(f).show_percentage());
            });
            return;
        }
        let Some(shown) = self.shown.clone() else { return };
        let mut close = false;
        let mut act: Option<Action> = None;
        egui::Modal::new(egui::Id::unique("maj")).show(ctx, |ui| {
            ui.set_width(560.0);
            match &shown {
                Shown::Available { release, manual } => {
                    ui.label(RichText::new("Nouvelle mise à jour disponible").font(medium(15.0)).color(TITLE()));
                    ui.add_space(8.0);
                    ui.label(format!(
                        "Une nouvelle mise à jour est disponible : {} (version actuelle : {})",
                        release.version, self.current
                    ));
                    notes(ui, &release.notes);
                    ui.horizontal(|ui| {
                        let r = release.clone();
                        if ui
                            .add_enabled(release.asset.is_some(), egui::Button::new("Mettre à jour maintenant"))
                            .clicked()
                        {
                            act = Some(Box::new(move |u: &mut Self| u.install(&r, false)));
                            close = true;
                        }
                        if ui.button(if *manual { "Annuler" } else { "Me le rappeler ultérieurement" }).clicked() {
                            if !manual {
                                act = Some(Box::new(|u: &mut Self| {
                                    u.state.last_check = now();
                                    u.save();
                                }));
                            }
                            close = true;
                        }
                        if !manual && ui.button("Ignorer la version").clicked() {
                            let v = release.version.to_string();
                            act = Some(Box::new(move |u: &mut Self| {
                                u.state.skip = v;
                                u.save();
                            }));
                            close = true;
                        }
                        if ui.link("Voir la page de la version").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(&release.page));
                        }
                    });
                }
                Shown::RepairConfirm { release } => {
                    ui.label(RichText::new("Confirmer la vérification d'intégrité").font(medium(15.0)).color(TITLE()));
                    ui.add_space(8.0);
                    ui.label(
                        "La vérification d'intégrité va comparer ce programme à la version publiée et \
                         retélécharger le programme s'il est cassé ou modifié. Cela peut prendre un moment.\n\n\
                         Voulez-vous continuer ?",
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let r = release.clone();
                        if ui.button("Oui").clicked() {
                            act = Some(Box::new(move |u: &mut Self| u.install(&r, true)));
                            close = true;
                        }
                        if ui.button("Non").clicked() {
                            close = true;
                        }
                    });
                }
                Shown::News(rel) => {
                    ui.label(RichText::new("Nouveautés").font(medium(15.0)).color(TITLE()));
                    ui.add_space(8.0);
                    match rel {
                        Some(r) => {
                            ui.label(RichText::new(format!("Version {}", r.version)).color(ICON()));
                            notes(ui, &r.notes);
                            if ui.link("Voir la page de la version").clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(&r.page));
                            }
                        }
                        None => {
                            ui.label(format!("Aucune nouveauté n'a été publiée pour la version {}.", self.current));
                        }
                    }
                    ui.add_space(8.0);
                    if ui.button("Fermer").clicked() {
                        close = true;
                    }
                }
                Shown::Message { title, text } => {
                    ui.label(RichText::new(title).font(medium(15.0)).color(TITLE()));
                    ui.add_space(8.0);
                    ui.label(text);
                    ui.add_space(8.0);
                    if ui.button("OK").clicked() {
                        close = true;
                    }
                }
            }
        });
        if close {
            self.shown = None;
        }
        if let Some(f) = act {
            f(self);
        }
    }
}

/// Suite d'un bouton, appliquée après la fenêtre.
type Action = Box<dyn FnOnce(&mut Updater)>;

/// Notes d'une version, dans un cadre qui défile.
fn notes(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    egui::Frame::new().fill(WRAPPER()).inner_margin(8).show(ui, |ui| {
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            let t = if text.trim().is_empty() { "(pas de notes)" } else { text };
            ui.label(RichText::new(t).color(PARAGRAPH()));
        });
    });
    ui.add_space(8.0);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn release_json(tag: &str, url: &str, sha: &str, draft: bool) -> String {
        format!(
            r#"{{"tag_name":"{tag}","name":"{tag}","draft":{draft},"prerelease":false,"html_url":"https://github.com/x/releases/tag/{tag}",
            "body":"- Nouveauté A\r\n- Nouveauté B","assets":[
            {{"name":"notes.txt","browser_download_url":"{url}/notes.txt","size":3,"digest":null}},
            {{"name":"obs-rs-studio-{tag}.exe","browser_download_url":"{url}","size":11,"digest":"sha256:{sha}"}}]}}"#
        )
    }

    #[test]
    fn releases_triees_et_filtrees() {
        let json = format!(
            "[{},{},{},{}]",
            release_json("rust-v0.2.0", "http://h/a", "AB", false),
            release_json("rust-v0.10.0", "http://h/b", "cd", false),
            release_json("rust-v0.11.0", "http://h/c", "ef", true),
            release_json("31.0.0", "http://h/d", "01", false),
        );
        let list = parse_releases(&json).unwrap();
        assert_eq!(list.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(), ["rust-v0.10.0", "rust-v0.2.0"]);
        let a = list[1].asset.as_ref().unwrap();
        assert_eq!((a.name.as_str(), a.sha256.as_deref(), a.size), ("obs-rs-studio-rust-v0.2.0.exe", Some("ab"), 11));
        assert_eq!(list[1].notes, "- Nouveauté A\n- Nouveauté B");
        assert_eq!(newer(&list, &Version::new(0, 2, 0)).map(|r| r.tag.as_str()), Some("rust-v0.10.0"));
        assert_eq!(newer(&list, &Version::new(0, 10, 0)), None);
        assert_eq!(of_version(&list, &Version::new(0, 2, 0)).map(|r| r.tag.as_str()), Some("rust-v0.2.0"));
        assert_eq!(parse_releases("[]").unwrap(), []);
    }

    #[test]
    fn verification_au_demarrage_comme_obs() {
        let v = Version::new(0, 2, 0);
        let mut s = UpdateState { last_check: 1_000, skip: String::new(), last_version: "0.2.0".into() };
        assert_eq!(startup(&mut s, true, 1_000 + 3600, &v), Startup { check: false, news: false });
        assert!(startup(&mut s, true, 1_000 + UPDATE_CHECK_INTERVAL + 1, &v).check);
        assert!(!startup(&mut s, false, 1_000 + UPDATE_CHECK_INTERVAL + 1, &v).check);
        // Mise à jour : attente remise à zéro et nouveautés une fois.
        let mut s = UpdateState { last_check: 1_000, skip: String::new(), last_version: "0.1.0".into() };
        assert_eq!(startup(&mut s, true, 1_700_000_000, &v), Startup { check: true, news: true });
        assert_eq!((s.last_check, s.last_version.as_str()), (0, "0.2.0"));
        // Premier lancement : pas de nouveautés.
        let mut s = UpdateState::default();
        assert!(!startup(&mut s, true, 2_000, &v).news);
    }

    #[test]
    fn etat_enregistre() {
        let d = std::env::temp_dir().join(format!("obs-rs-maj-{}", std::process::id()));
        let s = UpdateState { last_check: 42, skip: "0.3.0".into(), last_version: "0.2.0".into() };
        s.save(&d).unwrap();
        assert_eq!(UpdateState::load(&d), s);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Serveur local : une réponse par connexion, d'après le chemin.
    pub(crate) fn serve(routes: Vec<(String, Vec<u8>)>, count: usize) -> String {
        serve_with(|_| routes, count)
    }

    /// Comme `serve`, les réponses construites avec l'adresse du serveur.
    pub(crate) fn serve_with(routes: impl FnOnce(&str) -> Vec<(String, Vec<u8>)>, count: usize) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let routes = routes(&base);
        std::thread::spawn(move || {
            for _ in 0..count {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_owned();
                match routes.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => {
                        let _ =
                            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = s.write_all(body);
                    }
                    None => {
                        let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            }
        });
        base
    }

    #[test]
    fn telechargement_verifie_puis_installe() {
        let d = std::env::temp_dir().join(format!("obs-rs-maj-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let content = b"nouveau exe".to_vec();
        let sha: String = Sha256::digest(&content).iter().map(|b| format!("{b:02x}")).collect();
        let base = serve(vec![("/obs.exe".into(), content.clone())], 2);
        let exe = d.join("obs-rs-studio.exe");
        std::fs::write(&exe, b"ancien").unwrap();
        // Mauvaise empreinte : refusé et effacé.
        let bad = Asset { name: "obs.exe".into(), url: format!("{base}/obs.exe"), size: 11, sha256: Some("00".into()) };
        let done = AtomicU64::new(0);
        assert!(download(&bad, &new_path(&exe), &done).is_err());
        assert!(!new_path(&exe).exists());
        let good = Asset { sha256: Some(sha.clone()), ..bad };
        let done = AtomicU64::new(0);
        download(&good, &new_path(&exe), &done).unwrap();
        assert_eq!(done.load(Ordering::Relaxed), 11);
        install(&new_path(&exe), &exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), content);
        assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"ancien");
        assert_eq!(sha256_file(&exe).unwrap(), sha);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Vrai service : la liste des releases du dépôt se lit (lancé à la
    /// main, il passe par Internet).
    #[test]
    #[ignore]
    fn releases_du_depot() {
        let list = fetch(RELEASES_API).unwrap();
        for r in &list {
            assert!(r.tag.starts_with(TAG_PREFIX));
        }
    }
}
