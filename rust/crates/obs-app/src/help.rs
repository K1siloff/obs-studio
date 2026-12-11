//! Menu Aide d'OBS : portail d'aide, site, serveur Discord, fichiers
//! journaux (dossier, envoi du journal actuel ou précédent, visionneuse du
//! journal actuel), rapports d'erreurs (dossier, envoi du dernier rapport)
//! et fenêtre « À propos » (version, auteurs, licence). Les journaux et
//! rapports sont ceux de ce programme (`journal.rs`).

use crate::App;
use crate::journal::{self, LogKind};
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Instant, SystemTime};

pub const HELP_PORTAL: &str = "https://obsproject.com/help";
pub const WEBSITE: &str = "https://obsproject.com";
pub const DISCORD: &str = "https://obsproject.com/discord";
const DONATE: &str = "https://obsproject.com/contribute";
const GET_INVOLVED: &str = "https://obsproject.com/developer-contributing";

const AUTHORS: &str = include_str!("../../../../AUTHORS");
const LICENSE: &str = include_str!("../../../../COPYING");

/// Onglet de la fenêtre « À propos ».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AboutTab {
    Authors,
    License,
}

/// Fenêtre « Voir les logs » : le journal le plus récent d'OBS, relu quand
/// il change (OBS peut tourner en même temps et y écrire).
pub struct LogView {
    pub path: PathBuf,
    lines: Vec<String>,
    stamp: Option<(u64, SystemTime)>,
    checked: Instant,
}

impl LogView {
    pub fn open(path: PathBuf) -> Self {
        let mut v = Self { path, lines: Vec::new(), stamp: None, checked: Instant::now() };
        v.reload();
        v
    }

    fn reload(&mut self) {
        let meta = std::fs::metadata(&self.path).ok();
        let stamp = meta.and_then(|m| Some((m.len(), m.modified().ok()?)));
        if stamp.is_some() && stamp == self.stamp {
            return;
        }
        self.stamp = stamp;
        let bytes = std::fs::read(&self.path).unwrap_or_default();
        self.lines = String::from_utf8_lossy(&bytes).lines().map(str::to_owned).collect();
    }
}

/// Page de `LogUploadDialog`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Page {
    Start,
    Success(String),
    Error(String),
}

/// `LogUploadDialog` : confirmation, envoi en arrière-plan, puis adresse
/// (copier, analyser) ou erreur (réessayer).
pub struct UploadDialog {
    kind: LogKind,
    page: Page,
    /// Fichier envoyé (journal actuel ou précédent).
    file: Option<PathBuf>,
    /// Dossier de l'application (rapports et leur adresse).
    base: Option<PathBuf>,
    endpoint: String,
    rx: Option<mpsc::Receiver<Result<String, String>>>,
    started: Option<Instant>,
}

impl UploadDialog {
    pub fn new(kind: LogKind, file: Option<PathBuf>, base: Option<PathBuf>, endpoint: &str) -> Self {
        let mut d =
            Self { kind, page: Page::Start, file, base, endpoint: endpoint.to_owned(), rx: None, started: None };
        // `getLogFileState` : rapport déjà envoyé, son adresse revient
        // tout de suite.
        if kind == LogKind::Crash
            && let Some(b) = &d.base
            && journal::CrashState::default().refresh(b) != Some(true)
        {
            d.start();
        }
        d
    }

    /// Fenêtre du menu : fichiers et service de ce programme.
    fn open(kind: LogKind, j: Option<&journal::Journal>) -> Self {
        let file = match kind {
            LogKind::Current => j.and_then(|j| j.current_path()),
            LogKind::Last => j.and_then(|j| j.last_path()),
            LogKind::Crash => None,
        };
        Self::new(kind, file, j.map(|j| j.base.clone()), journal::UPLOAD_URL)
    }

    /// Service d'envoi (faux serveur des tests).
    #[cfg(test)]
    pub fn set_endpoint(&mut self, url: &str) {
        self.endpoint = url.to_owned();
    }

    #[cfg(test)]
    pub fn page_url(&self) -> Option<&str> {
        match &self.page {
            Page::Success(u) => Some(u),
            _ => None,
        }
    }

    /// `startLogUpload`
    fn start(&mut self) {
        let (tx, rx) = mpsc::channel();
        let (kind, file, base, url) = (self.kind, self.file.clone(), self.base.clone(), self.endpoint.clone());
        std::thread::spawn(move || {
            let r = match kind {
                LogKind::Crash => match base {
                    Some(b) => journal::upload_crash(&b, &url),
                    None => Err("Aucun fichier à téléverser n'a été trouvé ou le fichier était vide.".into()),
                },
                _ => journal::read_log(file.as_deref()).and_then(|content| {
                    journal::upload(&url, journal::upload_body(kind, &content, &chrono::Local::now()))
                }),
            };
            let _ = tx.send(r);
        });
        self.rx = Some(rx);
        self.started = Some(Instant::now());
    }

    fn busy(&self) -> bool {
        self.rx.is_some()
    }

    /// `handleUploadSuccess` / `handleUploadFailure`.
    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("envoi interrompu".into()),
        };
        self.rx = None;
        self.started = None;
        self.page = match r {
            Ok(url) => Page::Success(url),
            Err(e) => Page::Error(e),
        };
    }

    /// Fenêtre modale d'OBS ; faux quand elle se ferme.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        self.poll();
        if self.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let mut keep = true;
        let mut retry = false;
        crate::fenetre::Modal::new(egui::Id::unique("envoi-journal")).show(ctx, |ui| {
            ui.set_width(520.0);
            crate::fenetre::heading(ui, "Téléversement du fichier journal d'OBS Studio", 15.0);
            ui.add_space(10.0);
            match self.page.clone() {
                Page::Start => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label("Veuillez lire la ");
                        ui.hyperlink_to("politique de confidentialité", journal::PRIVACY_URL);
                        ui.label(
                            " et sa section concernant les téléversements de fichiers avant de procéder à tout téléversement.",
                        );
                    });
                    ui.add_space(10.0);
                    // Texte d'attente après une seconde (`uploadStatusTimer_`).
                    let waiting = self.started.is_some_and(|t| t.elapsed().as_secs_f32() >= 1.0);
                    ui.horizontal(|ui| {
                        if waiting {
                            ui.spinner();
                            ui.label(
                                RichText::new("Téléversement du fichier journal en cours. Veuillez patienter...")
                                    .color(ICON()),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if crate::fenetre::cancel(ui, "Annuler") {
                                keep = false;
                            }
                            if ui.add_enabled(!self.busy(), egui::Button::new("Téléverser")).clicked() {
                                retry = true;
                            }
                        });
                    });
                }
                Page::Success(url) => {
                    ui.label(if self.kind == LogKind::Crash {
                        "Votre rapport de plantage a été téléversé. Vous pouvez à présent partager l'URL à des fins de débogage."
                    } else {
                        "Votre fichier journal a été téléversé. Vous pouvez à présent partager l'URL à des fins de débogage ou d'assistance."
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let mut text = url.clone();
                        ui.add(egui::TextEdit::singleline(&mut text).desired_width(260.0).interactive(true));
                        if ui.button(format!("{}  Copier l'URL du journal", icon::COPY)).clicked() {
                            ui.ctx().copy_text(url.clone());
                        }
                        if self.kind != LogKind::Crash
                            && ui.button(format!("{}  Analyser le fichier journal", icon::MAGNIFYING_GLASS)).clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(analyzer_url(&url)));
                        }
                    });
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::fenetre::cancel(ui, "Fermer") {
                            keep = false;
                        }
                    });
                }
                Page::Error(e) => {
                    ui.label(format!("Une erreur est survenue lors de la tentative de téléversement du fichier :\n\n{e}"));
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::fenetre::cancel(ui, "Fermer") {
                            keep = false;
                        }
                        if ui.add_enabled(!self.busy(), egui::Button::new("Réessayer")).clicked() {
                            retry = true;
                        }
                    });
                }
            }
        });
        if retry {
            self.start();
        }
        keep
    }
}

/// `openAnalyzeURL` : `log_url` encodé dans l'adresse de l'analyseur.
pub fn analyzer_url(log: &str) -> String {
    let mut q = String::new();
    for b in log.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            q.push(b as char);
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{}?log_url={q}", journal::ANALYZER_URL)
}

/// Ouvre un dossier dans l'explorateur.
pub fn open_folder(path: &Path) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

/// Montre un fichier, choisi, dans l'explorateur.
pub fn show_file(path: &Path) {
    let _ = std::process::Command::new("explorer").arg("/select,").arg(path).spawn();
}

/// Texte affiché ligne par ligne, seules les lignes visibles sont posées.
fn text_rows(ui: &mut egui::Ui, id: &str, lines: &[&str], bottom: bool) {
    let font = egui::FontId::monospace(12.0);
    let row = ui.fonts_mut(|f| f.row_height(&font));
    egui::ScrollArea::both().id_salt(id).auto_shrink(false).stick_to_bottom(bottom).show_rows(
        ui,
        row,
        lines.len(),
        |ui, range| {
            for l in &lines[range] {
                ui.add(egui::Label::new(RichText::new(*l).font(font.clone()).color(PARAGRAPH())).extend());
            }
        },
    );
}

fn link(ui: &mut egui::Ui, glyph: &str, label: &str, url: &str) {
    let r = ui.add(egui::Button::new(RichText::new(format!("{glyph}  {label}")).color(ACCENT_LIGHT())).frame(false));
    if r.on_hover_text(url).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

impl App {
    /// Menu « Aide », dans l'ordre d'OBS.
    pub(crate) fn help_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(260.0);
        for (glyph, label, url) in [
            (icon::LIFEBUOY, "Portail d'aide", HELP_PORTAL),
            (icon::GLOBE, "Consulter le site Web", WEBSITE),
            (icon::DISCORD_LOGO, "Rejoindre le serveur Discord", DISCORD),
        ] {
            if ui.button(format!("{glyph}  {label}")).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
        ui.separator();
        let j = self.journal.clone();
        let j = j.as_ref();
        // `menuLogFiles->setEnabled(false)` le temps d'un envoi.
        let idle = self.log_upload.is_none();
        ui.add_enabled_ui(idle, |ui| {
            ui.menu_button(format!("{}  Fichiers journaux", icon::FILE_TEXT), |ui| {
                if ui.add_enabled(j.is_some(), egui::Button::new("Afficher les fichiers de log")).clicked()
                    && let Some(j) = j
                {
                    open_folder(&j.logs());
                }
                if ui.add_enabled(j.is_some(), egui::Button::new("Mettre en ligne le fichier journal actuel")).clicked()
                {
                    self.log_upload = Some(UploadDialog::open(LogKind::Current, j));
                }
                if ui.add_enabled(j.is_some(), egui::Button::new("Envoyer le fichier journal précédent")).clicked() {
                    self.log_upload = Some(UploadDialog::open(LogKind::Last, j));
                }
                let current = j.and_then(|j| j.current_path());
                if ui.add_enabled(current.is_some(), egui::Button::new("Voir le journal actuel")).clicked()
                    && let Some(p) = current
                {
                    self.log_view = Some(LogView::open(p));
                }
            });
        });
        ui.menu_button(format!("{}  Rapports d'erreurs", icon::BUG), |ui| {
            if ui.add_enabled(j.is_some(), egui::Button::new("Montrer les rapports d'erreur")).clicked()
                && let Some(j) = j
            {
                let d = j.crashes();
                let _ = std::fs::create_dir_all(&d);
                open_folder(&d);
            }
            if ui.add_enabled(j.is_some(), egui::Button::new("Envoyer le rapport de plantage précédent")).clicked() {
                self.log_upload = Some(UploadDialog::open(LogKind::Crash, j));
            }
        });
        ui.separator();
        // Mises à jour du programme (releases `rust-v…` de son dépôt).
        let idle = !self.updater.busy();
        if ui
            .add_enabled(idle, egui::Button::new(format!("{}  Vérifier l'intégrité du fichier", icon::SHIELD_CHECK)))
            .clicked()
        {
            self.updater.check(false, true);
        }
        if ui
            .add_enabled(idle, egui::Button::new(format!("{}  Rechercher des mises à jour", icon::ARROWS_CLOCKWISE)))
            .clicked()
        {
            self.updater.check(true, false);
        }
        // `actionRestartSafe`
        let label = if self.safe_mode { "Redémarrer normalement" } else { "Redémarrer en mode sans échec" };
        if ui.button(format!("{}  {label}", icon::ARROW_COUNTER_CLOCKWISE)).clicked() {
            self.restart_ask = true;
        }
        ui.separator();
        if ui.add_enabled(idle, egui::Button::new(format!("{}  Nouveautés", icon::SPARKLE))).clicked() {
            self.updater.news();
        }
        if ui.add_enabled(idle, egui::Button::new(format!("{}  Notes de version", icon::NOTE))).clicked() {
            self.updater.release_notes();
        }
        if ui.button(format!("{}  À propos", icon::INFO)).clicked() {
            self.about = Some(AboutTab::Authors);
        }
    }

    /// Fenêtres du menu Aide : « À propos », « Voir les logs » et envoi.
    pub(crate) fn help_windows(&mut self, ctx: &egui::Context) {
        self.updater.show(ctx);
        // Envoi du rapport de plantage accepté dans la question du
        // démarrage : il part tout de suite.
        if !self.test && self.log_upload.is_none() && crate::safe_mode::take_send_report() {
            let mut d = UploadDialog::open(LogKind::Crash, self.journal.as_ref());
            if d.page == Page::Start {
                d.start();
            }
            self.log_upload = Some(d);
        }
        // `on_actionRestartSafe_triggered` : Oui ferme la fenêtre, le
        // programme se relance dans l'autre mode.
        if self.restart_ask {
            let msg = if self.safe_mode {
                "Souhaitez-vous redémarrer OBS normalement ?"
            } else {
                "Souhaitez-vous redémarrer OBS en mode sans échec (plugins tiers, scripts et WebSockets désactivés) ?"
            };
            if let Some(yes) = crate::stream_checks::question(ctx, "Redémarrage", msg) {
                self.restart_ask = false;
                if yes {
                    self.relaunch = Some(!self.safe_mode);
                    if !self.test {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }
        if let Some(d) = self.log_upload.as_mut()
            && !d.show(ctx)
        {
            self.log_upload = None;
        }
        if let Some(tab) = self.about.as_mut() {
            let mut open = true;
            crate::fenetre::Window::new("À propos")
                .id(egui::Id::unique("a-propos"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([620.0, 520.0])
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .show(ctx, |ui| {
                    ui.label(RichText::new("OBS Studio").font(medium(22.0)).color(TITLE()));
                    ui.label(
                        RichText::new(format!("Réécriture en Rust {} (64 bit)", env!("CARGO_PKG_VERSION"))).color(ICON()),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        "OBS Studio est un logiciel libre et open source d'enregistrement vidéo et de diffusion en direct.",
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Soutenir le projet OBS").color(TITLE()));
                        link(ui, icon::HEART, "Faire un don", DONATE);
                        link(ui, icon::HANDSHAKE, "Contribuer", GET_INVOLVED);
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.selectable_value(tab, AboutTab::Authors, format!("{}  Auteurs", icon::USERS));
                        ui.selectable_value(tab, AboutTab::License, format!("{}  Licence", icon::SCALES));
                    });
                    ui.separator();
                    let text = if *tab == AboutTab::Authors { AUTHORS } else { LICENSE };
                    let lines: Vec<&str> = text.lines().collect();
                    let id = if *tab == AboutTab::Authors { "a-propos-auteurs" } else { "a-propos-licence" };
                    text_rows(ui, id, &lines, false);
                });
            if !open {
                self.about = None;
            }
        }
        if let Some(v) = self.log_view.as_mut() {
            if v.checked.elapsed().as_secs_f32() >= 1.0 {
                v.checked = Instant::now();
                v.reload();
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
            let mut open = true;
            let mut close = false;
            let name = v.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            crate::fenetre::Window::new("Voir les logs")
                .id(egui::Id::unique("voir-les-logs"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([760.0, 520.0])
                .default_pos(ctx.content_rect().center())
                .pivot(egui::Align2::CENTER_CENTER)
                .show(ctx, |ui| {
                    ui.label(RichText::new(format!("{}  {name}", icon::FILE_TEXT)).color(ICON()));
                    let lines: Vec<&str> = v.lines.iter().map(String::as_str).collect();
                    egui::Frame::new().fill(WRAPPER()).inner_margin(6).show(ui, |ui| {
                        ui.set_max_height(ui.available_height() - 40.0);
                        text_rows(ui, "journal", &lines, true);
                    });
                    ui.add_space(6.0);
                    egui::Sides::new().show(
                        ui,
                        |ui| {
                            if ui.button(format!("{}  Ouvrir le fichier", icon::ARROW_SQUARE_OUT)).clicked() {
                                let _ = std::process::Command::new("explorer").arg(&v.path).spawn();
                            }
                        },
                        |ui| {
                            if ui.button("Fermer").clicked() {
                                close = true;
                            }
                        },
                    );
                });
            if !open || close {
                self.log_view = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresse_de_l_analyseur() {
        assert_eq!(
            analyzer_url("https://obsproject.com/logs/a b"),
            "https://obsproject.com/tools/analyzer?log_url=https%3A%2F%2Fobsproject.com%2Flogs%2Fa%20b"
        );
    }

    #[test]
    fn textes_de_la_fenetre_a_propos() {
        assert!(AUTHORS.contains("Contributors"));
        assert!(LICENSE.contains("GNU GENERAL PUBLIC LICENSE"));
    }
}
