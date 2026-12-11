//! Page « Enregistrements », comme celle de Streamlabs Desktop, en mieux :
//! les vidéos du dossier d'enregistrement avec leur vignette, leur durée et
//! leur taille. On les lit, les renomme, les convertit, les envoie aux
//! Moments forts ou à la corbeille.

use crate::App;
use crate::markers::{self, Mark};
use crate::pages::page_title;
use crate::theme::*;
use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke, Vec2};
use egui_phosphor::regular as icon;
use obs_platform::encode::{MediaFrame, MediaReader};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::SystemTime;

/// Les vidéos que les sorties écrivent.
const EXTENSIONS: &[&str] = &["mp4", "mkv", "mov", "flv", "ts", "m4v", "webm", "avi", "m2ts"];
const THUMB: Vec2 = Vec2::new(144.0, 81.0);

/// Une vidéo du dossier.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub path: PathBuf,
    pub bytes: u64,
    pub when: SystemTime,
}

impl Entry {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

/// Les vidéos d'un dossier (sans ses sous-dossiers), les plus récentes en
/// premier.
pub(crate) fn list(dir: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<Entry> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let ext = path.extension()?.to_string_lossy().to_lowercase();
            let m = e.metadata().ok()?;
            (m.is_file() && EXTENSIONS.contains(&ext.as_str())).then(|| Entry {
                path,
                bytes: m.len(),
                when: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            })
        })
        .collect();
    v.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.path.cmp(&b.path)));
    v
}

/// « 1,4 Go », « 320 Mo », « 12 Ko ».
fn size_text(b: u64) -> String {
    let (v, unit) = match b {
        b if b >= 1 << 30 => (b as f64 / (1u64 << 30) as f64, "Go"),
        b if b >= 1 << 20 => (b as f64 / (1u64 << 20) as f64, "Mo"),
        b => (b as f64 / 1024.0, "Ko"),
    };
    let t = if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") };
    format!("{} {unit}", t.replace('.', ","))
}

fn clock(secs: f64) -> String {
    let t = secs.round() as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

fn date_text(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(t).format("%d/%m/%Y à %H:%M").to_string()
}

/// Nom gardé sans extension, sans caractère que Windows refuse.
pub(crate) fn clean_name(s: &str) -> String {
    let t: String = s
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control())
        .collect();
    t.trim().trim_end_matches('.').to_owned()
}

/// Durée et vignette d'une vidéo, lues en arrière-plan.
struct Info {
    duration: f64,
    image: Option<egui::ColorImage>,
}

#[derive(Default)]
pub(crate) struct Recordings {
    dir: Option<PathBuf>,
    entries: Vec<Entry>,
    search: String,
    /// Vidéos déjà lues ; `None` pendant la lecture.
    infos: HashMap<PathBuf, Option<(f64, Option<egui::TextureHandle>)>>,
    reading: Option<(PathBuf, Receiver<Info>)>,
    /// Vidéo en cours de changement de nom.
    renaming: Option<(PathBuf, String)>,
    /// Vidéo à mettre à la corbeille, après la question.
    trash: Option<PathBuf>,
    error: Option<String>,
    /// Repères des vidéos qui en ont.
    marks: HashMap<PathBuf, Vec<Mark>>,
    /// Vidéo dont les repères sont montrés.
    shown_marks: Option<PathBuf>,
}

enum Act {
    Play(PathBuf),
    Show(PathBuf),
    Clip(PathBuf),
    Remux(PathBuf),
    Rename(PathBuf),
    Trash(PathBuf),
    /// Montre ou cache les repères.
    Marks(PathBuf),
    /// Chapitres pour YouTube, dans le presse-papiers.
    YouTube(PathBuf),
    /// Marqueurs pour DaVinci Resolve, dans un fichier.
    Edl(PathBuf),
}

impl Recordings {
    /// Relit le dossier à la prochaine image.
    pub fn refresh(&mut self) {
        self.dir = None;
    }

    fn load(&mut self, dir: &Path) {
        if self.dir.as_deref() == Some(dir) {
            return;
        }
        self.dir = Some(dir.to_owned());
        self.entries = list(dir);
        self.infos.retain(|p, _| self.entries.iter().any(|e| &e.path == p));
        self.marks = self
            .entries
            .iter()
            .map(|e| (e.path.clone(), markers::read(&e.path)))
            .filter(|(_, m)| !m.is_empty())
            .collect();
    }

    /// Lit une vidéo à la fois : sa durée et une image du début.
    fn read_next(&mut self, ctx: &egui::Context, bin: Option<&Path>) {
        if let Some((path, rx)) = &self.reading {
            match rx.try_recv() {
                Ok(i) => {
                    let tex = i.image.map(|im| ctx.load_texture("enregistrement", im, egui::TextureOptions::LINEAR));
                    self.infos.insert(path.clone(), Some((i.duration, tex)));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => {
                    self.infos.insert(path.clone(), Some((0.0, None)));
                }
            }
            self.reading = None;
        }
        let Some(bin) = bin.map(Path::to_owned) else { return };
        let Some(e) = self.entries.iter().find(|e| !self.infos.contains_key(&e.path)) else { return };
        let path = e.path.clone();
        self.infos.insert(path.clone(), None);
        let (tx, rx) = channel();
        self.reading = Some((path.clone(), rx));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut info = Info { duration: 0.0, image: None };
            if let Ok(mut r) = MediaReader::open(&bin, &path.to_string_lossy(), "", "", None) {
                info.duration = r.duration_us().max(0) as f64 / 1e6;
                for _ in 0..600 {
                    match r.next(true) {
                        Some(MediaFrame::Video { width, height, rgba, .. }) => {
                            info.image = Some(crate::highlights::thumb(width, height, &rgba));
                            break;
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
            }
            let _ = tx.send(info);
            ctx.request_repaint();
        });
    }
}

impl App {
    pub(crate) fn recordings_page(&mut self, ui: &mut egui::Ui) {
        let Some(dir) = self.profile.as_ref().and_then(|p| p.rec_path.clone()) else {
            page_title(ui, "Enregistrements", "Toutes vos vidéos, à portée de clic.");
            ui.label(RichText::new("Le dossier d'enregistrement n'est pas réglé (Paramètres > Sortie).").color(ICON()));
            return;
        };
        // Un enregistrement qui commence ou se termine change la liste.
        let recording = self.recording_active();
        if std::mem::replace(&mut self.was_recording, recording) != recording {
            self.recordings.refresh();
        }
        self.recordings.load(&dir);
        let ctx = ui.ctx().clone();
        self.recordings.read_next(&ctx, crate::replay::bin_dir().as_deref());
        let mut act = None;
        let mut renamed = None;
        let names = &mut self.markers;
        let r = &mut self.recordings;
        page_title(ui, "Enregistrements", "Toutes vos vidéos, à portée de clic.");
        ui.horizontal(|ui| {
            let f = egui::TextEdit::singleline(&mut r.search).hint_text("Rechercher une vidéo").desired_width(260.0);
            ui.add(f).widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Rechercher une vidéo"));
            if ui.button(format!("{}  Actualiser", icon::ARROWS_CLOCKWISE)).clicked() {
                r.dir = None;
            }
            if ui.button(format!("{}  Ouvrir le dossier", icon::FOLDER_OPEN)).clicked() {
                crate::help::open_folder(&dir);
            }
            names_menu(ui, names);
            let total: u64 = r.entries.iter().map(|e| e.bytes).sum();
            let n = r.entries.len();
            let s = if n > 1 { "s" } else { "" };
            ui.label(RichText::new(format!("{n} vidéo{s} · {}", size_text(total))).color(ICON()));
        });
        if let Some(e) = &r.error {
            ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(WARNING()));
        }
        ui.add_space(10.0);
        let wanted = r.search.to_lowercase();
        let shown: Vec<Entry> = r
            .entries
            .iter()
            .filter(|e| wanted.is_empty() || e.name().to_lowercase().contains(&wanted))
            .cloned()
            .collect();
        if shown.is_empty() {
            let t = if r.entries.is_empty() {
                "Aucune vidéo dans le dossier d'enregistrement pour l'instant."
            } else {
                "Aucune vidéo ne correspond à cette recherche."
            };
            ui.label(RichText::new(t).color(ICON()));
        }
        egui::ScrollArea::vertical().id_salt("enregistrements").auto_shrink(false).show(ui, |ui| {
            for e in &shown {
                let info = r.infos.get(&e.path).and_then(Option::as_ref);
                let marks = r.marks.get(&e.path).map_or(&[][..], Vec::as_slice);
                let open = r.shown_marks.as_ref() == Some(&e.path);
                let editing = r.renaming.as_ref().is_some_and(|(p, _)| *p == e.path);
                let id = egui::Id::unique("enregistrement").with(&e.path);
                let before = ui.ctx().read_response(id).is_some_and(|r| r.contains_pointer());
                let h = fade(ui.ctx(), id.with("survol"), before, HOVER_TIME);
                let frame = egui::Frame::new()
                    .fill(mix(SECTION(), HOVER_BG(), h * 0.55))
                    .stroke(Stroke::new(1.0, mix(BORDER(), HOVER_EDGE(), h)))
                    .corner_radius(8.0)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (rect, play) = ui.allocate_exact_size(THUMB, egui::Sense::click());
                            ui.painter().rect_filled(rect, 6.0, Color32::BLACK);
                            match info.and_then(|(_, t)| t.as_ref()) {
                                Some(t) => {
                                    let s = t.resolution_vec2();
                                    let k = (THUMB.x / s.x).min(THUMB.y / s.y);
                                    let at = egui::Rect::from_center_size(rect.center(), s * k);
                                    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                                    ui.painter().image(t.id(), at, uv, Color32::WHITE);
                                }
                                None => {
                                    let f = egui::FontId::proportional(24.0);
                                    ui.painter().text(
                                        rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        icon::FILM_STRIP,
                                        f,
                                        ICON(),
                                    );
                                }
                            }
                            // Survol : la flèche de lecture par-dessus.
                            let name = e.name();
                            play.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Lire {name}"))
                            });
                            let t = fade(ui.ctx(), play.id.with("survol"), play.hovered(), HOVER_TIME);
                            if t > 0.0 {
                                let p = ui.painter();
                                p.rect_filled(rect, 6.0, Color32::from_black_alpha((120.0 * t) as u8));
                                p.circle_filled(rect.center(), 20.0, ACCENT().gamma_multiply(t));
                                let f = solid(20.0);
                                p.text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    egui_phosphor::fill::PLAY,
                                    f,
                                    Color32::WHITE.gamma_multiply(t),
                                );
                            }
                            if play.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                act = Some(Act::Play(e.path.clone()));
                            }
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.add_space(4.0);
                                if editing && let Some((path, text)) = &mut r.renaming {
                                    ui.horizontal(|ui| {
                                        let f = ui.add(egui::TextEdit::singleline(text).desired_width(360.0));
                                        f.widget_info(|| {
                                            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Nouveau nom")
                                        });
                                        let enter = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                        if ui.button("Renommer").clicked() || enter {
                                            renamed = Some(Some((path.clone(), clean_name(text))));
                                        }
                                        if ui.button("Annuler").clicked() {
                                            renamed = Some(None);
                                        }
                                    });
                                } else {
                                    let g = egui::translate::untranslated(|| {
                                        RichText::new(&name).font(medium(14.0)).color(TITLE())
                                    });
                                    ui.add(egui::Label::new(g).truncate());
                                }
                                let mut d = vec![date_text(e.when), size_text(e.bytes)];
                                if let Some((s, _)) = info
                                    && *s > 0.0
                                {
                                    d.insert(0, clock(*s));
                                }
                                ui.label(RichText::new(d.join("   ·   ")).color(ICON()));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut b = |ui: &mut egui::Ui, glyph: &str, tip: &str, make: fn(PathBuf) -> Act| {
                                    let r = ui.add(
                                        egui::Button::new(RichText::new(glyph).size(16.0)).min_size(Vec2::splat(32.0)),
                                    );
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{tip} : {name}"))
                                    });
                                    if r.on_hover_text(tip).clicked() {
                                        act = Some(make(e.path.clone()));
                                    }
                                };
                                b(ui, icon::TRASH, "Mettre à la corbeille", Act::Trash);
                                b(ui, icon::PENCIL_SIMPLE, "Renommer", Act::Rename);
                                if e.path.extension().is_some_and(|x| !x.eq_ignore_ascii_case("mp4")) {
                                    b(ui, icon::SWAP, "Convertir", Act::Remux);
                                }
                                b(ui, icon::FILM_STRIP, "Envoyer aux Moments forts", Act::Clip);
                                b(ui, icon::FOLDER_OPEN, "Montrer dans le dossier", Act::Show);
                                if !marks.is_empty() {
                                    let label = format!("{}  {}", icon::BOOKMARKS, marks.len());
                                    let r = ui.add(egui::Button::selectable(open, label).min_size(Vec2::splat(32.0)));
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Repères : {name}"))
                                    });
                                    if r.on_hover_text("Repères").clicked() {
                                        act = Some(Act::Marks(e.path.clone()));
                                    }
                                }
                            });
                        });
                        if open && let Some(a) = marks_list(ui, marks, &e.path) {
                            act = Some(a);
                        }
                    });
                ui.interact(frame.response.rect, id, egui::Sense::hover());
                ui.add_space(8.0);
            }
        });
        if let Some(rn) = renamed {
            self.recordings.renaming = None;
            if let Some((path, name)) = rn {
                self.recordings.error = rename(&path, &name).err();
                self.recordings.refresh();
            }
        }
        if let Some(a) = act {
            self.recordings_act(&ctx, a);
        }
        self.recordings_question(&ctx);
    }

    fn recordings_act(&mut self, ctx: &egui::Context, a: Act) {
        self.recordings.error = None;
        match a {
            Act::Play(p) => {
                let _ = std::process::Command::new("explorer").arg(p).spawn();
            }
            Act::Show(p) => crate::help::show_file(&p),
            Act::Clip(p) => {
                self.highlights.add(&p.to_string_lossy());
                self.page = crate::Page::Highlights;
            }
            Act::Remux(p) => self.open_remux(Some(&p)),
            Act::Rename(p) => {
                let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                self.recordings.renaming = Some((p, stem));
            }
            Act::Trash(p) => self.recordings.trash = Some(p),
            Act::Marks(p) => {
                let r = &mut self.recordings;
                r.shown_marks = (r.shown_marks.as_ref() != Some(&p)).then_some(p);
            }
            Act::YouTube(p) => {
                let text = markers::youtube(self.recordings.marks.get(&p).map_or(&[][..], Vec::as_slice));
                ctx.copy_text(text);
                self.notify("Chapitres copiés : collez-les dans la description de la vidéo YouTube.");
            }
            Act::Edl(p) => {
                let (n, d) = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
                let title = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let marks = self.recordings.marks.get(&p).map_or(&[][..], Vec::as_slice);
                let text = markers::edl(marks, f64::from(n) / f64::from(d.max(1)), &title);
                let to = p.with_extension("edl");
                match std::fs::write(&to, text) {
                    Ok(()) => crate::help::show_file(&to),
                    Err(e) => self.recordings.error = Some(format!("Marqueurs non écrits : {e}")),
                }
            }
        }
    }

    /// Fenêtre « Convertir des enregistrements », sur cette vidéo.
    pub(crate) fn open_remux(&mut self, file: Option<&Path>) {
        let path = self.profile.as_ref().and_then(|p| p.rec_path.clone()).unwrap_or_default();
        let mut d =
            crate::remux::RemuxDialog::new(path.to_string_lossy().into_owned(), crate::encoder_props::obs_bin_dir());
        if let Some(f) = file {
            d.set_paths(0, vec![f.to_string_lossy().into_owned()]);
        }
        self.remux = Some(d);
    }

    /// « Mettre … à la corbeille ? »
    fn recordings_question(&mut self, ctx: &egui::Context) {
        let Some(path) = self.recordings.trash.clone() else { return };
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique("corbeille")).show(ctx, |ui| {
            ui.set_width(420.0);
            crate::fenetre::heading(ui, "Mettre cette vidéo à la corbeille ?", 16.0);
            ui.add_space(6.0);
            ui.label(egui::translate::untranslated(|| RichText::new(&name).color(PARAGRAPH())));
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(RichText::new("Mettre à la corbeille").color(ON_PRIMARY())).fill(PRIMARY()))
                    .clicked()
                {
                    answer = Some(true);
                }
                if crate::fenetre::cancel(ui, "Annuler") || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            self.recordings.trash = None;
            if yes {
                if let Err(e) = obs_platform::system::move_to_trash(&path) {
                    self.recordings.error = Some(e);
                } else if markers::sidecar(&path).is_file() {
                    let _ = obs_platform::system::move_to_trash(&markers::sidecar(&path));
                }
                self.recordings.refresh();
            }
        }
    }
}

/// Renomme une vidéo, sans jamais en écraser une autre.
fn rename(path: &Path, name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Ce nom est vide.".into());
    }
    let ext = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let to = path.with_file_name(format!("{name}.{ext}"));
    if to == path {
        return Ok(());
    }
    if to.exists() {
        return Err("Une vidéo porte déjà ce nom.".into());
    }
    std::fs::rename(path, &to).map_err(|_| "Cette vidéo est utilisée par un autre programme.".to_owned())?;
    // Les repères suivent leur vidéo.
    let _ = std::fs::rename(markers::sidecar(path), markers::sidecar(&to));
    Ok(())
}

/// Bouton « Repères » : les noms des quatre repères à raccourci.
fn names_menu(ui: &mut egui::Ui, m: &mut markers::Markers) {
    use egui::containers::menu::{MenuButton, MenuConfig};
    // Ses champs se remplissent : un clic dedans ne le ferme pas.
    let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    MenuButton::new(format!("{}  Repères", icon::BOOKMARKS)).config(config).ui(ui, |ui| {
        ui.set_min_width(280.0);
        ui.label(RichText::new("Repères à raccourci").font(medium(14.0)).color(TITLE()));
        ui.add(
            egui::Label::new(
                RichText::new("Pendant un enregistrement, une touche marque l'instant (Paramètres > Raccourcis).")
                    .small()
                    .color(ICON()),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        let mut changed = false;
        for (i, n) in m.names.iter_mut().enumerate() {
            let f = ui.add(egui::TextEdit::singleline(n).desired_width(f32::INFINITY));
            f.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("Nom du repère {}", i + 1))
            });
            changed |= f.changed();
        }
        if changed {
            m.save();
        }
    });
}

/// Les repères d'une vidéo, sous sa ligne.
fn marks_list(ui: &mut egui::Ui, marks: &[Mark], path: &Path) -> Option<Act> {
    let mut act = None;
    ui.add_space(6.0);
    ui.separator();
    for m in marks {
        ui.horizontal(|ui| {
            let (time, _) = ui.allocate_exact_size(Vec2::new(64.0, 18.0), egui::Sense::hover());
            ui.painter().text(
                time.right_center(),
                egui::Align2::RIGHT_CENTER,
                markers::clock(m.at),
                egui::FontId::monospace(13.0),
                ACCENT(),
            );
            ui.add_space(6.0);
            ui.label(egui::translate::untranslated(|| RichText::new(&m.name).color(PARAGRAPH())));
        });
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button(format!("{}  Copier les chapitres YouTube", icon::COPY)).clicked() {
            act = Some(Act::YouTube(path.to_owned()));
        }
        if ui.button(format!("{}  Exporter pour DaVinci Resolve", icon::EXPORT)).clicked() {
            act = Some(Act::Edl(path.to_owned()));
        }
    });
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liste_noms_et_tailles() {
        let d = std::env::temp_dir().join(format!("obs-rs-videos-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for n in ["a.mkv", "b.MP4", "notes.txt"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let names: Vec<String> = list(&d).iter().map(Entry::name).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"a.mkv".to_owned()) && names.contains(&"b.MP4".to_owned()));
        // Un nom déjà pris n'est jamais écrasé.
        std::fs::write(d.join("c.mkv"), b"y").unwrap();
        assert!(rename(&d.join("a.mkv"), "c").is_err());
        assert!(rename(&d.join("a.mkv"), "").is_err());
        rename(&d.join("a.mkv"), "d").unwrap();
        assert!(d.join("d.mkv").is_file());
        std::fs::remove_dir_all(&d).ok();
        assert_eq!(clean_name(" Partie : 1/2? "), "Partie  12");
        assert_eq!(size_text(1_503_238_553), "1,4 Go");
        assert_eq!(size_text(335_544_320), "320 Mo");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(65.4), "1:05");
    }
}
