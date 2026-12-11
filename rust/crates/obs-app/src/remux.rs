//! Fenêtre « Convertir des enregistrements » d'OBS (`OBSRemux`,
//! `RemuxQueueModel`, `RemuxEntryPathItemDelegate`, `RemuxWorker`) : file
//! de fichiers à convertir, chemins cibles proposés, dépôt de fichiers ou de
//! dossiers, remplacement confirmé, progression et arrêt. La conversion est
//! celle de `media-remux.c` (`obs_platform::remux`).

use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

const EXTENSIONS: [&str; 6] = ["mp4", "flv", "mov", "mkv", "ts", "m3u8"];
const HELP: &str = "Déposez des fichiers dans cette fenêtre pour les convertir, ou sélectionnez une cellule \
                    « Enregistrement OBS » vide pour rechercher un fichier.";

/// `RemuxEntryState`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Empty,
    Ready,
    Pending,
    InProgress,
    Complete,
    InvalidPath,
    Error,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub source: String,
    pub target: String,
    pub state: State,
    /// Textes en cours de saisie (validés en quittant le champ).
    src_edit: String,
    dst_edit: String,
}

enum Msg {
    Progress(f32),
    Done(bool),
}

/// `RemuxWorker` : fil de conversion.
struct Worker {
    rx: mpsc::Receiver<Msg>,
    /// `isWorking`.
    working: Arc<AtomicBool>,
    /// Question d'arrêt ouverte : le fil attend (`updateMutex`).
    paused: Arc<AtomicBool>,
}

enum Ask {
    Overwrite(String),
    /// `stopRemux` ; `close` : la fenêtre se ferme si on arrête.
    Stop {
        close: bool,
    },
    Finished(bool),
    NoFiles,
}

pub(crate) struct RemuxDialog {
    rec_path: String,
    bin_dir: Option<PathBuf>,
    pub queue: Vec<Entry>,
    processing: bool,
    /// Champ de la ligne d'insertion.
    new_input: String,
    worker: Option<Worker>,
    /// Valeur de la barre (0 à 1000).
    progress: i32,
    progress_visible: bool,
    last_progress: f32,
    ask: Option<Ask>,
}

/// `QDir::toNativeSeparators`.
fn native(p: &str) -> String {
    p.replace('/', "\\")
}

/// `canonicalFilePath` : chemin absolu réel, vide s'il n'existe pas.
fn canonical(p: &Path) -> String {
    std::fs::canonicalize(p).map_or_else(
        |_| String::new(),
        |c| {
            let s = c.to_string_lossy().into_owned();
            s.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(s)
        },
    )
}

/// Fichiers vidéo d'un dossier et de ses sous-dossiers (`QDirIterator`).
fn walk(dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["flv", "mp4", "mov", "mkv", "ts", "m3u8"].contains(&e.to_lowercase().as_str()))
        {
            out.push(native(&p.to_string_lossy()));
        }
    }
}

impl Entry {
    fn new(source: String) -> Self {
        Self { source, target: String::new(), state: State::Empty, src_edit: String::new(), dst_edit: String::new() }
    }
}

impl RemuxDialog {
    pub fn new(rec_path: String, bin_dir: Option<PathBuf>) -> Self {
        Self {
            rec_path,
            bin_dir,
            queue: Vec::new(),
            processing: false,
            new_input: String::new(),
            worker: None,
            progress: 0,
            progress_visible: false,
            last_progress: 0.0,
            ask: None,
        }
    }

    pub fn working(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| w.working.load(Ordering::SeqCst))
    }

    /// `checkInputPath`.
    fn check_input(&mut self, row: usize) {
        let processing = self.processing;
        let e = &mut self.queue[row];
        if e.source.is_empty() {
            e.state = State::Empty;
        } else {
            e.source = native(&e.source);
            let p = Path::new(&e.source);
            e.state = if p.exists() { State::Ready } else { State::InvalidPath };
            let suffix = p.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let low = suffix.to_lowercase();
            let ext =
                if low.contains("mov") || low.contains("mp4") { format!(".remuxed.{suffix}") } else { ".mp4".into() };
            if e.state == State::Ready {
                let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).filter(|d| !d.is_empty());
                let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                e.target = native(&format!("{}\\{stem}{ext}", dir.as_deref().unwrap_or(".")));
            }
        }
        if e.state == State::Ready && processing {
            e.state = State::Pending;
        }
        e.src_edit.clone_from(&e.source);
        e.dst_edit.clone_from(&e.target);
    }

    /// `setData(…, NewPathsToProcessRole)` : chemins choisis ou déposés ;
    /// liste vide : ligne retirée.
    pub fn set_paths(&mut self, row: usize, mut paths: Vec<String>) {
        if paths.is_empty() {
            if row < self.queue.len() {
                self.queue.remove(row);
            }
            return;
        }
        if row < self.queue.len() {
            self.queue[row].source = paths.remove(0);
            self.check_input(row);
        }
        if !paths.is_empty() {
            let n = paths.len();
            for (i, p) in paths.into_iter().enumerate() {
                self.queue.insert(row + i, Entry::new(p));
            }
            for r in row..row + n {
                self.check_input(r);
            }
        }
    }

    /// `setData` d'un texte saisi : source ou cible.
    fn set_text(&mut self, row: usize, output: bool, text: String) {
        if row == self.queue.len() {
            if !text.is_empty() {
                self.queue.push(Entry::new(text));
                self.check_input(row);
            }
            return;
        }
        if text.is_empty() {
            if !output {
                self.queue.remove(row);
            }
            return;
        }
        if output {
            self.queue[row].target.clone_from(&text);
            self.queue[row].dst_edit = text;
        } else {
            self.queue[row].source = text;
            self.check_input(row);
        }
    }

    fn can_clear_finished(&self) -> bool {
        self.queue.iter().any(|e| e.state == State::Complete)
    }

    /// `checkForOverwrites`.
    fn overwrites(&self) -> Vec<String> {
        self.queue
            .iter()
            .filter(|e| e.state == State::Ready && Path::new(&e.target).exists())
            .map(|e| canonical(Path::new(&e.target)))
            .collect()
    }

    /// `dropEvent`.
    pub fn drop_paths(&mut self, paths: &[PathBuf]) {
        let mut list = Vec::new();
        for p in paths {
            if p.is_dir() {
                walk(p, &mut list);
            } else {
                list.push(canonical(p));
            }
        }
        if list.is_empty() {
            self.ask = Some(Ask::NoFiles);
        } else {
            let row = self.queue.len();
            self.set_paths(row, list);
        }
    }

    /// `beginRemux`.
    pub fn begin(&mut self) {
        if self.working() {
            self.ask = Some(Ask::Stop { close: false });
            return;
        }
        let files = self.overwrites();
        if !files.is_empty() {
            let mut msg = "Les fichiers suivants existent déjà, voulez-vous les remplacer ?\n\n".to_owned();
            for f in files {
                msg.push_str(&f);
                msg.push('\n');
            }
            self.ask = Some(Ask::Overwrite(msg));
            return;
        }
        self.start();
    }

    fn start(&mut self) {
        for e in &mut self.queue {
            if e.state == State::Ready {
                e.state = State::Pending;
            }
        }
        self.processing = true;
        self.progress_visible = true;
        self.next_entry();
    }

    /// `remuxNextEntry`.
    fn next_entry(&mut self) {
        self.last_progress = 0.0;
        if let Some(e) = self.queue.iter_mut().find(|e| e.state == State::Pending) {
            e.state = State::InProgress;
            let (input, output) = (e.source.clone(), e.target.clone());
            self.spawn(input, output);
            return;
        }
        for e in &mut self.queue {
            if e.state == State::Pending {
                e.state = State::Ready;
            }
        }
        self.processing = false;
        let errors = self.queue.iter().any(|e| e.state == State::Error);
        self.ask = Some(Ask::Finished(errors));
        self.progress_visible = false;
    }

    /// `RemuxWorker::remux` sur son fil.
    fn spawn(&mut self, input: String, output: String) {
        let (tx, rx) = mpsc::channel();
        let working = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(false));
        let (w, p) = (working.clone(), paused.clone());
        let dir = self.bin_dir.clone();
        std::thread::spawn(move || {
            let mut last = 0.0f32;
            let success = dir.is_some_and(|d| {
                obs_platform::remux::remux(&d, &input, &output, &mut |percent| {
                    while p.load(Ordering::SeqCst) {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    if (last - percent).abs() >= 0.1 {
                        let _ = tx.send(Msg::Progress(percent));
                        last = percent;
                    }
                    w.load(Ordering::SeqCst)
                })
            });
            let stopped = !w.load(Ordering::SeqCst);
            w.store(false, Ordering::SeqCst);
            let _ = tx.send(Msg::Done(!stopped && success));
        });
        self.worker = Some(Worker { rx, working, paused });
    }

    /// Messages du fil (`updateProgress`, `remuxFinished`).
    pub fn poll(&mut self) {
        let Some(w) = &self.worker else { return };
        let mut done = None;
        while let Ok(m) = w.rx.try_recv() {
            match m {
                Msg::Progress(p) => self.progress = (p * 10.0) as i32,
                Msg::Done(ok) => done = Some(ok),
            }
        }
        if let Some(ok) = done {
            self.worker = None;
            if let Some(e) = self.queue.iter_mut().find(|e| e.state == State::InProgress) {
                e.state = if ok { State::Complete } else { State::Error };
            }
            self.next_entry();
        }
    }

    fn set_paused(&self, on: bool) {
        if let Some(w) = &self.worker {
            w.paused.store(on, Ordering::SeqCst);
        }
    }

    /// Fenêtre ; faux quand elle se ferme.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        self.poll();
        if self.worker.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        // `dragEnterEvent` : fichiers acceptés hors conversion.
        let files = |i: &egui::InputState| -> Vec<PathBuf> {
            i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect()
        };
        let mut dropped = ctx.input(files);
        let own = crate::fenetre::viewport(egui::Id::unique("convertir-enregistrements"));
        dropped.extend(ctx.input_for(own, files));
        if !dropped.is_empty() && !self.working() && self.ask.is_none() {
            self.drop_paths(&dropped);
        }
        let mut open = true;
        let mut close = false;
        crate::fenetre::Window::new("Convertir des enregistrements")
            .id(egui::Id::unique("convertir-enregistrements"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([850.0, 400.0])
            .default_pos(ctx.content_rect().center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| {
                ui.label(RichText::new(HELP).color(PARAGRAPH()));
                ui.add_space(6.0);
                self.table(ui);
                if self.progress_visible {
                    ui.add_space(6.0);
                    ui.add(egui::ProgressBar::new(self.progress as f32 / 1000.0).show_percentage());
                }
                ui.add_space(8.0);
                let rows = self.queue.len() + usize::from(!self.processing);
                let can_finished = rows > 1 && self.can_clear_finished();
                let working = self.working();
                let can_go = working || !self.queue.is_empty();
                let (mut clear_all, mut clear_done, mut go) = (false, false, false);
                egui::Sides::new().show(
                    ui,
                    |ui| {
                        clear_all = ui.add_enabled(rows > 1, egui::Button::new("Effacer tous les éléments")).clicked();
                        clear_done =
                            ui.add_enabled(can_finished, egui::Button::new("Effacer les éléments terminés")).clicked();
                    },
                    |ui| {
                        if ui.button("Fermer").clicked() {
                            close = true;
                        }
                        let text = if working { "Arrêter la conversion" } else { "Convertir" };
                        go = ui
                            .add_enabled(can_go, egui::Button::new(RichText::new(text).color(TITLE())).fill(ACCENT()))
                            .clicked();
                    },
                );
                if clear_all {
                    self.queue.clear();
                }
                if clear_done {
                    self.queue.retain(|e| e.state != State::Complete);
                }
                if go {
                    self.begin();
                }
            });
        let mut keep = true;
        if !open || close {
            // `closeEvent` / `reject` : question si la conversion tourne.
            if self.working() {
                self.ask = Some(Ask::Stop { close: true });
            } else {
                keep = false;
            }
        }
        if let Some(close) = self.questions(ctx) {
            keep &= !close;
        }
        keep
    }

    /// Tableau : état, enregistrement, fichier cible, puis la ligne
    /// d'insertion hors conversion.
    fn table(&mut self, ui: &mut egui::Ui) {
        let width = ((ui.available_width() - 40.0) / 2.0 - 70.0).max(160.0);
        let mut actions: Vec<(usize, Action)> = Vec::new();
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("remux-file").num_columns(3).striped(true).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("");
                ui.label(RichText::new("Enregistrement OBS").color(TITLE()));
                ui.label(RichText::new("Fichier cible").color(TITLE()));
                ui.end_row();
                for (row, e) in self.queue.iter_mut().enumerate() {
                    state_icon(ui, e.state);
                    // Source : modifiable sauf en cours ou terminée.
                    let src_on = !matches!(e.state, State::Pending | State::InProgress | State::Complete);
                    ui.add_enabled_ui(src_on, |ui| {
                        ui.horizontal(|ui| {
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut e.src_edit)
                                    .desired_width(width)
                                    .hint_text("")
                                    .id_salt(("remux-source", row)),
                            );
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::TextInput,
                                    src_on,
                                    format!("Enregistrement OBS {}", row + 1),
                                )
                            });
                            if r.lost_focus() && e.src_edit != e.source {
                                actions.push((row, Action::Text(false, e.src_edit.clone())));
                            }
                            if ui.button("...").clicked() {
                                actions.push((row, Action::Browse(false)));
                            }
                            if e.state != State::Empty && ui.button("X").clicked() {
                                actions.push((row, Action::Clear));
                            }
                        });
                    });
                    // Cible : seulement pour une source valide.
                    let dst_on = e.state == State::Ready;
                    ui.add_enabled_ui(dst_on, |ui| {
                        ui.horizontal(|ui| {
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut e.dst_edit)
                                    .desired_width(width)
                                    .id_salt(("remux-cible", row)),
                            );
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::TextInput,
                                    dst_on,
                                    format!("Fichier cible {}", row + 1),
                                )
                            });
                            if r.lost_focus() && e.dst_edit != e.target {
                                actions.push((row, Action::Text(true, e.dst_edit.clone())));
                            }
                            if ui.button("...").clicked() {
                                actions.push((row, Action::Browse(true)));
                            }
                        });
                    });
                    ui.end_row();
                }
                if !self.processing {
                    let row = self.queue.len();
                    ui.label("");
                    ui.horizontal(|ui| {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.new_input)
                                .desired_width(width)
                                .id_salt("remux-nouveau"),
                        );
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Nouvel enregistrement")
                        });
                        if r.lost_focus() && !self.new_input.is_empty() {
                            actions.push((row, Action::Text(false, std::mem::take(&mut self.new_input))));
                        }
                        if ui.button("...").clicked() {
                            actions.push((row, Action::Browse(false)));
                        }
                    });
                    ui.label("");
                    ui.end_row();
                }
            });
        });
        for (row, a) in actions {
            match a {
                Action::Text(output, t) => self.set_text(row, output, t),
                Action::Clear => self.set_paths(row, Vec::new()),
                Action::Browse(output) => self.browse(row, output),
            }
        }
    }

    /// `handleBrowse`.
    fn browse(&mut self, row: usize, output: bool) {
        let current = match self.queue.get(row) {
            Some(e) if output => e.target.clone(),
            Some(e) => e.source.clone(),
            None => String::new(),
        };
        let current = if current.is_empty() { self.rec_path.clone() } else { current };
        let p = Path::new(&current);
        let dir = if p.is_dir() { Some(p.to_path_buf()) } else { p.parent().map(Path::to_path_buf) };
        let mut d = rfd::FileDialog::new();
        if let Some(dir) = dir.filter(|d| d.is_dir()) {
            d = d.set_directory(dir);
        }
        if output {
            let d = d
                .set_title(crate::langue::tr("Choisir le fichier de Destination ..."))
                .add_filter("(*.mp4 *.flv *.mov *.mkv *.ts *.m3u8)", &EXTENSIONS);
            let d = match p.file_name() {
                Some(n) if !p.is_dir() => d.set_file_name(n.to_string_lossy()),
                _ => d,
            };
            if let Some(f) = d.save_file() {
                self.set_text(row, true, native(&f.to_string_lossy()));
            }
        } else {
            let d = d
                .set_title(crate::langue::tr("Choisir l'enregistrement d'OBS ..."))
                .add_filter("Enregistrement OBS (*.mp4 *.flv *.mov *.mkv *.ts *.m3u8)", &EXTENSIONS);
            if let Some(files) = d.pick_files() {
                self.set_paths(row, files.iter().map(|f| native(&f.to_string_lossy())).collect());
            }
        }
    }

    /// Questions et messages ; `Some(true)` : fermer la fenêtre.
    fn questions(&mut self, ctx: &egui::Context) -> Option<bool> {
        let ask = self.ask.as_ref()?;
        let (title, msg, yes_no) = match ask {
            Ask::Overwrite(m) => ("Fichier cible déjà existant", m.clone(), true),
            Ask::Stop { .. } => (
                "Conversion en cours",
                "La conversion n'est pas terminée, arrêter maintenant peut rendre le fichier final inutilisable.\n\
                 Voulez-vous vraiment arrêter la conversion ?"
                    .to_owned(),
                true,
            ),
            Ask::Finished(err) => (
                "Conversion terminée",
                if *err {
                    "L'enregistrement a été converti, mais le fichier peut être incomplet"
                } else {
                    "L'enregistrement a été converti"
                }
                .to_owned(),
                false,
            ),
            Ask::NoFiles => (
                "Aucun fichier de remultiplexage ajouté",
                "Aucun fichier n'est ajouté au remultiplexage. Déposez un dossier contenant un ou plusieurs fichiers \
                 vidéo."
                    .to_owned(),
                false,
            ),
        };
        if matches!(ask, Ask::Stop { .. }) {
            self.set_paused(true);
        }
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique(("remux-question", title))).show(ctx, |ui| {
            ui.set_max_width(520.0);
            crate::fenetre::heading(ui, title, 15.0);
            ui.add_space(8.0);
            ui.label(msg.clone());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if yes_no {
                    if ui.button("Oui").clicked() {
                        answer = Some(true);
                    }
                    if crate::fenetre::cancel(ui, "Non") {
                        answer = Some(false);
                    }
                } else if crate::fenetre::cancel(ui, "OK") {
                    answer = Some(true);
                }
            });
        });
        let yes = answer?;
        let ask = self.ask.take()?;
        match ask {
            Ask::Overwrite(_) => {
                if yes {
                    self.start();
                }
                None
            }
            Ask::Stop { close } => {
                if yes && let Some(w) = &self.worker {
                    w.working.store(false, Ordering::SeqCst);
                }
                self.set_paused(false);
                Some(close && yes)
            }
            Ask::Finished(_) | Ask::NoFiles => None,
        }
    }
}

enum Action {
    Text(bool, String),
    Clear,
    Browse(bool),
}

/// `getIcon`.
fn state_icon(ui: &mut egui::Ui, s: State) {
    let (glyph, color, name) = match s {
        State::Complete => (icon::CHECK_CIRCLE, METER_GREEN(), "Terminé"),
        State::InProgress => (icon::ARROW_RIGHT, ACCENT(), "En cours"),
        State::Error => (icon::X_CIRCLE, WARNING(), "Erreur"),
        State::InvalidPath => (icon::WARNING, METER_YELLOW(), "Chemin introuvable"),
        _ => ("", ICON(), ""),
    };
    let r = ui.label(RichText::new(glyph).size(16.0).color(color));
    if !name.is_empty() {
        r.on_hover_text(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "obs-rs-remux-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(d.join("sous")).unwrap();
        d
    }

    #[test]
    fn file_comme_obs() {
        let d = dir();
        for f in ["a.mkv", "b.MOV", "c.flv", "notes.txt", "sous/d.ts"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let mut r = RemuxDialog::new(String::new(), None);
        // Dossier déposé : vidéos de toute l'arborescence, dans l'ordre.
        r.drop_paths(std::slice::from_ref(&d));
        let names: Vec<String> =
            r.queue.iter().map(|e| Path::new(&e.source).file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["a.mkv", "b.MOV", "c.flv", "d.ts"]);
        assert!(r.queue.iter().all(|e| e.state == State::Ready));
        // Cibles : .mp4, ou .remuxed.<ext> pour mp4 / mov.
        assert!(r.queue[0].target.ends_with("\\a.mp4"));
        assert!(r.queue[1].target.ends_with("\\b.remuxed.MOV"));
        // Chemin introuvable : pas de cible proposée.
        let row = r.queue.len();
        r.set_text(row, false, d.join("absent.mkv").to_string_lossy().into_owned());
        assert_eq!(r.queue[row].state, State::InvalidPath);
        assert!(r.queue[row].target.is_empty());
        // Source vidée : la ligne part.
        r.set_text(row, false, String::new());
        assert_eq!(r.queue.len(), row);
        // Cible existante : remplacement demandé.
        std::fs::write(d.join("a.mp4"), b"y").unwrap();
        r.begin();
        assert!(matches!(&r.ask, Some(Ask::Overwrite(m)) if m.contains("a.mp4")));
        // Rien de déposé d'utilisable.
        r.ask = None;
        std::fs::create_dir_all(d.join("vide")).unwrap();
        r.drop_paths(&[d.join("vide")]);
        assert!(matches!(r.ask, Some(Ask::NoFiles)));
        std::fs::remove_dir_all(&d).ok();
    }

    /// Conversion réelle avec le FFmpeg d'OBS, si OBS est installé.
    #[test]
    fn conversion_avec_obs() {
        let Some(bin) = crate::encoder_props::obs_bin_dir() else { return };
        if !obs_platform::remux::available(&bin) {
            return;
        }
        let d = dir();
        // Fichier illisible : conversion en erreur.
        std::fs::write(d.join("faux.mkv"), b"pas une video").unwrap();
        let mut r = RemuxDialog::new(String::new(), Some(bin));
        r.set_paths(0, vec![d.join("faux.mkv").to_string_lossy().into_owned()]);
        r.begin();
        let t = std::time::Instant::now();
        while r.processing && t.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            r.poll();
        }
        assert_eq!(r.queue[0].state, State::Error);
        assert!(matches!(r.ask, Some(Ask::Finished(true))));
        std::fs::remove_dir_all(&d).ok();
    }
}
