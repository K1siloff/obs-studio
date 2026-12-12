//! Modifier une collection de scènes et l'enregistrer.
//!
//! Chaque modification part du document complet (`SceneCollection::data`)
//! et passe par le modèle typé d'`obs-scene` (sources, scènes, éléments),
//! qui réécrit au format d'OBS. L'enregistrement est sûr comme dans OBS
//! (`.tmp`, puis `.bak` de la version précédente) et, avant la première
//! écriture d'une session, une copie du fichier d'origine est gardée dans
//! `%APPDATA%\obs-rs-studio\sauvegardes`.
//!
//! Annuler / rétablir : une copie du document avant chaque action (50 au
//! plus). Les actions continues (glisser un curseur) n'en font qu'une.

use obs_data::{Data, DataArray, Vec2};
use obs_scene::{Canvas, Scene, SceneCollection, SceneItem, Source};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod canvases;
mod groups;

const UNDO_MAX: usize = 50;
/// Attente après la dernière modification avant d'écrire le fichier.
const SAVE_DELAY: Duration = Duration::from_millis(700);
/// Deux modifications de même nom aussi rapprochées n'en font qu'une pour
/// « Annuler ».
const MERGE_WINDOW: Duration = Duration::from_millis(1200);

/// Où déplacer un élément ou une scène.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Top,
    Bottom,
}

/// Types de sources qu'on peut ajouter (ceux d'OBS sous Windows), avec
/// l'identifiant versionné qu'OBS 31 écrit et le nom affiché en français
/// (`get_name` des greffons, `fr-FR.ini`, l'anglais à défaut).
pub const ADDABLE: [(&str, &str, &str); 14] = [
    ("monitor_capture", "monitor_capture", "Capture d'écran"),
    ("window_capture", "window_capture", "Capture de fenêtre"),
    ("game_capture", "game_capture", "Capture de jeu"),
    ("dshow_input", "dshow_input", "Périphérique de capture vidéo"),
    ("wasapi_input_capture", "wasapi_input_capture", "Capture audio (entrée)"),
    ("wasapi_output_capture", "wasapi_output_capture", "Capture audio (sortie)"),
    ("wasapi_process_output_capture", "wasapi_process_output_capture", "Capture audio de l'application (BÊTA)"),
    ("image_source", "image_source", "Image"),
    ("slideshow", "slideshow_v2", "Diaporama"),
    ("color_source", "color_source_v3", "Couleur"),
    ("text_gdiplus", "text_gdiplus_v3", "Texte (GDI+)"),
    ("ffmpeg_source", "ffmpeg_source", "Média"),
    ("vlc_source", "vlc_source", "Vidéo VLC"),
    ("browser_source", "browser_source", "Navigateur web"),
];

/// Types qu'on peut ajouter : ceux d'OBS et ceux des scripts chargés
/// (`OBS_SOURCE_TYPE_INPUT`), dont l'identifiant n'a pas de version.
pub fn addable() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut v = ADDABLE.to_vec();
    // Modules réécrits (`obs_register_source` de leur DLL).
    v.push((crate::source_clone::ID, crate::source_clone::ID, crate::source_clone::NAME));
    v.push((crate::gradient_source::ID, crate::gradient_source::ID, crate::gradient_source::NAME));
    v.push((crate::replay_source::ID, crate::replay_source::ID, crate::replay_source::NAME));
    use crate::stroke_glow as sg;
    v.push((sg::STROKE_SOURCE, sg::STROKE_SOURCE, sg::STROKE_NAME));
    v.push((sg::GLOW_SOURCE, sg::GLOW_SOURCE, sg::GLOW_NAME));
    v.push((sg::SHADOW_SOURCE, sg::SHADOW_SOURCE, sg::SHADOW_NAME));
    v.push((
        crate::downstream_keyer::OUTPUT_ID,
        crate::downstream_keyer::OUTPUT_ID,
        crate::downstream_keyer::OUTPUT_NAME,
    ));
    for t in crate::scripting_lua::gfx::script_types().into_iter().filter(|t| t.kind == 0) {
        v.push((t.id, t.id, t.name));
    }
    v
}

/// `LIBOBS_API_VER` de `obs-config.h` (33.0.1).
const LIBOBS_API_VER: u32 = (33 << 24) | 1;

/// Version de libobs dont ce moteur reprend le comportement et les
/// fichiers (`obs_get_version_string`).
pub fn libobs_version() -> String {
    format!("{}.{}.{}", LIBOBS_API_VER >> 24, (LIBOBS_API_VER >> 16) & 0xff, LIBOBS_API_VER & 0xffff)
}

pub struct Doc {
    pub path: PathBuf,
    pub coll: SceneCollection,
    undo: Vec<(String, Data)>,
    redo: Vec<(String, Data)>,
    last_label: String,
    last_change: Option<Instant>,
    /// Étape tenue ouverte (fenêtre Propriétés) : les modifications de ce
    /// nom s'y ajoutent sans limite de temps.
    sticky: Option<String>,
    dirty: bool,
    backed_up: bool,
    /// Aucune écriture (captures de vérification, tests).
    pub read_only: bool,
    /// Dernière erreur d'écriture.
    pub error: Option<String>,
    pub saved_at: Option<Instant>,
    /// Résolution de base du profil (canevas vidéo), à défaut celle
    /// enregistrée dans la collection.
    pub video_base: Option<Canvas>,
}

impl Doc {
    pub fn open(path: &Path, read_only: bool) -> Result<Self, String> {
        let coll = SceneCollection::load(path).map_err(|e| e.to_string())?;
        Ok(Self::from_collection(path, coll, read_only))
    }

    pub fn from_collection(path: &Path, coll: SceneCollection, read_only: bool) -> Self {
        Self {
            path: path.to_owned(),
            coll,
            undo: Vec::new(),
            redo: Vec::new(),
            last_label: String::new(),
            last_change: None,
            sticky: None,
            dirty: false,
            backed_up: false,
            read_only,
            error: None,
            saved_at: None,
            video_base: None,
        }
    }

    /// Pas de copie de sauvegarde dans `%APPDATA%` (tests).
    pub fn skip_backup(&mut self) {
        self.backed_up = true;
    }

    // ------------------------------------------------- annuler, enregistrer

    /// À appeler avant chaque modification : garde l'état pour « Annuler ».
    fn begin(&mut self, label: &str) {
        let merge = self.last_label == label
            && (self.sticky.as_deref() == Some(label) || self.last_change.is_some_and(|t| t.elapsed() < MERGE_WINDOW))
            && !self.undo.is_empty();
        if !merge {
            self.undo.push((label.to_owned(), self.coll.data.clone()));
            if self.undo.len() > UNDO_MAX {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last_label = label.to_owned();
        self.touch();
    }

    /// La prochaine modification ouvre une nouvelle étape d'annulation,
    /// même si elle porte le même nom (début d'un glisser dans l'aperçu).
    pub fn new_step(&mut self) {
        self.last_label.clear();
    }

    /// Ouvre (`Some(nom)`) ou ferme une étape tenue : tant qu'elle l'est,
    /// les modifications de ce nom forment une seule étape d'annulation.
    pub fn stick(&mut self, label: Option<&str>) {
        self.sticky = label.map(str::to_owned);
        self.new_step();
    }

    /// Retire l'étape en cours si c'est encore `label` (bouton « Annuler »
    /// d'une fenêtre) : la collection revient à l'état d'avant, sans rien
    /// laisser à « Rétablir ».
    pub fn drop_step(&mut self, label: &str) -> bool {
        if self.last_label != label || self.undo.last().is_none_or(|(l, _)| l != label) {
            return false;
        }
        let Some((_, data)) = self.undo.pop() else { return false };
        self.coll.data = data;
        self.last_label.clear();
        self.touch();
        true
    }

    /// Plusieurs modifications en une seule étape d'annulation `label`
    /// (un thème qui ajoute ses scènes et ses sources).
    pub fn batch<R>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> R) -> R {
        // Pile mise de côté : une pile pleine ne perd rien pendant `f`.
        let saved = std::mem::take(&mut self.undo);
        let before = self.coll.data.clone();
        self.last_label.clear();
        let r = f(self);
        let changed = !self.undo.is_empty();
        self.undo = saved;
        if changed {
            self.undo.push((label.to_owned(), before));
            if self.undo.len() > UNDO_MAX {
                self.undo.remove(0);
            }
            self.last_label = label.to_owned();
        }
        r
    }

    /// Garde l'étape en cours ouverte (glisser qui dure) : les
    /// modifications suivantes s'y ajoutent et l'écriture attend la fin.
    pub fn hold(&mut self) {
        if self.last_change.is_some() {
            self.last_change = Some(Instant::now());
        }
    }

    fn touch(&mut self) {
        self.last_change = Some(Instant::now());
        self.dirty = true;
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(l, _)| l.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(l, _)| l.as_str())
    }

    pub fn undo(&mut self) -> bool {
        let Some((label, data)) = self.undo.pop() else { return false };
        let now = std::mem::replace(&mut self.coll.data, data);
        self.redo.push((label, now));
        self.last_label.clear();
        self.touch();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((label, data)) = self.redo.pop() else { return false };
        let now = std::mem::replace(&mut self.coll.data, data);
        self.undo.push((label, now));
        self.last_label.clear();
        self.touch();
        true
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Écrit le fichier si une modification attend depuis assez longtemps.
    pub fn save_if_due(&mut self) {
        if self.dirty && self.last_change.is_some_and(|t| t.elapsed() >= SAVE_DELAY) {
            self.save_now();
        }
    }

    /// `save_if_due` écrirait maintenant.
    pub fn save_due(&self) -> bool {
        self.dirty && !self.read_only && self.last_change.is_some_and(|t| t.elapsed() >= SAVE_DELAY)
    }

    pub fn save_now(&mut self) {
        if !self.dirty || self.read_only {
            self.dirty = false;
            return;
        }
        // Comme `scene_save_item`, qui les réécrit à chaque fois.
        self.sync_group_backups();
        // `SaveProjectNow` réécrit « virtual-camera » quand la sortie existe.
        if crate::vcam::enabled() {
            let c = crate::vcam::VCamConfig::load(&self.coll.data);
            self.coll.data.set_obj("virtual-camera", c.to_data());
        }
        if !self.backed_up {
            self.backed_up = true;
            if let Err(e) = backup(&self.path) {
                self.error = Some(format!("copie de sauvegarde impossible : {e}"));
                return;
            }
        }
        match self.coll.save(&self.path) {
            Ok(()) => {
                self.dirty = false;
                self.error = None;
                self.saved_at = Some(Instant::now());
            }
            Err(e) => self.error = Some(format!("enregistrement impossible : {e}")),
        }
    }

    // ------------------------------------------------------------- lecture

    pub fn base(&self) -> Canvas {
        self.video_base.unwrap_or_else(|| self.coll.base_canvas())
    }

    /// Version de libobs à écrire dans une nouvelle source : celle des
    /// sources du fichier.
    fn prev_ver(&self) -> u32 {
        // Collection vide : la version de libobs portée (33.0.1).
        self.coll.sources().iter().map(|s| s.prev_ver).max().unwrap_or(LIBOBS_API_VER)
    }

    /// Tous les noms de sources, scènes et groupes compris.
    fn names(&self) -> Vec<String> {
        let mut n: Vec<String> = self.coll.sources().into_iter().map(|s| s.name).collect();
        n.extend(self.coll.groups().into_iter().map(|s| s.name));
        // Les périphériques audio globaux sont aussi des sources nommées.
        for key in crate::model::GLOBAL_AUDIO {
            if let Some(d) = self.coll.data.get_obj(key) {
                n.push(d.get_string("name").to_owned());
            }
        }
        n
    }

    pub fn name_taken(&self, name: &str) -> bool {
        self.names().iter().any(|n| n == name)
    }

    /// `base`, ou `base 2`, `base 3`… : le premier nom libre, comme OBS.
    pub fn unique_name(&self, base: &str) -> String {
        let names = self.names();
        if !names.iter().any(|n| n == base) {
            return base.to_owned();
        }
        (2..).map(|i| format!("{base} {i}")).find(|n| !names.contains(n)).unwrap_or_default()
    }

    /// Nature des sources, pour relire les scènes.
    fn kinds(&self) -> HashMap<String, (bool, bool, String)> {
        let mut m = HashMap::new();
        for s in self.coll.sources().into_iter().chain(self.coll.groups()) {
            m.insert(s.uuid.clone(), (s.is_scene(), s.is_group(), s.name.clone()));
        }
        m
    }

    /// Où se trouve une source : tableau et rang, ou clé d'un périphérique
    /// global.
    fn locate(&self, pred: impl Fn(&Data) -> bool, globals: bool) -> Option<(&'static str, Option<usize>)> {
        for key in ["sources", "groups"] {
            if let Some(i) = self.coll.data.get_array(key).and_then(|a| a.iter().position(&pred)) {
                return Some((key, Some(i)));
            }
        }
        if globals {
            for key in crate::model::GLOBAL_AUDIO {
                if self.coll.data.get_obj(key).is_some_and(&pred) {
                    return Some((key, None));
                }
            }
        }
        None
    }

    fn at_mut(&mut self, at: (&'static str, Option<usize>)) -> Option<&mut Data> {
        match at {
            (key, Some(i)) => self.coll.data.get_array_mut(key)?.get_mut(i),
            (key, None) => self.coll.data.get_obj_mut(key),
        }
    }

    fn source_data_mut(&mut self, uuid: &str) -> Option<&mut Data> {
        let at = self.locate(|d| d.get_string("uuid") == uuid, true)?;
        self.at_mut(at)
    }

    fn scene_data_mut(&mut self, name: &str) -> Option<&mut Data> {
        let at =
            self.locate(|d| d.get_string("name") == name && matches!(d.get_string("id"), "scene" | "group"), false)?;
        self.at_mut(at)
    }

    /// Lit une scène (ou un groupe) par son nom.
    fn read_scene(&self, name: &str) -> Option<(Source, Scene)> {
        self.coll.scenes_at(self.base()).into_iter().find(|(s, _)| s.name == name)
    }

    // --------------------------------------------------------- écriture

    /// Modifie une source (n'importe laquelle, périphériques globaux compris).
    pub fn edit_source(&mut self, label: &str, uuid: &str, f: impl FnOnce(&mut Source)) -> bool {
        let Some(d) = self.source_data_mut(uuid) else { return false };
        let mut s = Source::from_data(d);
        let before = s.clone();
        f(&mut s);
        if s == before {
            return false;
        }
        self.begin(label);
        let d = self.source_data_mut(uuid).expect("source trouvée juste avant");
        s.save_into(d);
        true
    }

    /// Modifie le document entier (fichiers manquants) : `f` rend vrai s'il
    /// a changé quelque chose ; une seule étape d'annulation.
    pub fn edit_data(&mut self, label: &str, f: impl FnOnce(&mut Data) -> bool) -> bool {
        let mut data = self.coll.data.clone();
        if !f(&mut data) || data == self.coll.data {
            return false;
        }
        self.begin(label);
        self.coll.data = data;
        true
    }

    /// Modifie une source sans étape d'annulation : valeurs que le type de
    /// la source écrit lui-même (rappels de ses propriétés).
    pub fn edit_source_quiet(&mut self, uuid: &str, f: impl FnOnce(&mut Source)) -> bool {
        let Some(d) = self.source_data_mut(uuid) else { return false };
        let mut s = Source::from_data(d);
        let before = s.clone();
        f(&mut s);
        if s == before {
            return false;
        }
        let d = self.source_data_mut(uuid).expect("source trouvée juste avant");
        s.save_into(d);
        self.touch();
        true
    }

    /// `OBSBasic::ResetAudioDevice` : périphérique global (`key`, par exemple
    /// `AuxAudioDevice1`) choisi dans les paramètres. « disabled » retire la
    /// source ; sinon le périphérique change, ou une source est créée sous
    /// le nom `desc`, `desc (2)`… (`getNewSourceName`). Pas d'étape
    /// d'annulation, comme OBS.
    pub fn reset_audio_device(&mut self, key: &str, source_id: &str, device_id: &str, desc: &str) -> bool {
        let disable = device_id == "disabled";
        if let Some(d) = self.coll.data.get_obj(key) {
            if disable {
                self.coll.data.erase(key);
                self.touch();
                return true;
            }
            let mut s = Source::from_data(d);
            // `obs_source_get_settings` : « default » quand rien n'est écrit.
            let old =
                if s.settings.has_user_value("device_id") { s.settings.get_string("device_id") } else { "default" };
            if old == device_id {
                return false;
            }
            s.settings.set_string("device_id", device_id);
            let d = self.coll.data.get_obj_mut(key).expect("source trouvée juste avant");
            s.save_into(d);
            self.touch();
            return true;
        }
        if disable {
            return false;
        }
        let names = self.names();
        let mut name = desc.to_owned();
        let mut suffix = 1;
        while names.contains(&name) {
            suffix += 1;
            name = format!("{desc} ({suffix})");
        }
        let mut d = self.new_source_data(&name, source_id, source_id);
        let mut s = Source::from_data(&d);
        s.settings.set_string("device_id", device_id);
        s.save_into(&mut d);
        self.coll.data.set_obj(key, d);
        self.touch();
        true
    }

    /// Modifie une scène ou un groupe par son modèle typé.
    pub fn edit_scene(&mut self, label: &str, name: &str, f: impl FnOnce(&mut Scene, Canvas)) -> bool {
        self.edit_scene_with(Some(label), name, f)
    }

    /// Modifie une scène sans étape d'annulation (requête d'un client
    /// WebSocket, comme une modification faite par libobs).
    pub fn edit_scene_quiet(&mut self, name: &str, f: impl FnOnce(&mut Scene)) -> bool {
        self.edit_scene_with(None, name, |s, _| f(s))
    }

    /// `obs_source_remove` : la source quitte toutes les scènes et la
    /// collection (périphérique global compris).
    pub fn remove_source(&mut self, uuid: &str) -> bool {
        let Some(at) = self.locate(|d| d.get_string("uuid") == uuid, true) else { return false };
        self.begin("Supprimer");
        self.remove_items_of(uuid);
        match at {
            (key, Some(_)) => {
                if let Some(a) = self.coll.data.get_array_mut(key) {
                    a.retain(|d| d.get_string("uuid") != uuid);
                }
            }
            (key, None) => self.coll.data.erase(key),
        }
        true
    }

    /// `label` : étape d'annulation ; `None` écrit sans étape.
    fn edit_scene_with(&mut self, label: Option<&str>, name: &str, f: impl FnOnce(&mut Scene, Canvas)) -> bool {
        let Some((_, mut scene)) = self.read_scene(name) else { return false };
        let before = scene.clone();
        let base = self.base();
        let canvas = scene.canvas(base);
        f(&mut scene, canvas);
        if scene == before {
            return false;
        }
        match label {
            Some(label) => self.begin(label),
            None => self.touch(),
        }
        let Some(d) = self.scene_data_mut(name) else { return false };
        let mut settings = d.get_obj("settings").cloned().unwrap_or_default();
        scene.save_into(&mut settings, base);
        d.set_obj("settings", settings);
        true
    }

    /// Modifie un élément d'une scène ou d'un groupe.
    pub fn edit_item(&mut self, label: &str, scene: &str, id: i64, f: impl FnOnce(&mut SceneItem, Canvas)) -> bool {
        self.edit_scene(label, scene, |s, canvas| {
            if let Some(item) = s.items.iter_mut().find(|i| i.id == id) {
                f(item, canvas);
            }
        })
    }

    /// Modifie un élément sans étape d'annulation (durée d'une transition
    /// d'élément, comme OBS).
    pub fn edit_item_quiet(&mut self, scene: &str, id: i64, f: impl FnOnce(&mut SceneItem)) -> bool {
        self.edit_scene_with(None, scene, |s, _| {
            if let Some(item) = s.items.iter_mut().find(|i| i.id == id) {
                f(item);
            }
        })
    }

    fn set_top(&mut self, key: &str, value: &str) {
        self.coll.data.set_string(key, value);
    }

    /// « Verrouiller la prévisualisation » : rangé dans la collection
    /// (`preview_locked`), sans étape d'annulation.
    pub fn preview_locked(&self) -> bool {
        self.coll.data.get_bool("preview_locked")
    }

    pub fn set_preview_locked(&mut self, on: bool) {
        if self.preview_locked() != on {
            self.coll.data.set_bool("preview_locked", on);
            self.touch();
        }
    }

    /// Réglages de la caméra virtuelle (« virtual-camera »).
    pub fn set_vcam(&mut self, data: Data) {
        if self.coll.data.get_obj("virtual-camera") != Some(&data) {
            self.coll.data.set_obj("virtual-camera", data);
            self.touch();
        }
    }

    /// Données d'un outil dans `modules` de la collection (les autres
    /// sont gardées) ; la collection est enregistrée si elles changent.
    pub fn set_module(&mut self, name: &str, data: Data) {
        let mut modules = self.coll.data.get_obj("modules").cloned().unwrap_or_default();
        if modules.get_obj(name) == Some(&data) {
            return;
        }
        modules.set_obj(name, data);
        self.coll.data.set_obj("modules", modules);
        self.touch();
    }

    /// Clés posées à la racine de `modules` (`obs_frontend_add_save_callback`
    /// d'un module qui écrit ses propres clés).
    pub fn set_modules(&mut self, d: &Data) {
        let mut modules = self.coll.data.get_obj("modules").cloned().unwrap_or_default();
        let before = modules.clone();
        modules.apply(d);
        if modules == before {
            return;
        }
        self.coll.data.set_obj("modules", modules);
        self.touch();
    }

    /// Tableau d'un outil dans `modules` (`scripts-tool`).
    pub fn set_module_array(&mut self, name: &str, arr: obs_data::DataArray) {
        let mut modules = self.coll.data.get_obj("modules").cloned().unwrap_or_default();
        if modules.get_array(name) == Some(&arr) {
            return;
        }
        modules.set_array(name, arr);
        self.coll.data.set_obj("modules", modules);
        self.touch();
    }

    /// Projecteurs rangés dans la collection (`saved_projectors`).
    pub fn saved_projectors(&self) -> Vec<Data> {
        self.coll.data.get_array("saved_projectors").map(|a| a.iter().cloned().collect()).unwrap_or_default()
    }

    /// Range les projecteurs ouverts, sans étape d'annulation ; `touch` :
    /// la collection est enregistrée.
    pub fn set_saved_projectors(&mut self, list: DataArray, touch: bool) {
        self.coll.data.set_array("saved_projectors", list);
        if touch {
            self.touch();
        }
    }

    /// Scène affichée et scène au programme, gardées comme OBS les garde.
    pub fn set_current(&mut self, scene: &str, program: &str) {
        // Une scène du canevas vertical n'est jamais la scène principale.
        let keep = |me: &Self, n: &str, key: &str| {
            if me.canvas_of_scene(n).is_some() { me.coll.data.get_string(key).to_owned() } else { n.to_owned() }
        };
        let (scene, program) = (keep(self, scene, "current_scene"), keep(self, program, "current_program_scene"));
        let (scene, program) = (scene.as_str(), program.as_str());
        if self.coll.current_scene() == scene && self.coll.current_program_scene() == program {
            return;
        }
        self.set_top("current_scene", scene);
        self.set_top("current_program_scene", program);
        self.touch();
    }

    pub fn set_transition(&mut self, name: &str, ms: i64) {
        if self.coll.current_transition() == name && self.coll.transition_duration() == ms {
            return;
        }
        self.begin("Changer la transition");
        self.set_top("current_transition", name);
        self.coll.data.set_int("transition_duration", ms);
    }

    // ------------------------------------------------------- transitions

    /// `AddTransition` : la transition rejoint `transitions` (nom, type,
    /// réglages) et devient la transition en cours. OBS n'en fait pas une
    /// étape d'annulation.
    pub fn add_transition(&mut self, name: &str, id: &str) {
        let mut d = Data::new();
        d.set_string("name", name);
        d.set_string("id", id);
        d.set_obj("settings", Data::new());
        if self.coll.data.get_array_mut("transitions").is_none() {
            self.coll.data.set_array("transitions", obs_data::DataArray::new());
        }
        if let Some(a) = self.coll.data.get_array_mut("transitions") {
            a.push(d);
        }
        self.set_top("current_transition", name);
        self.touch();
    }

    /// `RenameTransition` : seule la transition change de nom (les scènes
    /// qui la forcent la désignent encore par l'ancien, comme dans OBS).
    pub fn rename_transition(&mut self, old: &str, new: &str) {
        if let Some(a) = self.coll.data.get_array_mut("transitions") {
            for d in a.iter_mut() {
                if d.get_string("name") == old {
                    d.set_string("name", new);
                }
            }
        }
        if self.coll.current_transition() == old {
            self.set_top("current_transition", new);
        }
        // Les transitions rapides suivent la transition renommée.
        if let Some(a) = self.coll.data.get_array_mut("quick_transitions") {
            for d in a.iter_mut() {
                if d.get_string("name") == old {
                    d.set_string("name", new);
                }
            }
        }
        self.touch();
    }

    /// `on_transitionRemove_clicked` : retirée, la dernière de la liste
    /// (Coupure, Fondu, puis celles de la collection) devient la transition
    /// en cours.
    pub fn remove_transition(&mut self, name: &str) {
        let mut last = "Fondu".to_owned();
        // Ses transitions rapides disparaissent avec elle.
        if let Some(a) = self.coll.data.get_array_mut("quick_transitions") {
            a.retain(|d| d.get_string("name") != name);
        }
        if let Some(a) = self.coll.data.get_array_mut("transitions") {
            a.retain(|d| d.get_string("name") != name);
            if let Some(d) = a.iter().rfind(|d| !d.get_string("name").is_empty()) {
                last = d.get_string("name").to_owned();
            }
        }
        self.set_top("current_transition", &last);
        self.touch();
    }

    /// `SaveQuickTransitions` : nom de la transition, durée, identifiant,
    /// fondu au noir ; les touches déjà rangées pour cet identifiant sont
    /// gardées.
    /// `hotkeys` : touches actuelles d'un raccourci (`obs_hotkey_save`),
    /// sinon celles déjà rangées.
    pub fn set_quick_transitions(
        &mut self,
        list: &[crate::studio_options::QuickDef],
        hotkeys: impl Fn(i64) -> Option<obs_data::DataArray>,
    ) {
        let old: Vec<Data> = self.coll.data.get_array("quick_transitions").into_iter().flatten().cloned().collect();
        let mut a = obs_data::DataArray::new();
        for q in list {
            let mut d = Data::new();
            d.set_string("name", &q.name);
            d.set_int("duration", q.duration);
            let hotkeys = hotkeys(q.id)
                .or_else(|| old.iter().find(|o| o.get_int("id") == q.id).and_then(|o| o.get_array("hotkeys").cloned()))
                .unwrap_or_default();
            d.set_array("hotkeys", hotkeys);
            d.set_int("id", q.id);
            d.set_bool("fade_to_black", q.ftb);
            a.push(d);
        }
        self.coll.data.set_array("quick_transitions", a);
        self.touch();
    }

    /// Réglages d'une transition de la collection (fenêtre Propriétés).
    pub fn edit_transition_settings(&mut self, name: &str, f: impl FnOnce(&mut Data)) -> bool {
        let Some(a) = self.coll.data.get_array_mut("transitions") else { return false };
        let Some(d) = a.iter_mut().find(|d| d.get_string("name") == name) else { return false };
        let mut settings = d.get_obj("settings").cloned().unwrap_or_default();
        let before = settings.clone();
        f(&mut settings);
        if settings == before {
            return false;
        }
        d.set_obj("settings", settings);
        self.touch();
        true
    }

    // ------------------------------------------------------------ scènes

    fn new_source_data(&self, name: &str, id: &str, versioned: &str) -> Data {
        let mut s = Source::from_data(&Data::new());
        s.name = name.to_owned();
        s.uuid = uuid::Uuid::new_v4().to_string();
        s.id = id.to_owned();
        s.versioned_id = versioned.to_owned();
        s.prev_ver = self.prev_ver();
        // Valeurs d'`obs_source_create`.
        s.volume = 1.0;
        s.balance = 0.5;
        s.mixers = 0xFF;
        s.enabled = true;
        s.to_data()
    }

    fn push_source(&mut self, d: Data, key: &str) {
        let mut a = self.coll.data.get_array(key).cloned().unwrap_or_default();
        a.push(d);
        self.coll.data.set_array(key, a);
    }

    fn order(&self) -> Vec<String> {
        self.coll.scene_order()
    }

    fn set_order(&mut self, order: &[String]) {
        let a: DataArray = order
            .iter()
            .map(|n| {
                let mut d = Data::new();
                d.set_string("name", n);
                d
            })
            .collect();
        self.coll.data.set_array("scene_order", a);
    }

    /// Ajoute une scène vide après `after` (ou à la fin) ; renvoie son nom.
    pub fn add_scene(&mut self, base: &str, after: Option<&str>) -> String {
        let name = self.unique_name(base);
        self.begin("Ajouter une scène");
        let mut d = self.new_source_data(&name, "scene", "scene");
        let mut settings = Data::new();
        Scene::default().save_into(&mut settings, self.base());
        d.set_obj("settings", settings);
        self.push_source(d, "sources");
        let mut order = self.order();
        let at = after.and_then(|a| order.iter().position(|n| n == a)).map_or(order.len(), |i| i + 1);
        order.insert(at, name.clone());
        self.set_order(&order);
        name
    }

    /// Copie une scène (ses éléments pointent vers les mêmes sources, comme
    /// « Dupliquer » dans OBS) ; renvoie le nom de la copie.
    pub fn duplicate_scene(&mut self, name: &str) -> Option<String> {
        let (src, scene) = self.read_scene(name)?;
        let new_name = self.unique_name(name);
        self.begin("Dupliquer la scène");
        let mut copy = src.clone();
        copy.name = new_name.clone();
        copy.uuid = uuid::Uuid::new_v4().to_string();
        copy.filters.clear();
        let mut d = copy.to_data();
        let mut settings = copy.settings.clone();
        scene.save_into(&mut settings, self.base());
        d.set_obj("settings", settings);
        self.push_source(d, "sources");
        // La copie reste sur le canevas de la scène.
        let (canvas, mut order) = self.list_of(name);
        let at = order.iter().position(|n| n == name).map_or(order.len(), |i| i + 1);
        order.insert(at, new_name.clone());
        self.set_list(canvas.as_deref(), &order);
        Some(new_name)
    }

    /// Supprime une scène (jamais la dernière). Les sources qui n'étaient
    /// utilisées que par elle disparaissent, comme dans OBS.
    pub fn remove_scene(&mut self, name: &str) -> bool {
        let (canvas, order) = self.list_of(name);
        if order.len() <= 1 || !order.iter().any(|n| n == name) {
            return false;
        }
        let Some((src, scene)) = self.read_scene(name) else { return false };
        self.begin("Supprimer la scène");
        if let Some(a) = self.coll.data.get_array_mut("sources") {
            a.retain(|d| d.get_string("uuid") != src.uuid);
        }
        // Les autres scènes qui l'imbriquaient la perdent.
        self.remove_items_of(&src.uuid);
        let order: Vec<String> = order.into_iter().filter(|n| n != name).collect();
        self.set_list(canvas.as_deref(), &order);
        let first = order[0].clone();
        match canvas {
            Some(c) => self.edit_canvas(&c, |info| {
                if info.current_scene == name {
                    info.current_scene.clone_from(&first);
                }
            }),
            None => {
                if self.coll.current_scene() == name {
                    self.set_top("current_scene", &first);
                }
                if self.coll.current_program_scene() == name {
                    self.set_top("current_program_scene", &first);
                }
            }
        }
        let used: Vec<String> = scene.items.iter().map(|i| i.source_uuid.clone()).collect();
        self.prune(&used);
        true
    }

    /// Retire de toutes les scènes et de tous les groupes les éléments de
    /// cette source.
    fn remove_items_of(&mut self, uuid: &str) {
        let names: Vec<String> = self.coll.scenes_at(self.base()).into_iter().map(|(s, _)| s.name).collect();
        for n in names {
            let Some((_, mut scene)) = self.read_scene(&n) else { continue };
            let before = scene.items.len();
            scene.items.retain(|i| i.source_uuid != uuid);
            if scene.items.len() != before {
                let base = self.base();
                if let Some(d) = self.scene_data_mut(&n) {
                    let mut settings = d.get_obj("settings").cloned().unwrap_or_default();
                    scene.save_into(&mut settings, base);
                    d.set_obj("settings", settings);
                }
            }
        }
    }

    /// Les sources de `candidates` qui ne sont plus utilisées nulle part
    /// (ni scène ni groupe ne les montre) sont retirées ; un groupe retiré
    /// libère à son tour ses éléments.
    fn prune(&mut self, candidates: &[String]) {
        let mut todo: Vec<String> = candidates.to_vec();
        while let Some(uuid) = todo.pop() {
            let used =
                self.coll.scenes_at(self.base()).iter().any(|(_, s)| s.items.iter().any(|i| i.source_uuid == uuid));
            let kinds = self.kinds();
            let Some((is_scene, is_group, name)) = kinds.get(&uuid).cloned() else { continue };
            if used || is_scene {
                continue;
            }
            if is_group && let Some((_, g)) = self.read_scene(&name) {
                todo.extend(g.items.iter().map(|i| i.source_uuid.clone()));
            }
            for key in ["sources", "groups"] {
                if let Some(a) = self.coll.data.get_array_mut(key) {
                    a.retain(|d| d.get_string("uuid") != uuid);
                }
            }
        }
    }

    pub fn move_scene(&mut self, name: &str, to: Move) -> bool {
        let (canvas, mut order) = self.list_of(name);
        let Some(i) = order.iter().position(|n| n == name) else { return false };
        let j = match to {
            Move::Up => i.saturating_sub(1),
            Move::Down => (i + 1).min(order.len() - 1),
            Move::Top => 0,
            Move::Bottom => order.len() - 1,
        };
        if i == j {
            return false;
        }
        self.begin("Déplacer la scène");
        let n = order.remove(i);
        order.insert(j, n);
        self.set_list(canvas.as_deref(), &order);
        true
    }

    /// Place une scène au rang `pos` de la liste (rang compté sans elle).
    pub fn move_scene_to(&mut self, name: &str, pos: usize) -> bool {
        let (canvas, mut order) = self.list_of(name);
        let Some(i) = order.iter().position(|n| n == name) else { return false };
        let n = order.remove(i);
        let pos = pos.min(order.len());
        if pos == i {
            return false;
        }
        self.begin("Déplacer la scène");
        order.insert(pos, n);
        self.set_list(canvas.as_deref(), &order);
        true
    }

    /// Renomme une source, une scène ou un groupe partout où son nom est
    /// écrit (éléments, ordre des scènes, scène en cours).
    pub fn rename(&mut self, uuid: &str, new_name: &str) -> Result<(), &'static str> {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return Err("le nom ne peut pas être vide");
        }
        let kinds = self.kinds();
        let Some((_, _, old)) = kinds.get(uuid).cloned() else { return Err("source introuvable") };
        if old == new_name {
            return Ok(());
        }
        if self.name_taken(new_name) {
            return Err("ce nom est déjà pris");
        }
        self.begin("Renommer");
        if let Some(d) = self.source_data_mut(uuid) {
            d.set_string("name", new_name);
        }
        let names: Vec<String> = self.coll.scenes_at(self.base()).into_iter().map(|(s, _)| s.name).collect();
        for n in names {
            let n = if n == old { new_name.to_owned() } else { n };
            let Some((_, mut scene)) = self.read_scene(&n) else { continue };
            let mut changed = false;
            for i in &mut scene.items {
                if i.source_uuid == uuid {
                    i.name = new_name.to_owned();
                    changed = true;
                }
            }
            if changed {
                let base = self.base();
                if let Some(d) = self.scene_data_mut(&n) {
                    let mut settings = d.get_obj("settings").cloned().unwrap_or_default();
                    scene.save_into(&mut settings, base);
                    d.set_obj("settings", settings);
                }
            }
        }
        let order: Vec<String> =
            self.order().into_iter().map(|n| if n == old { new_name.to_owned() } else { n }).collect();
        self.set_order(&order);
        self.rename_in_canvases(&old, new_name);
        // `move_filter_source_rename`, `move_source_source_rename` : les
        // filtres « Move transition override » et « Move Source » qui
        // visaient l'ancien nom suivent.
        let is_target = |f: &Source| {
            (f.id == crate::move_transition::OVERRIDE_FILTER_ID || f.id == crate::move_filter::SOURCE_ID)
                && f.settings.get_string("source") == old
        };
        let parents: Vec<String> = self
            .coll
            .sources()
            .into_iter()
            .chain(self.coll.groups())
            .filter(|s| s.filters.iter().any(is_target))
            .map(|s| s.uuid)
            .collect();
        for parent in parents {
            self.edit_source_quiet(&parent, |s| {
                for f in s.filters.iter_mut().filter(|f| is_target(f)) {
                    f.settings.set_string("source", new_name);
                }
            });
        }
        // `move_action_source_rename` : scène, élément et source des deux
        // actions de « Move Action ».
        let is_action =
            |f: &Source| f.id == crate::move_filter::ACTION_ID || f.id == crate::move_filter::AUDIO_ACTION_ID;
        let parents: Vec<String> = self
            .coll
            .sources()
            .into_iter()
            .chain(self.coll.groups())
            .filter(|s| s.filters.iter().any(is_action))
            .map(|s| s.uuid)
            .collect();
        for parent in parents {
            self.edit_source_quiet(&parent, |s| {
                for f in s.filters.iter_mut().filter(|f| is_action(f)) {
                    crate::move_filter::rename_in_settings(&mut f.settings, &old, new_name);
                }
            });
        }
        // `move_source_swap_source_rename` : les deux sources de « Move
        // Source Swap ».
        let is_swap = |f: &Source| f.id == crate::move_filter::SWAP_ID;
        let parents: Vec<String> = self
            .coll
            .sources()
            .into_iter()
            .chain(self.coll.groups())
            .filter(|s| s.filters.iter().any(is_swap))
            .map(|s| s.uuid)
            .collect();
        for parent in parents {
            self.edit_source_quiet(&parent, |s| {
                for f in s.filters.iter_mut().filter(|f| is_swap(f)) {
                    crate::move_filter::swap_rename_in_settings(&mut f.settings, &old, new_name);
                }
            });
        }
        // `source_rename` de Transition Table : la scène renommée dans les
        // clés de son canevas.
        if let Some(modules) = self.coll.data.get_obj("modules").cloned()
            && modules.get_obj(crate::transition_table::MODULE).is_some()
            && let Some(src) = self.source_by_uuid(uuid).filter(|s| s.is_scene() || s.is_group())
        {
            let canvas = match src.canvas_uuid {
                Some(cu) => self.coll.canvases().into_iter().find(|c| c.uuid == cu).map(|c| c.name),
                None => Some(crate::transition_table::MAIN.to_owned()),
            };
            let (mut st, _) = crate::transition_table::Stored::load(Some(&modules), &[]);
            if let Some(c) = canvas
                && crate::transition_table::rename(&mut st.table, &c, &old, new_name)
            {
                self.set_module(crate::transition_table::MODULE, st.to_data());
            }
        }
        // `source_clone_save` : la cible d'un « Source Clone » garde son nom.
        let clones: Vec<String> =
            self.coll.sources().into_iter().filter(|s| s.id == crate::source_clone::ID).map(|s| s.uuid).collect();
        for uuid in clones {
            self.edit_source_quiet(&uuid, |s| crate::source_clone::rename_in_settings(&mut s.settings, &old, new_name));
        }
        for key in ["current_scene", "current_program_scene"] {
            if self.coll.data.get_string(key) == old {
                self.set_top(key, new_name);
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------- éléments

    pub fn set_visible(&mut self, scene: &str, id: i64, visible: bool) -> bool {
        let label = if visible { "Afficher" } else { "Masquer" };
        self.edit_item(label, scene, id, |i, _| i.visible = visible)
    }

    /// Visibilité changée par un raccourci : pas d'étape d'annulation.
    pub fn set_visible_quiet(&mut self, scene: &str, id: i64, visible: bool) -> bool {
        self.edit_scene_with(None, scene, |s, _| {
            if let Some(item) = s.items.iter_mut().find(|i| i.id == id) {
                item.visible = visible;
            }
        })
    }

    pub fn set_locked(&mut self, scene: &str, id: i64, locked: bool) -> bool {
        let label = if locked { "Verrouiller" } else { "Déverrouiller" };
        self.edit_item(label, scene, id, |i, _| i.locked = locked)
    }

    /// Déplace un élément dans sa scène (le haut de la liste est dessiné
    /// par-dessus : c'est la fin du tableau).
    pub fn move_item(&mut self, scene: &str, id: i64, to: Move) -> bool {
        self.edit_scene("Changer l'ordre", scene, |s, _| {
            let Some(i) = s.items.iter().position(|x| x.id == id) else { return };
            let last = s.items.len() - 1;
            let j = match to {
                Move::Up => (i + 1).min(last),
                Move::Down => i.saturating_sub(1),
                Move::Top => last,
                Move::Bottom => 0,
            };
            let it = s.items.remove(i);
            s.items.insert(j, it);
        })
    }

    /// Place un élément au rang `pos` de la liste affichée (le haut de la
    /// liste est la fin du tableau ; rang compté sans l'élément).
    pub fn move_item_to(&mut self, scene: &str, id: i64, pos: usize) -> bool {
        self.edit_scene("Changer l'ordre", scene, |s, _| {
            let Some(i) = s.items.iter().position(|x| x.id == id) else { return };
            let it = s.items.remove(i);
            let pos = pos.min(s.items.len());
            s.items.insert(s.items.len() - pos, it);
        })
    }

    /// Retire un élément ; sa source disparaît si plus rien ne l'utilise.
    pub fn remove_item(&mut self, scene: &str, id: i64) -> bool {
        let Some((_, s)) = self.read_scene(scene) else { return false };
        let Some(uuid) = s.items.iter().find(|i| i.id == id).map(|i| i.source_uuid.clone()) else { return false };
        if !self.edit_scene("Supprimer", scene, |s, _| s.items.retain(|i| i.id != id)) {
            return false;
        }
        self.prune(&[uuid]);
        true
    }

    /// Ajoute un élément d'une source existante en haut de la scène ;
    /// renvoie son numéro.
    pub fn add_item(&mut self, scene: &str, uuid: &str) -> Option<i64> {
        self.add_item_as("Ajouter une source", scene, uuid, |_, _| {})
    }

    /// `addExisting` du dialogue « Ajouter une Source » : étape
    /// « Ajouter '<nom>' » (`Undo.Add`), élément visible ou non.
    pub fn add_existing(&mut self, scene: &str, uuid: &str, visible: bool) -> Option<i64> {
        let name = self.kinds().get(uuid).map(|k| k.2.clone())?;
        self.add_item_as(&format!("Ajouter '{name}'"), scene, uuid, |i, _| i.visible = visible)
    }

    /// `obs_scene_add` puis `setup` sur l'élément neuf, dans l'action
    /// d'annulation `label`.
    fn add_item_as(
        &mut self,
        label: &str,
        scene: &str,
        uuid: &str,
        setup: impl FnOnce(&mut SceneItem, Canvas),
    ) -> Option<i64> {
        let kinds = self.kinds();
        let (is_scene, is_group, name) = kinds.get(uuid).cloned()?;
        if is_scene && self.nests(uuid, scene) {
            return None;
        }
        let mut new_id = None;
        let in_group = self.read_scene(scene).is_some_and(|(s, _)| s.is_group());
        self.edit_scene(label, scene, |s, canvas| {
            s.id_counter += 1;
            let mut d = Data::new();
            d.set_string("name", &name);
            d.set_string("source_uuid", uuid);
            let kind = obs_scene::item::ItemKind { is_group, is_scene, in_group };
            let mut item = SceneItem::from_data(&d, canvas, kind);
            item.id = s.id_counter;
            item.visible = true;
            let (w, h) = canvas.size_f32();
            item.scale_ref = Vec2::new(w, h);
            setup(&mut item, canvas);
            s.items.push(item);
            new_id = Some(s.id_counter);
        });
        new_id
    }

    /// `scene` contiendrait-elle `uuid` (elle-même ou une scène qui l'imbrique) ?
    fn nests(&self, uuid: &str, scene: &str) -> bool {
        let kinds = self.kinds();
        let mut stack = vec![uuid.to_owned()];
        let mut seen = Vec::new();
        while let Some(u) = stack.pop() {
            let Some((_, _, name)) = kinds.get(&u) else { continue };
            if name == scene {
                return true;
            }
            if seen.contains(&u) {
                continue;
            }
            seen.push(u.clone());
            if let Some((_, s)) = self.read_scene(name) {
                stack.extend(s.items.iter().map(|i| i.source_uuid.clone()));
            }
        }
        false
    }

    /// Crée une source de ce type (réglages par défaut d'OBS) et l'ajoute en
    /// haut de la scène ; renvoie son UUID et le numéro de l'élément.
    pub fn add_new_source(&mut self, scene: &str, type_id: &str, name: &str, visible: bool) -> Option<(String, i64)> {
        let (id, versioned, _) = addable().into_iter().find(|(id, _, _)| *id == type_id)?;
        let name = self.unique_name(name);
        let d = self.new_source_data(&name, id, versioned);
        let uuid = d.get_string("uuid").to_owned();
        // `Undo.Add` : « Ajouter '<nom>' ».
        let label = format!("Ajouter '{name}'");
        self.begin(&label);
        self.push_source(d, "sources");
        // L'ajout de l'élément se fond dans la même action « Annuler ».
        let item = self.add_item_as(&label, scene, &uuid, |i, _| i.visible = visible)?;
        Some((uuid, item))
    }
}

/// Types qu'OBS ne duplique pas (`OBS_SOURCE_DO_NOT_DUPLICATE`) : seule
/// une référence peut en être collée.
pub const NO_DUPLICATE: [&str; 11] = [
    "dshow_input",
    "wasapi_input_capture",
    "wasapi_output_capture",
    "wasapi_process_output_capture",
    "monitor_capture",
    "game_capture",
    "ffmpeg_source",
    "vlc_source",
    "decklink-input",
    "aja_source",
    "asio_input_capture",
];

/// Une source copiée (`SourceCopyInfo`) : la source et l'élément d'où elle
/// vient (transformation, rognage, fusion, transitions…).
#[derive(Clone, Debug)]
pub struct Copied {
    pub uuid: String,
    pub item: SceneItem,
    pub canvas: Canvas,
}

/// Ce que le presse-papiers permet de coller (`getItemPasteType`).
pub fn paste_kinds(doc: &Doc, clip: &[Copied]) -> (bool, bool) {
    let all: Vec<Source> = doc.coll.sources().into_iter().chain(doc.coll.groups()).collect();
    let (mut reference, mut duplicate) = (true, true);
    let mut any = false;
    for c in clip {
        let Some(s) = all.iter().find(|s| s.uuid == c.uuid) else { continue };
        any = true;
        if NO_DUPLICATE.contains(&s.id.as_str()) {
            duplicate = false;
        }
        if s.is_group() {
            reference = false;
        }
    }
    (any && reference, any && duplicate)
}

impl Doc {
    pub(crate) fn source_by_uuid(&self, uuid: &str) -> Option<Source> {
        self.coll.sources().into_iter().chain(self.coll.groups()).find(|s| s.uuid == uuid).or_else(|| {
            // Périphériques audio globaux (Audio du bureau, Micro/Aux).
            crate::model::GLOBAL_AUDIO
                .iter()
                .filter_map(|k| self.coll.data.get_obj(k))
                .find(|d| d.get_string("uuid") == uuid)
                .map(Source::from_data)
        })
    }

    /// `obs_source_duplicate` pour une source ordinaire : réglages, volume,
    /// sourdine, pistes, décalage, drapeaux, réglages privés et filtres ; le
    /// reste prend les valeurs d'`obs_source_create`.
    fn duplicate_plain(&self, s: &Source, name: &str) -> Source {
        let mut n = Source::from_data(&self.new_source_data(name, &s.id, &s.versioned_id));
        n.settings = s.settings.clone();
        n.mixers = s.mixers;
        n.sync = s.sync;
        n.volume = s.volume;
        n.muted = s.muted;
        n.flags = s.flags;
        n.private_settings = s.private_settings.clone();
        n.filters = self.duplicate_filters(&[], &s.filters);
        n
    }

    /// `obs_scene_duplicate` d'un groupe (`OBS_SCENE_DUP_COPY`) : mêmes
    /// réglages de taille, filtres et réglages privés ; les éléments
    /// gardent leurs sources (jamais dupliquées dans un groupe) et sont
    /// renumérotés dans l'ordre, comme `obs_scene_add`.
    fn duplicate_group(&self, s: &Source, name: &str) -> Source {
        let mut n = Source::from_data(&self.new_source_data(name, &s.id, &s.versioned_id));
        let mut settings = Data::new();
        settings.set_bool("custom_size", s.settings.get_bool("custom_size"));
        settings.set_int("cx", s.settings.get_int("cx"));
        settings.set_int("cy", s.settings.get_int("cy"));
        let mut items = DataArray::new();
        let mut count = 0;
        if let Some(a) = s.settings.get_array("items") {
            for it in a.iter() {
                count += 1;
                let mut it = it.clone();
                it.set_int("id", count);
                items.push(it);
            }
        }
        settings.set_array("items", items);
        settings.set_int("id_counter", count);
        n.settings = settings;
        n.private_settings = s.private_settings.clone();
        n.filters = self.duplicate_filters(&[], &s.filters);
        n
    }

    /// `duplicate_filters` : copies des filtres de `from` pour une source
    /// qui a déjà `existing` ; un nom déjà pris devient « nom 2 », « nom 3 »…
    /// Dans le fichier, les copies suivent les filtres existants.
    fn duplicate_filters(&self, existing: &[Source], from: &[Source]) -> Vec<Source> {
        let mut out: Vec<Source> = existing.to_vec();
        for f in from {
            let taken = |n: &str, out: &[Source]| out.iter().any(|o| o.name == n);
            let mut name = f.name.clone();
            let mut inc = 0;
            while taken(&name, &out) {
                inc += 1;
                name = format!("{} {}", f.name, inc + 1);
            }
            let mut d = self.duplicate_plain(f, &name);
            d.enabled = f.enabled;
            d.filters.clear();
            out.push(d);
        }
        out
    }

    /// `obs_source_copy_filters` (Coller les filtres). Rend `false` si rien
    /// n'a changé.
    pub fn paste_filters(&mut self, from: &str, to: &str) -> bool {
        if from == to {
            return false;
        }
        let (Some(src), Some(dst)) = (self.source_by_uuid(from), self.source_by_uuid(to)) else { return false };
        if src.filters.is_empty() {
            return false;
        }
        let filters = self.duplicate_filters(&dst.filters, &src.filters);
        let label = if src.filters.len() == 1 {
            format!("Copier le filtre de « {} » vers « {} »", src.name, dst.name)
        } else {
            format!("Copier les filtres de « {} » vers « {} »", src.name, dst.name)
        };
        self.edit_source(&label, to, |s| s.filters = filters)
    }

    /// Un filtre et la source qui le porte, cherchés partout.
    pub fn filter_by_uuid(&self, uuid: &str) -> Option<(Source, Source)> {
        let mut all = self.coll.sources();
        all.extend(self.coll.groups());
        for key in crate::model::GLOBAL_AUDIO {
            if let Some(d) = self.coll.data.get_obj(key) {
                all.push(Source::from_data(d));
            }
        }
        all.into_iter().find_map(|s| {
            let f = s.filters.iter().find(|f| f.uuid == uuid)?.clone();
            Some((s, f))
        })
    }

    /// Ajoute un filtre neuf en fin de liste (`obs_source_create` puis
    /// `obs_source_filter_add`) ; rend son UUID.
    pub fn add_filter(&mut self, parent: &str, id: &str, versioned: &str, name: &str) -> Option<String> {
        let f = Source::from_data(&self.new_source_data(name, id, versioned));
        let uuid = f.uuid.clone();
        self.edit_source(&format!("Ajouter « {name} »"), parent, |s| s.filters.push(f)).then_some(uuid)
    }

    /// « Dupliquer » de la fenêtre Filtres : `obs_source_duplicate` puis
    /// l'état activé du modèle.
    pub fn duplicate_filter(&mut self, parent: &str, filter: &str, name: &str) -> Option<String> {
        let src = self.source_by_uuid(parent)?;
        let from = src.filters.iter().find(|f| f.uuid == filter)?;
        let mut d = self.duplicate_plain(from, name);
        d.enabled = from.enabled;
        d.filters.clear();
        let uuid = d.uuid.clone();
        self.edit_source(&format!("Ajouter « {name} »"), parent, |s| s.filters.push(d)).then_some(uuid)
    }

    fn filter_name(&self, parent: &str, filter: &str) -> Option<(String, String)> {
        let src = self.source_by_uuid(parent)?;
        let f = src.filters.iter().find(|f| f.uuid == filter)?;
        Some((src.name.clone(), f.name.clone()))
    }

    /// Filtre posé par une source sur une autre (`obs_source_filter_add`
    /// d'un module), sans étape d'annulation.
    pub fn add_filter_quiet(&mut self, parent: &str, id: &str, name: &str, settings: Data) -> Option<String> {
        let mut f = Source::from_data(&self.new_source_data(name, id, id));
        f.settings = settings;
        let uuid = f.uuid.clone();
        self.edit_source_quiet(parent, |s| s.filters.push(f)).then_some(uuid)
    }

    /// Filtres retirés par un module (`obs_source_filter_remove`), sans
    /// étape d'annulation.
    pub fn remove_filters_quiet(&mut self, parent: &str, drop: impl Fn(&Source) -> bool) -> bool {
        self.edit_source_quiet(parent, |s| s.filters.retain(|f| !drop(f)))
    }

    pub fn remove_filter(&mut self, parent: &str, filter: &str) -> bool {
        let Some((_, name)) = self.filter_name(parent, filter) else { return false };
        self.edit_source(&format!("Supprimer « {name} »"), parent, |s| s.filters.retain(|f| f.uuid != filter))
    }

    pub fn rename_filter(&mut self, parent: &str, filter: &str, name: &str) -> bool {
        self.edit_source(&format!("Renommer « {name} »"), parent, |s| {
            if let Some(f) = s.filters.iter_mut().find(|f| f.uuid == filter) {
                f.name = name.to_owned();
            }
        })
    }

    /// Case de visibilité d'un filtre (`obs_source_set_enabled`).
    pub fn set_filter_enabled(&mut self, parent: &str, filter: &str, on: bool) -> bool {
        let Some((src, name)) = self.filter_name(parent, filter) else { return false };
        let label = if on {
            format!("Afficher « {name} » dans « {src} »")
        } else {
            format!("Masquer « {name} » dans « {src} »")
        };
        self.edit_source(&label, parent, |s| {
            if let Some(f) = s.filters.iter_mut().find(|f| f.uuid == filter) {
                f.enabled = on;
            }
        })
    }

    /// Monter ou descendre un filtre parmi ceux de sa liste
    /// (`move_filter_dir` : les filtres de l'autre liste sont sautés).
    pub fn move_filter(&mut self, parent: &str, filter: &str, up: bool) -> bool {
        let Some((src, name)) = self.filter_name(parent, filter) else { return false };
        let label = if up {
            format!("Monter « {name} » d'un cran dans « {src} »")
        } else {
            format!("Descendre « {name} » d'un cran dans « {src} »")
        };
        self.edit_source(&label, parent, |s| {
            let kind = |f: &Source| crate::props_filters::is_async(filter_type(f));
            let Some(i) = s.filters.iter().position(|f| f.uuid == filter) else { return };
            let k = kind(&s.filters[i]);
            let to = if up {
                (0..i).rev().find(|&j| kind(&s.filters[j]) == k)
            } else {
                (i + 1..s.filters.len()).find(|&j| kind(&s.filters[j]) == k)
            };
            if let Some(j) = to {
                let f = s.filters.remove(i);
                s.filters.insert(j, f);
            }
        })
    }

    /// Réglages d'un filtre (`FilterChangeUndoRedo`) ; les changements
    /// rapprochés du même filtre forment une seule étape.
    pub fn edit_filter(&mut self, parent: &str, filter: &str, f: impl FnOnce(&mut Data)) -> bool {
        let Some((_, name)) = self.filter_name(parent, filter) else { return false };
        self.edit_source(&format!("les modifications du filtre pour « {name} »"), parent, |s| {
            if let Some(x) = s.filters.iter_mut().find(|x| x.uuid == filter) {
                f(&mut x.settings);
            }
        })
    }

    /// Valeurs posées par les rappels du filtre, sans étape d'annulation.
    pub fn edit_filter_quiet(&mut self, parent: &str, filter: &str, f: impl FnOnce(&mut Data)) -> bool {
        self.edit_source_quiet(parent, |s| {
            if let Some(x) = s.filters.iter_mut().find(|x| x.uuid == filter) {
                f(&mut x.settings);
            }
        })
    }

    /// Coller un filtre copié (`obs_source_copy_single_filter`) : refusé
    /// si la source n'a pas ce qu'il demande, nom libre « nom 2 »…
    pub fn paste_filter(&mut self, filter: &str, to: &str) -> bool {
        let Some((_, f)) = self.filter_by_uuid(filter) else { return false };
        let Some(dst) = self.source_by_uuid(to) else { return false };
        let flags = crate::props_filters::info(filter_type(&f)).map_or(0, |t| t.flags);
        if !crate::props_filters::source_accepts(crate::props_filters::source_flags(&dst.id), flags) {
            return false;
        }
        let mut name = f.name.clone();
        let mut inc = 0;
        while dst.filters.iter().any(|x| x.name == name) {
            inc += 1;
            name = format!("{} {}", f.name, inc + 1);
        }
        let mut d = self.duplicate_plain(&f, &name);
        d.enabled = f.enabled;
        d.filters.clear();
        let label = format!("Copier le filtre de « {} » vers « {} »", f.name, dst.name);
        self.edit_source(&label, to, |s| s.filters.push(d))
    }

    /// Colle une source copiée dans `scene` (`pasteSceneItem`) : une
    /// référence, ou un doublon (`name 2`…). Rend l'UUID collé et le numéro
    /// de l'élément ; `None` si la source n'existe plus ou ne peut pas être
    /// collée là.
    pub fn paste(&mut self, scene: &str, c: &Copied, duplicate: bool) -> Option<(String, i64)> {
        let src = self.source_by_uuid(&c.uuid)?;
        // Pas deux références du même groupe dans une scène.
        if !duplicate
            && src.is_group()
            && self.read_scene(scene).is_some_and(|(_, sc)| sc.items.iter().any(|i| i.source_uuid == src.uuid))
        {
            return None;
        }
        let label = if duplicate {
            format!("Coller les sources dans « {scene} »")
        } else {
            format!("Coller les références de sources dans « {scene} »")
        };
        let uuid = if duplicate && !src.is_scene() && !NO_DUPLICATE.contains(&src.id.as_str()) {
            let name = self.unique_name(&src.name);
            let (new, key) = if src.is_group() {
                (self.duplicate_group(&src, &name), "groups")
            } else {
                (self.duplicate_plain(&src, &name), "sources")
            };
            let uuid = new.uuid.clone();
            self.begin(&label);
            self.push_source(new.to_data(), key);
            uuid
        } else {
            // Une scène se colle toujours en référence (`obs_source_duplicate`).
            src.uuid.clone()
        };
        let info = c.item.info(c.canvas);
        let from = c.item.clone();
        let id = self.add_item_as(&label, scene, &uuid, |it, canvas| {
            it.set_info(&info, canvas);
            it.crop = from.crop;
            it.blend_method = from.blend_method;
            it.blend_type = from.blend_type;
            it.scale_filter = from.scale_filter;
            // Les transitions sont recréées sous le nom de leur type.
            let copy = |t: &obs_scene::ItemTransition| obs_scene::ItemTransition {
                transition: t.transition.as_ref().map(|r| obs_scene::TransitionRef { name: r.id.clone(), ..r.clone() }),
                duration: t.duration,
            };
            it.show_transition = copy(&from.show_transition);
            it.hide_transition = copy(&from.hide_transition);
            it.visible = from.visible;
            it.private_settings = from.private_settings.clone();
        })?;
        Some((uuid, id))
    }
}

/// Copie du fichier avant la première écriture de la session.
fn backup(path: &Path) -> std::io::Result<()> {
    let Some(base) = std::env::var_os("APPDATA") else { return Ok(()) };
    let dir = PathBuf::from(base).join("obs-rs-studio").join("sauvegardes");
    std::fs::create_dir_all(&dir)?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    std::fs::copy(path, dir.join(format!("{stem}_{stamp}.json")))?;
    Ok(())
}

/// OBS est-il ouvert ? Il réécrit la collection en se fermant.
pub fn obs_running(sys: &mut sysinfo::System) -> bool {
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| {
        let n = p.name().to_string_lossy().to_ascii_lowercase();
        n == "obs64.exe" || n == "obs32.exe" || n == "obs.exe"
    })
}

/// Identifiant versionné d'un filtre (l'ancien format n'en a pas).
pub(crate) fn filter_type(f: &Source) -> &str {
    if f.versioned_id.is_empty() { &f.id } else { &f.versioned_id }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "00000000-0000-4000-8000-00000000000a";
    const B: &str = "00000000-0000-4000-8000-00000000000b";
    const IMG: &str = "00000000-0000-4000-8000-0000000000c1";
    const SEULE: &str = "00000000-0000-4000-8000-0000000000c2";

    fn doc() -> Doc {
        let json = r#"{
            "name": "Essai",
            "current_scene": "A", "current_program_scene": "A",
            "scene_order": [{"name": "A"}, {"name": "B"}],
            "sources": [
                {"name": "A", "uuid": "00000000-0000-4000-8000-00000000000a", "id": "scene", "versioned_id": "scene", "prev_ver": 520093699,
                 "settings": {"id_counter": 2, "custom_size": false, "items": [
                    {"name": "Image", "source_uuid": "00000000-0000-4000-8000-0000000000c1", "id": 1, "visible": true, "locked": false},
                    {"name": "B", "source_uuid": "00000000-0000-4000-8000-00000000000b", "id": 2, "visible": true, "locked": false}]}},
                {"name": "B", "uuid": "00000000-0000-4000-8000-00000000000b", "id": "scene", "versioned_id": "scene",
                 "settings": {"id_counter": 1, "custom_size": false, "items": [
                    {"name": "Seule", "source_uuid": "00000000-0000-4000-8000-0000000000c2", "id": 1, "visible": true, "locked": false}]}},
                {"name": "Image", "uuid": "00000000-0000-4000-8000-0000000000c1", "id": "image_source", "versioned_id": "image_source", "settings": {}},
                {"name": "Seule", "uuid": "00000000-0000-4000-8000-0000000000c2", "id": "color_source", "versioned_id": "color_source_v3", "settings": {}}
            ]}"#;
        let data = Data::from_json(json).unwrap();
        Doc::from_collection(Path::new("essai.json"), SceneCollection::from_data(data), true)
    }

    fn items(d: &Doc, scene: &str) -> Vec<String> {
        d.read_scene(scene).unwrap().1.items.iter().map(|i| i.name.clone()).collect()
    }

    #[test]
    fn scenes_ajout_copie_ordre_suppression() {
        let mut d = doc();
        let n = d.add_scene("A", Some("A"));
        assert_eq!(n, "A 2");
        assert_eq!(d.coll.scene_order(), vec!["A", "A 2", "B"]);
        let c = d.duplicate_scene("A").unwrap();
        assert_eq!(c, "A 3");
        assert_eq!(items(&d, "A 3"), vec!["Image", "B"]);
        assert!(d.move_scene("B", Move::Top));
        assert_eq!(d.coll.scene_order()[0], "B");
        // B supprimée : A ne l'imbrique plus, sa source « Seule » disparaît.
        assert!(d.remove_scene("B"));
        assert_eq!(items(&d, "A"), vec!["Image"]);
        assert!(!d.coll.sources().iter().any(|s| s.uuid == SEULE));
        // « Image » reste : A et A 3 l'utilisent encore.
        assert!(d.coll.sources().iter().any(|s| s.uuid == IMG));
    }

    #[test]
    fn renommer_partout_et_annuler() {
        let mut d = doc();
        assert_eq!(d.rename(B, "A"), Err("ce nom est déjà pris"));
        d.rename(B, "Discussion").unwrap();
        assert_eq!(d.coll.scene_order(), vec!["A", "Discussion"]);
        assert_eq!(items(&d, "A"), vec!["Image", "Discussion"]);
        assert!(d.undo());
        assert_eq!(d.coll.scene_order(), vec!["A", "B"]);
        assert!(d.redo());
        assert_eq!(items(&d, "A")[1], "Discussion");
    }

    /// `move_filter_source_rename`, `move_source_source_rename` : le filtre
    /// de surcharge et le filtre « Move Source » qui visaient « Image »
    /// suivent son nouveau nom, et l'annulation le rend.
    #[test]
    fn renommer_suit_le_filtre_de_surcharge_move() {
        let mut d = doc();
        let f = Source::from_data(
            &Data::from_json(
                r#"{"name": "S", "uuid": "00000000-0000-4000-8000-0000000000f1",
                "id": "move_transition_override_filter", "versioned_id": "move_transition_override_filter",
                "enabled": true, "settings": {"source": "Image"}}"#,
            )
            .unwrap(),
        );
        let mut m = f.clone();
        m.uuid = "00000000-0000-4000-8000-0000000000f2".into();
        m.id = crate::move_filter::SOURCE_ID.into();
        d.edit_source_quiet(A, |s| s.filters.extend([f, m]));
        let target = |d: &Doc| -> Vec<String> {
            d.source_by_uuid(A).unwrap().filters.iter().map(|f| f.settings.get_string("source").to_owned()).collect()
        };
        d.rename(IMG, "Photo").unwrap();
        assert_eq!(target(&d), ["Photo", "Photo"]);
        assert!(d.undo());
        assert_eq!(target(&d), ["Image", "Image"]);
    }

    #[test]
    fn elements_visibilite_ordre_ajout() {
        let mut d = doc();
        assert!(d.set_visible("A", 1, false));
        assert!(!d.read_scene("A").unwrap().1.items[0].visible);
        assert!(d.move_item("A", 1, Move::Top));
        assert_eq!(items(&d, "A"), vec!["B", "Image"]);
        // A ne peut pas s'imbriquer elle-même, ni B qui la contiendrait.
        assert_eq!(d.add_item("A", A), None);
        let (uuid, id) = d.add_new_source("B", "color_source", "Couleur", true).unwrap();
        assert_eq!(id, 2);
        let s = d.coll.sources().into_iter().find(|s| s.uuid == uuid).unwrap();
        assert_eq!((s.versioned_id.as_str(), s.mixers, s.volume), ("color_source_v3", 0xFF, 1.0));
        assert!(d.remove_item("B", 2));
        assert!(!d.coll.sources().iter().any(|s| s.uuid == uuid));
        // Tout se défait dans l'ordre.
        while d.undo() {}
        assert_eq!(items(&d, "A"), vec!["Image", "B"]);
        assert!(d.read_scene("A").unwrap().1.items[0].visible);
    }

    #[test]
    fn ecriture_silencieuse_sans_etape() {
        let mut d = doc();
        assert!(d.edit_source_quiet(IMG, |s| s.settings.set_string("last_resolution", "1920x1080")));
        assert_eq!(d.undo_label(), None);
        assert!(d.is_dirty());
        // Rien de neuf : pas d'écriture.
        assert!(!d.edit_source_quiet(IMG, |s| s.settings.set_string("last_resolution", "1920x1080")));
        let src = d.source_by_uuid(IMG).unwrap();
        assert_eq!(src.settings.get_string("last_resolution"), "1920x1080");
    }

    #[test]
    fn peripheriques_globaux_comme_reset_audio_device() {
        let mut d = doc();
        // Désactivé et absent : rien.
        assert!(!d.reset_audio_device("AuxAudioDevice1", "wasapi_input_capture", "disabled", "Mic/Aux"));
        assert!(d.reset_audio_device("AuxAudioDevice1", "wasapi_input_capture", "default", "Mic/Aux"));
        let g = Source::from_data(d.coll.data.get_obj("AuxAudioDevice1").unwrap());
        assert_eq!((g.name.as_str(), g.id.as_str()), ("Mic/Aux", "wasapi_input_capture"));
        assert_eq!(g.settings.get_string("device_id"), "default");
        assert_eq!((g.mixers, g.volume), (0xFF, 1.0));
        assert_eq!(d.undo_label(), None);
        // Nom déjà pris : « Mic/Aux (2) ».
        assert!(d.reset_audio_device("AuxAudioDevice2", "wasapi_input_capture", "{x}", "Mic/Aux"));
        assert_eq!(d.coll.data.get_obj("AuxAudioDevice2").unwrap().get_string("name"), "Mic/Aux (2)");
        // Même périphérique : rien ; autre : réglage changé, même source.
        assert!(!d.reset_audio_device("AuxAudioDevice2", "wasapi_input_capture", "{x}", "Mic/Aux"));
        assert!(d.reset_audio_device("AuxAudioDevice1", "wasapi_input_capture", "{y}", "Mic/Aux"));
        let g2 = Source::from_data(d.coll.data.get_obj("AuxAudioDevice1").unwrap());
        assert_eq!((g2.uuid, g2.settings.get_string("device_id")), (g.uuid, "{y}"));
        assert!(d.reset_audio_device("AuxAudioDevice1", "wasapi_input_capture", "disabled", "Mic/Aux"));
        assert!(d.coll.data.get_obj("AuxAudioDevice1").is_none());
    }

    #[test]
    fn enregistre_puis_relit() {
        let dir = std::env::temp_dir().join(format!("obs-rs-doc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Essai.json");
        doc().coll.save(&path).unwrap();
        let mut d = Doc::open(&path, false).unwrap();
        // La copie de sauvegarde irait dans %APPDATA% : pas pendant les tests.
        d.backed_up = true;
        d.add_scene("Pause", None);
        d.set_visible("A", 1, false);
        d.save_now();
        assert!(!d.is_dirty() && d.error.is_none());
        let back = Doc::open(&path, true).unwrap();
        assert_eq!(back.coll.scene_order(), vec!["A", "B", "Pause"]);
        assert!(!back.read_scene("A").unwrap().1.items[0].visible);
        assert!(dir.join("Essai.json.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn glisser_deposer() {
        let mut d = doc();
        d.add_scene("C", None);
        // Liste : A, B, C → C en tête.
        assert!(d.move_scene_to("C", 0));
        assert_eq!(d.coll.scene_order(), vec!["C", "A", "B"]);
        assert!(!d.move_scene_to("C", 0));
        // Liste affichée de A : B (haut), Image (bas) → Image en haut.
        assert!(d.move_item_to("A", 1, 0));
        assert_eq!(items(&d, "A"), vec!["B", "Image"]);
        assert!(d.move_item_to("A", 1, 1));
        assert_eq!(items(&d, "A"), vec!["Image", "B"]);
    }

    #[test]
    fn lecture_seule_n_ecrit_rien() {
        let mut d = doc();
        d.add_scene("X", None);
        d.save_now();
        assert!(!d.is_dirty() && d.saved_at.is_none());
    }

    #[test]
    fn copier_coller_reference_doublon_et_filtres() {
        let mut d = doc();
        // « Seule » avec un filtre et une transformation.
        d.edit_source("essai", SEULE, |s| {
            s.volume = 0.5;
            s.balance = 0.2;
            let mut f = Source::from_data(&Data::new());
            f.name = "Gain".into();
            f.uuid = "00000000-0000-4000-8000-0000000000f1".into();
            f.id = "gain_filter".into();
            f.versioned_id = "gain_filter".into();
            f.enabled = false;
            s.filters = vec![f];
        });
        d.edit_item("essai", "B", 1, |it, c| {
            it.set_abs_pos(Vec2::new(100.0, 50.0), c);
            it.rot = 30.0;
        });
        let (item, canvas) = {
            let (_, s) = d.read_scene("B").unwrap();
            (s.items[0].clone(), s.canvas(d.base()))
        };
        let c = Copied { uuid: SEULE.into(), item, canvas };
        assert_eq!(paste_kinds(&d, std::slice::from_ref(&c)), (true, true));

        // Référence : même source, même transformation, en haut de A.
        let (u, _) = d.paste("A", &c, false).unwrap();
        assert_eq!(u, SEULE);
        let (_, a) = d.read_scene("A").unwrap();
        let top = a.items.last().unwrap();
        assert_eq!((top.source_uuid.as_str(), top.rot), (SEULE, 30.0));
        assert_eq!(top.absolute_pos(canvas).x, 100.0);

        // Doublon : « Seule 2 », nouvel UUID, réglages copiés sauf la balance.
        let (u2, _) = d.paste("A", &c, true).unwrap();
        assert_ne!(u2, SEULE);
        let dup = d.coll.sources().into_iter().find(|s| s.uuid == u2).unwrap();
        assert_eq!(dup.name, "Seule 2");
        assert_eq!((dup.volume, dup.balance), (0.5, 0.5));
        assert_eq!(dup.filters.len(), 1);
        assert_eq!(dup.filters[0].name, "Gain");
        assert!(!dup.filters[0].enabled);
        assert_ne!(dup.filters[0].uuid, "00000000-0000-4000-8000-0000000000f1");
        // Une seule étape d'annulation par collage.
        assert_eq!(d.undo_label(), Some("Coller les sources dans « A »"));
        assert!(d.undo());
        assert!(!d.coll.sources().iter().any(|s| s.uuid == u2));

        // Coller les filtres sur Image ; deux fois : « Gain 2 ».
        assert!(d.paste_filters(SEULE, IMG));
        d.new_step();
        assert!(d.paste_filters(SEULE, IMG));
        let img = d.coll.sources().into_iter().find(|s| s.uuid == IMG).unwrap();
        let names: Vec<_> = img.filters.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["Gain", "Gain 2"]);
        assert!(!d.paste_filters(IMG, IMG));
    }

    #[test]
    fn capture_collee_en_reference_seulement() {
        let mut d = doc();
        d.edit_source("essai", IMG, |s| s.id = "dshow_input".into());
        let (item, canvas) = {
            let (_, s) = d.read_scene("A").unwrap();
            (s.items[0].clone(), s.canvas(d.base()))
        };
        let c = Copied { uuid: IMG.into(), item, canvas };
        assert_eq!(paste_kinds(&d, std::slice::from_ref(&c)), (true, false));
        // Même demandé en doublon, une capture reste une référence.
        let (u, _) = d.paste("B", &c, true).unwrap();
        assert_eq!(u, IMG);
    }
}
