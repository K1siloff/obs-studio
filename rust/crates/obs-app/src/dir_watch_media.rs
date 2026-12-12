//! Filtre « Directory watch media » d'Exeldro (dir-watch-media 0.7.0,
//! `dir-watch-media.c`) : posé sur une source média, VLC ou image, il
//! regarde un dossier à intervalle fixe et donne à sa source le fichier
//! choisi (créé ou modifié le plus récemment ou le plus anciennement,
//! premier ou dernier par ordre alphabétique, au hasard), filtré par
//! extension et par un morceau du nom ; la source média redémarre, la
//! liste VLC s'allonge du fichier s'il n'y est pas déjà. Raccourcis sur la
//! source : vider, au hasard, rafraîchir ; pour VLC, retirer ou supprimer
//! (du disque) le premier ou le dernier élément de la liste. Le filtre
//! laisse passer l'image telle quelle (`obs_source_skip_video_filter`).
//!
//! Comme le module : le dossier est regardé même quand le filtre est
//! désactivé (son `video_tick` tourne toujours) ; avec un intervalle nul,
//! une seule lecture quand le filtre est activé.

use crate::App;
use crate::move_filter::value_fmt::rand;
use obs_data::{Data, DataArray};
use obs_properties::{ComboFormat, ComboType, PathType, Properties, PropertyContainer, TextType};
use std::cmp::Ordering;

pub const ID: &str = "dir_watch_media";
/// `DWM.Name`
pub const NAME: &str = "Directory watch media";

pub const CREATED_NEWEST: i64 = 0;
pub const CREATED_OLDEST: i64 = 1;
pub const MODIFIED_NEWEST: i64 = 2;
pub const MODIFIED_OLDEST: i64 = 3;
pub const ALPHA_FIRST: i64 = 4;
pub const ALPHA_LAST: i64 = 5;
pub const RANDOM: i64 = 6;

/// `dir_watch_media_source_defaults`
pub fn defaults(s: &mut Data) {
    s.set_default_int("sort_by", MODIFIED_NEWEST);
    s.set_default_int("scan_interval", 1000);
}

/// `dir_watch_media_source_properties` (libellés mis en français).
pub fn properties(dir: &str) -> Properties {
    let mut p = Properties::new();
    p.add_path("dir", "Dossier", PathType::Directory, None, Some(dir));
    if let Some(l) = p.add_list("sort_by", "Trier par", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Créé : le plus récent", CREATED_NEWEST);
        l.list_add_int("Créé : le plus ancien", CREATED_OLDEST);
        l.list_add_int("Modifié : le plus récent", MODIFIED_NEWEST);
        l.list_add_int("Modifié : le plus ancien", MODIFIED_OLDEST);
        l.list_add_int("Alphabétique : le premier", ALPHA_FIRST);
        l.list_add_int("Alphabétique : le dernier", ALPHA_LAST);
        l.list_add_int("Au hasard", RANDOM);
    }
    p.add_text("extension", "Extension", TextType::Default);
    p.add_text("filter", "Filtre", TextType::Default);
    if let Some(x) = p.add_int("scan_interval", "Intervalle", 0, 1_000_000, 1000) {
        x.int_set_suffix(Some("ms"));
    }
    p
}

/// `astrcmpi` de libobs : `toupper` de la locale C sur des `char` signés
/// (les octets UTF-8 non ASCII passent avant l'ASCII, et avant la fin).
pub fn astrcmpi(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    loop {
        let c1 = a.get(i).copied().unwrap_or(0).to_ascii_uppercase() as i8;
        let c2 = b.get(i).copied().unwrap_or(0).to_ascii_uppercase() as i8;
        match c1.cmp(&c2) {
            Ordering::Equal if c1 == 0 => return Ordering::Equal,
            Ordering::Equal => i += 1,
            o => return o,
        }
    }
}

/// `os_get_path_extension` : depuis le dernier point du nom.
fn extension(name: &str) -> Option<&str> {
    let pos = name.rfind(['.', '/', '\\'])?;
    name[pos..].starts_with('.').then(|| &name[pos..])
}

/// Réglages lus comme `dir_watch_media_source_update` (filtre et
/// extension vides : absents).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Params {
    pub dir: String,
    pub sort_by: i64,
    pub filter: Option<String>,
    pub extension: Option<String>,
    pub scan_interval: i64,
}

impl Params {
    pub fn read(settings: &Data) -> Self {
        let mut s = settings.clone();
        defaults(&mut s);
        let opt = |k: &str| Some(s.get_string(k).to_owned()).filter(|v| !v.is_empty());
        Self {
            dir: s.get_string("dir").to_owned(),
            sort_by: s.get_int("sort_by"),
            filter: opt("filter"),
            extension: opt("extension"),
            scan_interval: s.get_int("scan_interval"),
        }
    }

    /// Le nom passe le filtre et l'extension (un nom sans extension passe).
    fn accepts(&self, name: &str) -> bool {
        if self.filter.as_ref().is_some_and(|f| !name.contains(f.as_str())) {
            return false;
        }
        match (&self.extension, extension(name)) {
            (Some(want), Some(ext)) => astrcmpi(want, ext).is_eq() || astrcmpi(want, &ext[1..]).is_eq(),
            _ => true,
        }
    }
}

/// Fichiers du dossier (`os_readdir`, dossiers sautés) : nom, taille,
/// création et modification en secondes (`os_stat`).
fn read_dir(dir: &str) -> Option<Vec<(String, u64, i64, i64)>> {
    use std::os::windows::fs::MetadataExt;
    let secs = |t: std::io::Result<std::time::SystemTime>| {
        t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
    };
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(m) = e.metadata() else { continue };
        // `FILE_ATTRIBUTE_DIRECTORY`
        if m.file_attributes() & 0x10 != 0 {
            continue;
        }
        out.push((e.file_name().to_string_lossy().into_owned(), m.len(), secs(m.created()), secs(m.modified())));
    }
    Some(out)
}

/// Lecture du dossier de `dir_watch_media_source_tick` : le chemin choisi
/// (vide : aucun) et le nouveau `time`.
pub fn scan(p: &Params, time: i64) -> Option<(String, i64)> {
    let files = read_dir(&p.dir)?;
    let mut selected = String::new();
    let mut time = time;
    let mut file: Option<&str> = None;
    let mut count = 0i64;
    let path = |name: &str| format!("{}/{}", p.dir, name);
    for (name, size, created, modified) in &files {
        if !p.accepts(name) {
            continue;
        }
        if p.sort_by == RANDOM {
            count += 1;
            let r = i64::from(rand());
            if count <= 1 || r % count == 0 {
                selected = path(name);
            }
            continue;
        }
        match p.sort_by {
            ALPHA_FIRST => {
                if file.is_none_or(|f| astrcmpi(f, name).is_ge()) {
                    file = Some(name);
                    selected = path(name);
                }
            }
            ALPHA_LAST => {
                if file.is_none_or(|f| astrcmpi(f, name).is_le()) {
                    file = Some(name);
                    selected = path(name);
                }
            }
            sort if *size > 0 => {
                let t = if matches!(sort, CREATED_NEWEST | CREATED_OLDEST) { *created } else { *modified };
                let newest = matches!(sort, CREATED_NEWEST | MODIFIED_NEWEST);
                let known = matches!(sort, CREATED_NEWEST | CREATED_OLDEST | MODIFIED_NEWEST | MODIFIED_OLDEST);
                if known && (time == 0 || if newest { t >= time } else { t <= time }) {
                    selected = path(name);
                    time = t;
                }
            }
            _ => {}
        }
    }
    Some((selected, time))
}

/// `dir_watch_media_random` : un fichier au hasard (filtre et extension
/// appliqués), aucun si le dossier n'en a pas.
pub fn random(p: &Params) -> Option<String> {
    let files = read_dir(&p.dir)?;
    let mut selected = None;
    let mut count = 0i64;
    for (name, ..) in files.iter().filter(|f| p.accepts(&f.0)) {
        count += 1;
        let r = i64::from(rand());
        if count <= 1 || r % count == 0 {
            selected = Some(format!("{}/{}", p.dir, name));
        }
    }
    selected
}

/// Ce que reçoit la source : `local_file` (et redémarrage) d'une source
/// média, élément de liste VLC, `file` d'une image.
#[derive(Clone, Debug, PartialEq)]
pub enum Apply {
    /// Rien à faire pour ce type de source.
    None,
    /// Réglages changés ; vrai : redémarrer le média (`restart`).
    Settings(bool),
}

/// Le fichier `file` donné à la source `id` (`settings` modifiés) ; `vlc_add`
/// : ajouté à la liste VLC (sinon la liste n'est pas touchée).
pub fn give(id: &str, settings: &mut Data, file: &str, vlc_add: bool) -> Apply {
    match id {
        "ffmpeg_source" => {
            settings.set_string("local_file", file);
            settings.set_bool("is_local_file", true);
            Apply::Settings(true)
        }
        "vlc_source" if vlc_add => {
            let mut list = settings.get_array("playlist").cloned().unwrap_or_default();
            // `strcmpi` : sans tenir compte de la casse ASCII.
            if list.iter().any(|i| i.get_string("value").eq_ignore_ascii_case(file)) {
                settings.set_array("playlist", list);
                return Apply::None;
            }
            let mut item = Data::new();
            item.set_string("value", file);
            list.push(item);
            settings.set_array("playlist", list);
            Apply::Settings(false)
        }
        "image_source" | "xObsAsyncImageSource" => {
            settings.set_string("file", file);
            Apply::Settings(false)
        }
        _ => Apply::None,
    }
}

/// `dir_watch_media_clear` : fichier vidé, liste VLC vidée.
pub fn clear(id: &str, settings: &mut Data) -> Apply {
    if id == "vlc_source" {
        settings.set_array("playlist", DataArray::new());
        return Apply::Settings(false);
    }
    give(id, settings, "", false)
}

/// `dir_watch_media_remove` : premier ou dernier élément de la liste VLC
/// retiré ; le chemin à supprimer du disque s'il existe et que `delete`.
pub fn remove(settings: &mut Data, first: bool, delete: bool) -> Option<String> {
    let mut list = settings.get_array("playlist").cloned().unwrap_or_default();
    let mut gone = None;
    if !list.is_empty() {
        let index = if first { 0 } else { list.len() - 1 };
        let item = list.remove(index);
        let path = item.get_string("value");
        if delete && !path.is_empty() && std::path::Path::new(path).exists() {
            gone = Some(path.to_owned());
        }
    }
    settings.set_array("playlist", list);
    gone
}

/// Raccourcis du filtre (`obs_hotkey_register_source` sur sa source).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Clear,
    Random,
    Refresh,
    RemoveFirst,
    RemoveLast,
    DeleteFirst,
    DeleteLast,
}

/// Noms et descriptions des raccourcis ; les quatre derniers seulement sur
/// une source VLC.
pub static HOTKEYS: [(&str, &str); 7] = [
    ("dwm_clear", "Vider"),
    ("dwm_random", "Au hasard"),
    ("dwm_refresh", "Rafraîchir"),
    ("dwm_remove_last", "Retirer le dernier"),
    ("dwm_remove_first", "Retirer le premier"),
    ("dwm_delete_last", "Supprimer le dernier"),
    ("dwm_delete_first", "Supprimer le premier"),
];

/// Action de chaque raccourci de [`HOTKEYS`].
pub static OPS: [Op; 7] =
    [Op::Clear, Op::Random, Op::Refresh, Op::RemoveLast, Op::RemoveFirst, Op::DeleteLast, Op::DeleteFirst];

/// Un filtre suivi (`struct dir_watch_media_source`).
#[derive(Debug, Default)]
struct Inst {
    uuid: String,
    parent: String,
    params: Params,
    time: i64,
    file: Option<String>,
    delete_file: Option<String>,
    duration: f32,
    enabled: bool,
}

/// Filtres suivis et raccourcis pressés.
#[derive(Debug, Default)]
pub(crate) struct Watches {
    list: Vec<Inst>,
    pub(crate) pending: Vec<(String, Op)>,
}

impl App {
    /// Filtres « Directory watch media » de la collection : source, type de
    /// la source, filtre.
    fn dir_watch_list(&self) -> Vec<(String, String, obs_scene::Source)> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        l.sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .flat_map(|s| s.filters.iter().filter(|f| f.id == ID).map(|f| (s.uuid.clone(), s.id.clone(), f.clone())))
            .collect()
    }

    /// Les réglages de la source `parent` changés par `f` ; redémarrée si
    /// `f` le demande (`proc_handler_call(ph, "restart")`).
    fn dir_watch_apply(&mut self, parent: &str, f: impl FnOnce(&str, &mut Data) -> Apply) -> bool {
        let Some(doc) = self.doc.as_mut() else { return false };
        let mut restart = false;
        let changed = doc.edit_source_quiet(parent, |s| {
            if let Apply::Settings(r) = f(&s.id, &mut s.settings) {
                restart = r;
            }
        });
        if changed {
            self.refresh();
        }
        if restart && let Some(v) = self.video.as_mut() {
            v.media_action(parent, crate::media::MediaAction::Restart);
        }
        changed
    }

    /// Chaque image : filtres suivis (`dir_watch_media_source_update`),
    /// raccourcis pressés, puis `dir_watch_media_source_tick` de chacun.
    pub(crate) fn dir_watch_tick(&mut self, dt: f32) {
        let found = self.dir_watch_list();
        if found.is_empty() && self.dir_watch.list.is_empty() {
            self.dir_watch.pending.clear();
            return;
        }
        let w = &mut self.dir_watch;
        w.list.retain(|i| found.iter().any(|(p, _, f)| *p == i.parent && f.uuid == i.uuid));
        for (parent, _, f) in &found {
            let p = Params::read(&f.settings);
            match w.list.iter_mut().find(|i| i.uuid == f.uuid) {
                Some(i) => {
                    // `sort_by`, filtre ou extension changés : `time` remis
                    // à zéro.
                    if p.sort_by != i.params.sort_by || p.filter != i.params.filter || p.extension != i.params.extension
                    {
                        i.time = 0;
                    }
                    i.params = p;
                }
                None => {
                    w.list.push(Inst { uuid: f.uuid.clone(), parent: parent.clone(), params: p, ..Default::default() })
                }
            }
        }
        for (filter, op) in std::mem::take(&mut self.dir_watch.pending) {
            self.dir_watch_hotkey(&filter, op);
        }
        for (_, _, f) in &found {
            self.dir_watch_step(&f.uuid, f.enabled, dt);
        }
    }

    /// Un raccourci du filtre `filter`.
    fn dir_watch_hotkey(&mut self, filter: &str, op: Op) {
        let Some(i) = self.dir_watch.list.iter().position(|i| i.uuid == filter) else { return };
        let (parent, params) = (self.dir_watch.list[i].parent.clone(), self.dir_watch.list[i].params.clone());
        match op {
            Op::Clear => {
                self.dir_watch_apply(&parent, clear);
            }
            Op::Random => {
                if let Some(file) = random(&params) {
                    self.dir_watch_apply(&parent, |id, s| give(id, s, &file, true));
                }
            }
            // `obs_source_update(parent, NULL)` : la source relit ses
            // réglages (image rechargée, média relancé).
            Op::Refresh => {
                let id = self.loaded.as_ref().ok().and_then(|l| l.source(&parent)).map(|s| s.id.clone());
                if let Some(v) = self.video.as_mut() {
                    match id.as_deref() {
                        Some("ffmpeg_source" | "vlc_source") => {
                            v.media_action(&parent, crate::media::MediaAction::Restart)
                        }
                        Some(_) => v.reload_image(&parent),
                        None => {}
                    }
                }
            }
            Op::RemoveFirst | Op::RemoveLast | Op::DeleteFirst | Op::DeleteLast => {
                let first = matches!(op, Op::RemoveFirst | Op::DeleteFirst);
                let delete = matches!(op, Op::DeleteFirst | Op::DeleteLast);
                let mut gone = None;
                self.dir_watch_apply(&parent, |id, s| {
                    if id != "vlc_source" {
                        return Apply::None;
                    }
                    gone = remove(s, first, delete);
                    Apply::Settings(false)
                });
                if gone.is_some() {
                    self.dir_watch.list[i].delete_file = gone;
                }
            }
        }
    }

    /// `dir_watch_media_source_tick` d'un filtre.
    fn dir_watch_step(&mut self, uuid: &str, enabled: bool, dt: f32) {
        let Some(i) = self.dir_watch.list.iter().position(|i| i.uuid == uuid) else { return };
        let inst = &mut self.dir_watch.list[i];
        // Fichier à supprimer : effacé à chaque image tant qu'il existe.
        if let Some(path) = &inst.delete_file {
            if std::path::Path::new(path).exists() {
                if let Err(e) = std::fs::remove_file(path) {
                    log::warn!("[dir_watch_media] suppression impossible : {e}");
                }
            } else {
                inst.delete_file = None;
            }
        }
        if inst.enabled != enabled {
            inst.enabled = enabled;
            if !enabled && inst.params.scan_interval == 0 {
                inst.file = None;
                return;
            }
        } else if inst.params.scan_interval == 0 {
            return;
        }
        inst.duration += dt;
        if inst.params.scan_interval != 0 && inst.duration * 1000.0 < inst.params.scan_interval as f32 {
            return;
        }
        inst.duration = 0.0;
        let Some((selected, time)) = scan(&inst.params, inst.time) else { return };
        inst.time = time;
        if selected.is_empty() {
            if inst.file.as_deref() == Some("") {
                return;
            }
            inst.file = Some(String::new());
        } else {
            if inst.file.as_deref() == Some(selected.as_str()) {
                return;
            }
            // `os_fopen(…, "rb+")` : fichier encore en cours d'écriture
            // ailleurs, repris à la prochaine lecture.
            if std::fs::OpenOptions::new().read(true).write(true).open(&selected).is_err() {
                return;
            }
            inst.file = Some(selected);
        }
        let (parent, file) = (inst.parent.clone(), inst.file.clone().unwrap_or_default());
        self.dir_watch_apply(&parent, |id, s| {
            if id == "vlc_source" && file.is_empty() {
                return Apply::None;
            }
            give(id, s, &file, true)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Comparaison et extension comme libobs, filtre des noms.
    #[test]
    fn noms_et_extensions() {
        assert_eq!(astrcmpi("abc", "ABD"), Ordering::Less);
        assert_eq!(astrcmpi("Abc", "aBC"), Ordering::Equal);
        // Octets non ASCII négatifs : avant l'ASCII et avant la fin.
        assert_eq!(astrcmpi("é", "z"), Ordering::Less);
        assert_eq!(astrcmpi("ab", "abé"), Ordering::Greater);
        assert_eq!(extension("clip.final.MP4"), Some(".MP4"));
        assert_eq!(extension("sans"), None);
        let p = Params { extension: Some("mp4".into()), filter: Some("clip".into()), ..Default::default() };
        assert!(p.accepts("clip.mp4") && p.accepts("clip.MP4") && p.accepts("clip"));
        assert!(!p.accepts("clip.png") && !p.accepts("Clip.mp4"));
        let p = Params { extension: Some(".png".into()), ..Default::default() };
        assert!(p.accepts("a.PNG") && !p.accepts("a.jpg"));
        let d = Params::read(&Data::from_json("{}").unwrap());
        assert_eq!((d.sort_by, d.scan_interval, d.filter, d.extension), (MODIFIED_NEWEST, 1000, None, None));
        let props = properties("");
        for k in ["dir", "sort_by", "extension", "filter", "scan_interval"] {
            assert!(props.get(k).is_some(), "{k}");
        }
    }

    /// Ce que reçoit chaque type de source ; liste VLC sans doublon ;
    /// retrait du premier et du dernier.
    #[test]
    fn source_et_liste() {
        let mut s = Data::new();
        assert_eq!(give("ffmpeg_source", &mut s, "C:/a.mp4", true), Apply::Settings(true));
        assert_eq!((s.get_string("local_file"), s.get_bool("is_local_file")), ("C:/a.mp4", true));
        let mut s = Data::new();
        assert_eq!(give("vlc_source", &mut s, "C:/a.mp4", true), Apply::Settings(false));
        assert_eq!(give("vlc_source", &mut s, "c:/A.MP4", true), Apply::None);
        assert_eq!(give("vlc_source", &mut s, "C:/b.mp4", true), Apply::Settings(false));
        assert_eq!(s.get_array("playlist").unwrap().len(), 2);
        assert_eq!(remove(&mut s, false, false), None);
        assert_eq!(s.get_array("playlist").unwrap().get(0).unwrap().get_string("value"), "C:/a.mp4");
        assert_eq!(clear("vlc_source", &mut s), Apply::Settings(false));
        assert!(s.get_array("playlist").unwrap().is_empty());
        let mut s = Data::new();
        assert_eq!(give("image_source", &mut s, "C:/a.png", true), Apply::Settings(false));
        assert_eq!(s.get_string("file"), "C:/a.png");
        assert_eq!(give("color_source_v3", &mut s, "C:/a.png", true), Apply::None);
    }
}
