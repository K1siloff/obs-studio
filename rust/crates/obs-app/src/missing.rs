//! Fichiers manquants (`OBSMissingFiles`) : au chargement d'une collection
//! et par « Collection de scènes > Vérifier les fichiers manquants », chaque
//! source, filtre et transition signale les fichiers qu'il ne trouve plus,
//! comme le `missing_files` de son greffon dans OBS. La fenêtre propose un
//! nouveau fichier par ligne, la recherche dans un dossier (mêmes noms de
//! fichier, sous-dossiers compris) et l'effacement ; « Appliquer » écrit les
//! nouveaux chemins dans la collection, en une étape d'annulation.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use obs_data::Data;
use std::path::Path;

/// Texte d'une ligne effacée (`MissingFiles.Clear`).
pub const CLEAR: &str = "<vide>";

/// Objet de la collection qui tient le fichier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Source (uuid).
    Source(String),
    /// Filtre : uuid de la source parente, nom du filtre.
    Filter(String, String),
    /// Transition (nom).
    Transition(String),
}

/// Réglage qui contient le chemin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Chaîne simple.
    Key(&'static str),
    /// Liste d'objets `{ "value": chemin }` (diaporama, liste VLC).
    List(&'static str),
}

/// Un fichier signalé manquant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub owner: Owner,
    pub slot: Slot,
    /// Chemin tel qu'enregistré (pour retrouver l'entrée d'une liste).
    pub raw: String,
    /// Chemin affiché, barres obliques avant.
    pub path: String,
    /// Nom de la source, du filtre ou de la transition.
    pub source: String,
    /// Type (`id`), pour l'icône.
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Missing,
    Replaced,
    Found,
    Cleared,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::Missing => "Manquant",
            State::Replaced => "Remplacé",
            State::Found => "Trouvé",
            State::Cleared => "Effacé",
        }
    }

    fn color(self) -> egui::Color32 {
        match self {
            State::Missing => WARNING(),
            State::Replaced | State::Found => METER_GREEN(),
            State::Cleared => ICON(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub file: Missing,
    pub new_path: String,
    pub state: State,
}

/// Nom de fichier d'un chemin à barres obliques avant (`QUrl::fileName`).
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Row {
    /// `MissingFilesModel::setData` : l'état suit le nouveau chemin.
    pub fn set_path(&mut self, path: String) {
        self.state = if path.is_empty() {
            State::Missing
        } else if path == CLEAR {
            State::Cleared
        } else if file_name(&path) == file_name(&self.file.path) {
            State::Found
        } else {
            State::Replaced
        };
        self.new_path = path;
    }
}

fn gone(path: &str) -> bool {
    !path.is_empty() && !Path::new(path).exists()
}

/// Fichiers manquants d'un objet de la collection, selon son type.
fn check(id: &str, settings: &Data) -> Vec<(Slot, String)> {
    let key = |k: &'static str| {
        let p = settings.get_string(k);
        gone(p).then(|| (Slot::Key(k), p.to_owned()))
    };
    let list = |k: &'static str, urls: bool| -> Vec<(Slot, String)> {
        settings
            .get_array(k)
            .map(|a| {
                a.iter()
                    .map(|i| i.get_string("value"))
                    .filter(|p| gone(p) && !(urls && p.contains("://")))
                    .map(|p| (Slot::List(k), p.to_owned()))
                    .collect()
            })
            .unwrap_or_default()
    };
    // Booléen absent : valeur par défaut du greffon.
    let flag = |k: &str, default: bool| if settings.has_user_value(k) { settings.get_bool(k) } else { default };
    match id {
        "image_source" => key("file").into_iter().collect(),
        "ffmpeg_source" if flag("is_local_file", true) => key("local_file").into_iter().collect(),
        "slideshow" => list("files", false),
        "vlc_source" => list("playlist", true),
        "text_gdiplus" if flag("read_from_file", false) => key("file").into_iter().collect(),
        "text_ft2_source" if flag("from_file", false) => key("text_file").into_iter().collect(),
        "clut_filter" | "mask_filter" => key("image_path").into_iter().collect(),
        "obs_stinger_transition" => key("path").into_iter().chain(key("track_matte_path")).collect(),
        _ => Vec::new(),
    }
}

fn settings_of(d: &Data) -> Data {
    d.get_obj("settings").cloned().unwrap_or_default()
}

/// Tous les fichiers manquants de la collection, dans l'ordre de
/// chargement d'OBS : chaque source puis ses filtres, puis les transitions.
pub fn scan(coll: &Data) -> Vec<Missing> {
    let mut out = Vec::new();
    let mut push = |owner: Owner, d: &Data| {
        let id = d.get_string("id").to_owned();
        for (slot, raw) in check(&id, &settings_of(d)) {
            out.push(Missing {
                owner: owner.clone(),
                slot,
                path: raw.replace('\\', "/"),
                raw,
                source: d.get_string("name").to_owned(),
                id: id.clone(),
            });
        }
    };
    if let Some(sources) = coll.get_array("sources") {
        for s in sources.iter() {
            let uuid = s.get_string("uuid").to_owned();
            push(Owner::Source(uuid.clone()), s);
            if let Some(filters) = s.get_array("filters") {
                for f in filters.iter() {
                    push(Owner::Filter(uuid.clone(), f.get_string("name").to_owned()), f);
                }
            }
        }
    }
    if let Some(trans) = coll.get_array("transitions") {
        for t in trans.iter() {
            push(Owner::Transition(t.get_string("name").to_owned()), t);
        }
    }
    out
}

fn owner_mut<'a>(coll: &'a mut Data, owner: &Owner) -> Option<&'a mut Data> {
    let find = |a: &'a mut obs_data::DataArray, key: &str, v: &str| a.iter_mut().find(|d| d.get_string(key) == v);
    match owner {
        Owner::Source(uuid) => find(coll.get_array_mut("sources")?, "uuid", uuid),
        Owner::Filter(uuid, name) => {
            let s = find(coll.get_array_mut("sources")?, "uuid", uuid)?;
            find(s.get_array_mut("filters")?, "name", name)
        }
        Owner::Transition(name) => find(coll.get_array_mut("transitions")?, "name", name),
    }
}

/// `obs_missing_file_issue_callback` : écrit le nouveau chemin (vide si la
/// ligne est effacée) ; dans une liste, une entrée effacée est retirée.
pub fn apply(coll: &mut Data, file: &Missing, new_path: &str) -> bool {
    let Some(obj) = owner_mut(coll, &file.owner) else { return false };
    if obj.get_obj("settings").is_none() {
        obj.set_obj("settings", Data::new());
    }
    let Some(settings) = obj.get_obj_mut("settings") else { return false };
    match file.slot {
        Slot::Key(k) => {
            settings.set_string(k, new_path);
            true
        }
        Slot::List(k) => {
            let Some(list) = settings.get_array_mut(k) else { return false };
            let Some(i) = list.iter().position(|d| d.get_string("value") == file.raw) else { return false };
            if new_path.is_empty() {
                list.remove(i);
            } else if let Some(d) = list.get_mut(i) {
                d.set_string("value", new_path);
            }
            true
        }
    }
}

/// `MissingFilesModel::fileCheckLoop` : cherche dans `dir` (et ses
/// sous-dossiers, jusqu'à trois niveaux sans trouvaille) un fichier du même
/// nom pour chaque ligne encore manquante. Rend (ligne, chemin trouvé).
pub fn search(rows: &[Row], dir: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut dir = dir.replace('\\', "/");
    if !dir.ends_with('/') {
        dir.push('/');
    }
    walk(rows, &dir, 0, &mut found);
    found
}

fn walk(rows: &[Row], dir: &str, depth: u32, found: &mut Vec<(usize, String)>) {
    let pending =
        |i: usize, found: &[(usize, String)]| rows[i].state == State::Missing && !found.iter().any(|(j, _)| *j == i);
    if !(0..rows.len()).any(|i| pending(i, found)) {
        return;
    }
    let mut without_match = depth + 1;
    for (i, r) in rows.iter().enumerate() {
        if !pending(i, found) {
            continue;
        }
        let test = format!("{dir}{}", file_name(&r.file.path));
        if Path::new(&test).exists() {
            without_match = 0;
            found.push((i, test));
        }
    }
    if without_match <= 2 {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut subdirs: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        subdirs.sort();
        for d in subdirs {
            walk(rows, &format!("{dir}{d}/"), without_match, found);
        }
    }
}

/// Fenêtre « Fichiers manquants ».
pub struct Dialog {
    pub rows: Vec<Row>,
    /// Trouvailles en plus après un choix de fichier, en attente du « oui ».
    pub ask: Option<Vec<(usize, String)>>,
    /// Aucune ligne : « Aucun fichier ne semble manquer. »
    pub none: bool,
}

impl Dialog {
    pub fn new(files: Vec<Missing>) -> Self {
        let none = files.is_empty();
        let rows = files.into_iter().map(|file| Row { file, new_path: String::new(), state: State::Missing }).collect();
        Self { rows, ask: None, none }
    }

    /// Lignes trouvées ou remplacées (`MissingFilesModel::found`).
    pub fn found(&self) -> usize {
        self.rows.iter().filter(|r| matches!(r.state, State::Found | State::Replaced)).count()
    }

    /// Nouveau fichier choisi pour une ligne ; les autres fichiers manquants
    /// présents dans le même dossier sont proposés.
    pub fn pick(&mut self, row: usize, path: String) {
        let path = path.replace('\\', "/");
        let Some(r) = self.rows.get_mut(row) else { return };
        r.set_path(path.clone());
        if matches!(r.state, State::Found | State::Replaced) {
            let dir = path.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_owned());
            let more = search(&self.rows, &dir);
            if !more.is_empty() {
                self.ask = Some(more);
            }
        }
    }

    /// « Rechercher dans le dossier... » : sans question, comme OBS.
    pub fn search_dir(&mut self, dir: &str) {
        for (i, p) in search(&self.rows, dir) {
            self.rows[i].set_path(p);
        }
    }

    pub fn accept_more(&mut self, yes: bool) {
        if let Some(more) = self.ask.take()
            && yes
        {
            for (i, p) in more {
                self.rows[i].set_path(p);
            }
        }
    }
}

impl App {
    /// Ouvre la fenêtre si la collection a des fichiers manquants (au
    /// chargement), ou toujours (`manual`, menu).
    pub(crate) fn check_missing_files(&mut self, manual: bool) {
        let Some(d) = &self.doc else { return };
        let files = scan(&d.coll.data);
        if manual || !files.is_empty() {
            self.missing = Some(Dialog::new(files));
        }
    }

    fn apply_missing(&mut self, rows: &[Row]) {
        let changes: Vec<(Missing, String)> = rows
            .iter()
            .filter(|r| r.state != State::Missing)
            .map(|r| (r.file.clone(), if r.state == State::Cleared { String::new() } else { r.new_path.clone() }))
            .collect();
        if changes.is_empty() {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        let changed = doc.edit_data("Fichiers manquants", |coll| {
            let mut any = false;
            for (f, p) in &changes {
                any |= apply(coll, f, p);
            }
            any
        });
        if changed {
            self.textures.clear();
            if let Some(v) = self.video.as_mut() {
                v.forget_images();
            }
            self.refresh();
        }
    }

    pub(crate) fn missing_window(&mut self, ctx: &egui::Context) {
        let Some(d) = self.missing.as_mut() else { return };
        if d.none {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("aucun-fichier-manquant")).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new("Vérification des fichiers manquants").font(medium(15.0)).color(TITLE()));
                ui.add_space(8.0);
                ui.label("Aucun fichier ne semble manquer.");
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY())).clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.missing = None;
            }
            return;
        }
        let mut done: Option<bool> = None;
        let mut browse_row: Option<usize> = None;
        let mut browse_dir = false;
        let total = d.rows.len();
        let found = d.found();
        egui::Modal::new(egui::Id::unique("fichiers-manquants")).show(ctx, |ui| {
            ui.set_width(ctx.content_rect().width().min(980.0) - 80.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).size(30.0).color(INFO()));
                ui.vertical(|ui| {
                    ui.label(RichText::new("Fichiers manquants").font(medium(16.0)).color(TITLE()));
                    ui.label("Certains fichiers sont manquants depuis votre dernière utilisation d'OBS.");
                });
            });
            ui.add_space(8.0);
            egui::Frame::new().fill(WRAPPER()).corner_radius(4).inner_margin(6).show(ui, |ui| {
                ui.set_width(ui.available_width());
                // Colonne « Nouveau fichier » étirée, comme dans OBS.
                let field_w = (ui.available_width() - 345.0).max(220.0);
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    egui::Grid::new("fichiers-manquants-table").num_columns(4).spacing([14.0, 6.0]).striped(true).show(
                        ui,
                        |ui| {
                            for h in ["Source", "Fichier manquant", "Nouveau fichier", "État"] {
                                ui.label(RichText::new(h).color(ICON()).font(medium(12.5)));
                            }
                            ui.end_row();
                            for (i, r) in d.rows.iter_mut().enumerate() {
                                let glyph = match r.file.owner {
                                    Owner::Source(_) => crate::docks::source_icon(&r.file.id),
                                    Owner::Filter(..) => icon::FUNNEL,
                                    Owner::Transition(_) => icon::SHUFFLE,
                                };
                                ui.label(format!("{glyph}  {}", r.file.source));
                                ui.label(file_name(&r.file.path)).on_hover_text(&r.file.path);
                                ui.horizontal(|ui| {
                                    let mut text = r.new_path.clone();
                                    let edit = egui::TextEdit::singleline(&mut text)
                                        .desired_width(field_w)
                                        .hint_text("Sélectionner un fichier...");
                                    if ui.add(edit).changed() {
                                        r.set_path(text);
                                    }
                                    let named = |resp: egui::Response, name: String| {
                                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                                        resp
                                    };
                                    let pick = ui.button(icon::FOLDER_OPEN).on_hover_text("Sélectionner un fichier...");
                                    if named(pick, format!("Sélectionner un fichier : {}", r.file.source)).clicked() {
                                        browse_row = Some(i);
                                    }
                                    let clear = ui.button(icon::X).on_hover_text("Effacer");
                                    if named(clear, format!("Effacer : {}", r.file.source)).clicked() {
                                        r.set_path(CLEAR.to_owned());
                                    }
                                });
                                ui.label(RichText::new(r.state.label()).strong().color(r.state.color()));
                                ui.end_row();
                            }
                        },
                    );
                });
            });
            ui.add_space(8.0);
            egui::Sides::new().show(
                ui,
                |ui| {
                    ui.label(format!("{found} sur {total} trouvé(s)"));
                },
                |ui| {
                    if ui.button("Annuler").clicked() {
                        done = Some(false);
                    }
                    if ui.add(egui::Button::new(RichText::new("Appliquer").color(TITLE())).fill(PRIMARY())).clicked() {
                        done = Some(true);
                    }
                    if ui.button(format!("{}  Rechercher dans le dossier...", icon::MAGNIFYING_GLASS)).clicked() {
                        browse_dir = true;
                    }
                },
            );
        });
        if d.ask.is_some() {
            let mut answer = None;
            egui::Modal::new(egui::Id::unique("fichiers-manquants-plus")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new("Des correspondances de fichier supplémentaires ont été trouvées")
                        .font(medium(15.0))
                        .color(TITLE()),
                );
                ui.add_space(6.0);
                ui.label(
                    "OBS a trouvé des correspondances supplémentaires pour les fichiers manquants dans ce dossier. \
                     Voulez-vous les ajouter ?",
                );
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Non").clicked() {
                        answer = Some(false);
                    }
                    if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY())).clicked() {
                        answer = Some(true);
                    }
                });
            });
            if let Some(a) = answer {
                d.accept_more(a);
            }
        }
        if let Some(i) = browse_row {
            let start = d.rows[i].file.path.rsplit_once('/').map(|(dir, _)| dir.to_owned());
            let mut dlg = rfd::FileDialog::new().set_title("Sélectionner un fichier...");
            if let Some(s) = start.filter(|s| Path::new(s).is_dir()) {
                dlg = dlg.set_directory(s);
            }
            if let Some(p) = dlg.pick_file() {
                d.pick(i, p.to_string_lossy().into_owned());
            }
        }
        if browse_dir
            && let Some(p) =
                rfd::FileDialog::new().set_title("Sélectionner le dossier dans lequel rechercher").pick_folder()
        {
            d.search_dir(&p.to_string_lossy());
        }
        if let Some(ok) = done {
            let d = self.missing.take().expect("fenêtre ouverte");
            if ok {
                self.apply_missing(&d.rows);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("obs-rs-manquants-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn coll(root: &Path) -> Data {
        let here = root.join("la.png").to_string_lossy().replace('\\', "/");
        std::fs::write(&here, "x").unwrap();
        let json = format!(
            r#"{{
            "sources": [
                {{"name": "Image", "uuid": "u1", "id": "image_source", "settings": {{"file": "C:/parti/logo.png"}},
                  "filters": [{{"name": "Masque", "id": "mask_filter", "settings": {{"image_path": "C:/parti/masque.png"}}}}]}},
                {{"name": "Image là", "uuid": "u2", "id": "image_source", "settings": {{"file": "{here}"}}}},
                {{"name": "Vidéo", "uuid": "u3", "id": "ffmpeg_source", "settings": {{"local_file": "C:\\parti\\clip.mp4"}}}},
                {{"name": "Flux", "uuid": "u4", "id": "ffmpeg_source", "settings": {{"is_local_file": false, "local_file": "C:/parti/x.mp4"}}}},
                {{"name": "Diapo", "uuid": "u5", "id": "slideshow", "settings": {{"files": [
                    {{"value": "C:/parti/a.jpg"}}, {{"value": "{here}"}}, {{"value": "C:/parti/b.jpg"}}]}}}},
                {{"name": "VLC", "uuid": "u6", "id": "vlc_source", "settings": {{"playlist": [
                    {{"value": "https://exemple/flux"}}, {{"value": "C:/parti/c.mkv"}}]}}}},
                {{"name": "Texte", "uuid": "u7", "id": "text_gdiplus", "settings": {{"file": "C:/parti/t.txt"}}}},
                {{"name": "Texte lu", "uuid": "u8", "id": "text_gdiplus", "settings": {{"read_from_file": true, "file": "C:/parti/t.txt"}}}}
            ],
            "transitions": [{{"name": "Stinger", "id": "obs_stinger_transition",
                "settings": {{"path": "C:/parti/s.webm", "track_matte_path": ""}}}}]
        }}"#
        );
        Data::from_json(&json).unwrap()
    }

    #[test]
    fn detection_comme_les_greffons() {
        let root = tmp("detection");
        let c = coll(&root);
        let found: Vec<(String, String)> = scan(&c).into_iter().map(|m| (m.source, m.path)).collect();
        let want = [
            ("Image", "C:/parti/logo.png"),
            ("Masque", "C:/parti/masque.png"),
            ("Vidéo", "C:/parti/clip.mp4"),
            ("Diapo", "C:/parti/a.jpg"),
            ("Diapo", "C:/parti/b.jpg"),
            ("VLC", "C:/parti/c.mkv"),
            ("Texte lu", "C:/parti/t.txt"),
            ("Stinger", "C:/parti/s.webm"),
        ];
        assert_eq!(found, want.map(|(a, b)| (a.to_owned(), b.to_owned())));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn recherche_et_remplacement() {
        let root = tmp("recherche");
        let mut c = coll(&root);
        // logo.png deux niveaux plus bas, clip.mp4 trop profond (quatre
        // dossiers vides), a.jpg à la racine.
        let deep = root.join("x/y");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("logo.png"), "x").unwrap();
        let far = root.join("p/q/r/s");
        std::fs::create_dir_all(&far).unwrap();
        std::fs::write(far.join("clip.mp4"), "x").unwrap();
        std::fs::write(root.join("a.jpg"), "x").unwrap();
        let mut d = Dialog::new(scan(&c));
        d.search_dir(&root.to_string_lossy());
        let state = |d: &Dialog, n: &str| d.rows.iter().find(|r| file_name(&r.file.path) == n).unwrap().state;
        assert_eq!(state(&d, "logo.png"), State::Found);
        assert_eq!(state(&d, "a.jpg"), State::Found);
        assert_eq!(state(&d, "clip.mp4"), State::Missing);
        assert_eq!(d.found(), 2);
        // Un autre nom : remplacé ; effacé ; vidé : de nouveau manquant.
        let b = d.rows.iter().position(|r| r.file.path.ends_with("b.jpg")).unwrap();
        d.rows[b].set_path("D:/autre.jpg".into());
        assert_eq!(d.rows[b].state, State::Replaced);
        let s = d.rows.iter().position(|r| r.file.source == "Stinger").unwrap();
        d.rows[s].set_path(CLEAR.into());
        assert_eq!(d.rows[s].state, State::Cleared);
        for r in &d.rows {
            if r.state != State::Missing {
                let p = if r.state == State::Cleared { "" } else { r.new_path.as_str() };
                assert!(apply(&mut c, &r.file, p), "{:?}", r.file);
            }
        }
        let after = scan(&c);
        assert!(after.iter().all(|m| !m.path.ends_with("logo.png") && !m.path.ends_with("a.jpg")));
        let src = |c: &Data, uuid: &str| {
            c.get_array("sources").unwrap().iter().find(|s| s.get_string("uuid") == uuid).cloned().unwrap()
        };
        let diapo = src(&c, "u5");
        let files: Vec<String> = diapo
            .get_obj("settings")
            .unwrap()
            .get_array("files")
            .unwrap()
            .iter()
            .map(|f| f.get_string("value").to_owned())
            .collect();
        assert!(files[0].ends_with("/a.jpg") && files[2] == "D:/autre.jpg", "{files:?}");
        let stinger = c.get_array("transitions").unwrap().get(0).cloned().unwrap();
        assert_eq!(stinger.get_obj("settings").unwrap().get_string("path"), "");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn choix_d_un_fichier_propose_les_voisins() {
        let root = tmp("voisins");
        let c = coll(&root);
        std::fs::write(root.join("logo.png"), "x").unwrap();
        std::fs::write(root.join("b.jpg"), "x").unwrap();
        let mut d = Dialog::new(scan(&c));
        let i = d.rows.iter().position(|r| r.file.path.ends_with("logo.png")).unwrap();
        d.pick(i, root.join("logo.png").to_string_lossy().into_owned());
        assert_eq!(d.rows[i].state, State::Found);
        let more = d.ask.clone().expect("voisin proposé");
        assert_eq!(more.len(), 1);
        d.accept_more(true);
        assert_eq!(d.found(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
