//! Menu Aide d'OBS : portail d'aide, site, serveur Discord, fichiers
//! journaux et rapports d'erreurs (dossiers d'OBS), visionneuse du dernier
//! journal et fenêtre « À propos » (version, auteurs, licence). L'envoi des
//! journaux en ligne n'est pas repris : il publie des fichiers sur Internet.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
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

/// Dossier des journaux d'OBS (`obs-studio/logs`).
pub fn logs_dir(dir: &Path) -> PathBuf {
    dir.join("logs")
}

/// Dossier des rapports d'erreurs d'OBS (`obs-studio/crashes`).
pub fn crashes_dir(dir: &Path) -> PathBuf {
    dir.join("crashes")
}

/// Journal le plus récent : OBS les nomme « AAAA-MM-JJ HH-MM-SS.txt »,
/// l'ordre des noms est celui des dates.
pub fn latest_log(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(logs_dir(dir))
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("txt")) && p.is_file())
        .max_by(|a, b| a.file_name().cmp(&b.file_name()))
}

/// Ouvre un dossier dans l'explorateur.
pub fn open_folder(path: &Path) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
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
        let dir = self.dir.clone();
        ui.menu_button(format!("{}  Fichiers journaux", icon::FILE_TEXT), |ui| {
            let logs = dir.as_deref().map(logs_dir).filter(|d| d.is_dir());
            if ui.add_enabled(logs.is_some(), egui::Button::new("Afficher les fichiers de log")).clicked()
                && let Some(d) = &logs
            {
                open_folder(d);
            }
            let last = dir.as_deref().and_then(latest_log);
            if ui.add_enabled(last.is_some(), egui::Button::new("Voir le dernier journal")).clicked()
                && let Some(p) = last
            {
                self.log_view = Some(LogView::open(p));
            }
        });
        ui.menu_button(format!("{}  Rapports d'erreurs", icon::BUG), |ui| {
            let crashes = dir.as_deref().map(crashes_dir).filter(|d| d.is_dir());
            if ui.add_enabled(crashes.is_some(), egui::Button::new("Montrer les rapports d'erreur")).clicked()
                && let Some(d) = &crashes
            {
                open_folder(d);
            }
        });
        ui.separator();
        if ui.button(format!("{}  À propos", icon::INFO)).clicked() {
            self.about = Some(AboutTab::Authors);
        }
    }

    /// Fenêtres du menu Aide : « À propos » et « Voir les logs ».
    pub(crate) fn help_windows(&mut self, ctx: &egui::Context) {
        if let Some(tab) = self.about.as_mut() {
            let mut open = true;
            egui::Window::new("À propos")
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
            egui::Window::new("Voir les logs")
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
    fn dernier_journal_par_date_du_nom() {
        let d = std::env::temp_dir().join(format!("obs-rs-logs-{}", std::process::id()));
        let logs = logs_dir(&d);
        std::fs::create_dir_all(&logs).unwrap();
        assert_eq!(latest_log(&d), None);
        for n in ["2026-11-30 09-00-00.txt", "2026-12-04 21-15-02.txt", "2026-12-01 10-00-00.txt", "notes.md"] {
            std::fs::write(logs.join(n), "x").unwrap();
        }
        assert_eq!(latest_log(&d).unwrap().file_name().unwrap(), "2026-12-04 21-15-02.txt");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn textes_de_la_fenetre_a_propos() {
        assert!(AUTHORS.contains("Contributors"));
        assert!(LICENSE.contains("GNU GENERAL PUBLIC LICENSE"));
    }
}
