//! « Source Clone » 0.2.3 d'Exeldro (`source-clone.c`) : une source qui
//! reprend l'image (et, au choix, le son) d'une autre source, de la scène
//! au programme ou de la scène d'avant, avec ou sans ses filtres, en
//! pleine taille ou réduite dans un tampon (moitié, tiers, quart).
//!
//! La cible est résolue comme le module : par son nom (dans le canevas
//! choisi, puis parmi toutes les sources) quand les réglages changent, et
//! gardée par son identifiant ensuite (un nom introuvable garde l'ancienne
//! cible ; un renommage la suit). Le rendu est dans `video.rs`
//! (`clone_content`), le son dans `audio.rs` (`follow_clone`).

use crate::model::Loaded;
use obs_data::Data;
use obs_properties::{ComboFormat, ComboType, ListValue, Properties, PropertyContainer, TextType};
use obs_scene::Source;

pub(crate) const ID: &str = "source-clone";
/// `SourceClone` de `en-US.ini` (le module n'a pas de traduction).
pub(crate) const NAME: &str = "Source Clone";

/// `enum clone_type`
pub(crate) const CLONE_SOURCE: i64 = 0;
pub(crate) const CLONE_CURRENT_SCENE: i64 = 1;
pub(crate) const CLONE_PREVIOUS_SCENE: i64 = 2;

/// `MAIN_CANVAS_NAME` de libobs.
const MAIN_CANVAS: &str = "Main";

const PLUGIN_INFO: &str = "<a href=\"https://obsproject.com/forum/resources/source-clone.1632/\">Source Clone</a> (0.2.3) by <a href=\"https://www.exeldro.com\">Exeldro</a>";

const AUDIO: u32 = 1 << 1;
const ASYNC: u32 = 1 << 2;
const CUSTOM_DRAW: u32 = 1 << 3;
const COMPOSITE: u32 = 1 << 6;

/// `source_clone_defaults`
pub(crate) fn defaults(s: &mut Data) {
    s.set_default_bool("audio", false);
}

/// `obs_source_get_output_flags` d'une source de la collection.
pub(crate) fn flags_of(src: &Source) -> u32 {
    if src.is_scene() || src.is_group() {
        // `scene_info` / `group_info`
        return 1 | CUSTOM_DRAW | COMPOSITE;
    }
    crate::ws_requests::output_flags(&src.versioned_id)
}

/// Une source vue par le module : identifiant, nom, drapeaux.
#[derive(Clone, Debug)]
struct Entry {
    uuid: String,
    name: String,
    flags: u32,
}

impl Entry {
    fn of(s: &Source) -> Self {
        Self { uuid: s.uuid.clone(), name: s.name.clone(), flags: flags_of(s) }
    }
}

/// Ce que le module lit de libobs : sources publiques, canaux audio,
/// canevas nommés et leurs scènes, autres clones.
#[derive(Clone, Debug, Default)]
pub(crate) struct Names {
    /// `obs_enum_sources` : entrées et groupes publics, canaux audio compris.
    inputs: Vec<Entry>,
    /// `obs_get_output_source(1..7)`
    globals: Vec<Entry>,
    /// `obs_enum_canvases` (« Main » et les canevas non privés), avec
    /// leurs scènes (`obs_canvas_enum_scenes`).
    canvases: Vec<(String, Vec<Entry>)>,
    /// Sources « Source Clone » : identifiant, nom, `clone_type`, `clone`.
    clones: Vec<(String, String, i64, String)>,
}

impl Names {
    pub(crate) fn of(l: &Loaded) -> Self {
        let extra: Vec<&(obs_scene::CanvasInfo, Vec<String>)> = l.canvases.iter().collect();
        let in_extra = |n: &str| extra.iter().any(|(_, names)| names.iter().any(|x| x == n));
        let globals: Vec<Entry> = l.globals.iter().map(|(_, s)| Entry::of(s)).collect();
        let mut inputs: Vec<Entry> = l.sources.iter().filter(|s| !s.is_scene()).map(Entry::of).collect();
        inputs.extend(globals.iter().cloned());
        let main: Vec<Entry> = l.scenes.iter().filter(|(s, _)| !in_extra(&s.name)).map(|(s, _)| Entry::of(s)).collect();
        let mut canvases = vec![(MAIN_CANVAS.to_owned(), main)];
        for (info, names) in extra.iter().filter(|(i, _)| !i.private) {
            let scenes = l.scenes.iter().filter(|(s, _)| names.contains(&s.name)).map(|(s, _)| Entry::of(s)).collect();
            canvases.push((info.name.clone(), scenes));
        }
        let clones = l
            .sources
            .iter()
            .filter(|s| s.id == ID)
            .map(|s| {
                let st = &s.settings;
                (s.uuid.clone(), s.name.clone(), st.get_int("clone_type"), st.get_string("clone").to_owned())
            })
            .collect();
        Self { inputs, globals, canvases, clones }
    }

    fn canvas(&self, name: &str) -> Option<&[Entry]> {
        self.canvases.iter().find(|(c, _)| c == name).map(|(_, v)| v.as_slice())
    }

    /// `obs_get_source_by_name` : sources publiques, puis scènes du
    /// canevas principal.
    fn by_name(&self, name: &str) -> Option<&Entry> {
        self.inputs
            .iter()
            .find(|e| e.name == name)
            .or_else(|| self.canvas(MAIN_CANVAS).and_then(|v| v.iter().find(|e| e.name == name)))
    }

    /// `obs_canvas_get_source_by_name` dans `canvas` (s'il existe), puis
    /// `obs_get_source_by_name` ; jamais la source `me` elle-même.
    fn find(&self, canvas: &str, name: &str, me: &str) -> Option<&Entry> {
        let in_canvas =
            if canvas.is_empty() { None } else { self.canvas(canvas).and_then(|v| v.iter().find(|e| e.name == name)) };
        in_canvas.or_else(|| self.by_name(name)).filter(|e| e.uuid != me)
    }
}

/// État d'une source « Source Clone » (`struct source_clone`).
#[derive(Debug, Default)]
pub(crate) struct CloneState {
    /// Réglages lus par le dernier `source_clone_update`.
    settings: Option<Data>,
    /// `context->clone` : identifiant de la source clonée.
    pub(crate) target: Option<String>,
    /// `context->current_scene` (« scène précédente »).
    current_scene: Option<String>,
    clone_type: i64,
    /// `context->canvas` : nom du canevas trouvé.
    canvas: Option<String>,
    pub(crate) audio: bool,
    pub(crate) active_clone: bool,
    pub(crate) buffer_frame: u8,
    pub(crate) no_filter: bool,
    pub(crate) cx: u32,
    pub(crate) cy: u32,
    pub(crate) source_cx: u32,
    pub(crate) source_cy: u32,
    /// `context->render` : texture du tampon.
    pub(crate) tex: Option<obs_video::TexId>,
    /// `processed_frame` : tampon déjà rendu pour cette image.
    pub(crate) processed: bool,
    /// `rendering` : garde contre un clone qui se dessine lui-même.
    pub(crate) rendering: bool,
}

impl CloneState {
    /// `source_clone_create` : taille 1 × 1.
    pub(crate) fn create() -> Self {
        Self { cx: 1, cy: 1, ..Self::default() }
    }

    /// Les réglages ont-ils changé depuis le dernier `update` ?
    pub(crate) fn stale(&self, s: &Data) -> bool {
        self.settings.as_ref() != Some(s)
    }

    /// `source_clone_update`
    pub(crate) fn update(&mut self, names: &Names, me: &str, s: &Data) {
        self.settings = Some(s.clone());
        let audio_enabled = s.get_bool("audio");
        let active_clone = s.get_bool("active_clone");
        self.clone_type = s.get_int("clone_type");
        let mut async_ = true;
        let mut custom_draw = true;
        let canvas_name = s.get_string("canvas");
        self.canvas = (!canvas_name.is_empty() && names.canvas(canvas_name).is_some()).then(|| canvas_name.to_owned());
        if self.clone_type == CLONE_SOURCE {
            let name = s.get_string("clone");
            if let Some(e) = names.find(self.canvas.as_deref().unwrap_or(""), name, me) {
                async_ = e.flags & ASYNC != 0;
                custom_draw = e.flags & CUSTOM_DRAW != 0;
                if self.target.as_deref() != Some(e.uuid.as_str()) || self.audio != audio_enabled {
                    self.target = Some(e.uuid.clone());
                }
            }
        }
        self.audio = audio_enabled;
        self.active_clone = active_clone;
        self.buffer_frame = s.get_int("buffer_frame") as u8;
        self.no_filter = s.get_bool("no_filters") && !async_ && !custom_draw;
    }

    /// La scène que suivent « Scène actuelle » et « Scène précédente » :
    /// la sortie du canevas choisi, sinon la scène au programme
    /// (`obs_frontend_get_current_scene`).
    pub(crate) fn current_scene(&self, l: &Loaded, program: &str) -> Option<String> {
        let scene_uuid = |name: &str, names: Option<&[String]>| {
            l.scenes
                .iter()
                .find(|(s, _)| s.name == name && names.is_none_or(|v| v.iter().any(|n| n == name)))
                .map(|(s, _)| s.uuid.clone())
        };
        match self.canvas.as_deref() {
            Some(c) if c != MAIN_CANVAS => {
                let (info, names) = l.canvases.iter().find(|(i, _)| i.name == c)?;
                scene_uuid(&info.current_scene, Some(names))
            }
            _ => scene_uuid(program, None),
        }
    }

    /// `source_clone_video_tick` : suit la scène actuelle ou précédente,
    /// et la taille du tampon. `size_of(uuid, base)` : taille de la cible
    /// (sans ses filtres si `base`). Vrai si le tampon est à refaire.
    pub(crate) fn tick(&mut self, current: Option<String>, size_of: impl Fn(&str, bool) -> Option<(u32, u32)>) -> bool {
        self.processed = false;
        if self.clone_type == CLONE_CURRENT_SCENE {
            if self.target != current {
                self.target = current;
            }
        } else if self.clone_type == CLONE_PREVIOUS_SCENE && self.current_scene != current {
            self.target = self.current_scene.take();
            self.current_scene = current;
        }
        if self.buffer_frame == 0 {
            return false;
        }
        let b = u32::from(self.buffer_frame);
        let (mut cx, mut cy) = (b, b);
        if let Some((w, h)) = self.target.as_deref().and_then(|t| size_of(t, self.no_filter)) {
            (self.source_cx, self.source_cy) = (w, h);
            (cx, cy) = (w, h);
        }
        if self.buffer_frame > 1 {
            cx /= b;
            cy /= b;
        }
        if (cx, cy) != (self.cx, self.cy) {
            (self.cx, self.cy) = (cx, cy);
            return true;
        }
        false
    }
}

/// `source_clone_list_add_source` : insertion triée (`strcmp`).
fn add_sorted(p: &mut obs_properties::Property, name: &str) {
    let idx = p
        .list()
        .map(|d| {
            d.items.iter().take_while(|i| matches!(&i.value, ListValue::String(Some(v)) if name > v.as_str())).count()
        })
        .unwrap_or(0);
    p.list_insert(idx, Some(name), ListValue::String(Some(name.into())));
}

/// `find_same_clones` : les autres clones de la même cible (ou du même
/// type de scène), écrits dans « same_clones ».
fn same_clones(props: &mut Properties, s: &mut Data, names: &Names, me: &str) {
    let ty = s.get_int("clone_type");
    let clone = s.get_string("clone").to_owned();
    let list: Vec<&str> = names
        .clones
        .iter()
        .filter(|(uuid, _, t, c)| {
            uuid != me && if ty == CLONE_SOURCE { *t == CLONE_SOURCE && *c == clone } else { *t == ty }
        })
        .map(|(_, n, _, _)| n.as_str())
        .collect();
    let on = !list.is_empty();
    if on {
        s.set_string("same_clones", &list.join("\n"));
    } else {
        s.unset_user_value("same_clones");
    }
    if let Some(p) = props.get_mut("same_clones") {
        p.set_visible(on);
    }
}

/// `source_clone_source_changed`
fn source_changed(props: &mut Properties, s: &mut Data, names: &Names, me: &str) {
    let e = names.find(s.get_string("canvas"), s.get_string("clone"), me);
    let (async_, custom_draw) = e.map_or((true, true), |e| (e.flags & ASYNC != 0, e.flags & CUSTOM_DRAW != 0));
    if let Some(p) = props.get_mut("no_filters") {
        p.set_visible(!async_ && !custom_draw);
    }
    same_clones(props, s, names, me);
}

/// `source_clone_properties` (libellés en français).
pub(crate) fn properties(l: &Loaded, me: &str) -> Properties {
    let names = std::sync::Arc::new(Names::of(l));
    let me = me.to_owned();
    let mut props = Properties::new();
    if let Some(p) = props.add_list("clone_type", "Type de clone", ComboType::List, ComboFormat::Int) {
        p.list_add_int("Source", CLONE_SOURCE);
        p.list_add_int("Scène actuelle", CLONE_CURRENT_SCENE);
        p.list_add_int("Scène précédente", CLONE_PREVIOUS_SCENE);
        let (n, me) = (names.clone(), me.clone());
        // `source_clone_type_changed`
        p.set_modified_callback(move |props, _, s| {
            let clone_source = s.get_int("clone_type") == CLONE_SOURCE;
            if let Some(p) = props.get_mut("clone") {
                p.set_visible(clone_source);
            }
            if clone_source {
                source_changed(props, s, &n, &me);
            } else {
                same_clones(props, s, &n, &me);
            }
            true
        });
    }
    if let Some(p) = props.add_list("canvas", "Canevas", ComboType::List, ComboFormat::String) {
        for (c, _) in &names.canvases {
            add_sorted(p, c);
        }
        p.list_insert(0, Some(""), ListValue::String(Some("".into())));
        let n = names.clone();
        // `source_clone_canvas_changed` : la liste des sources refaite,
        // sans l'entrée vide (le module l'insère dans une liste nulle).
        p.set_modified_callback(move |props, _, s| {
            let canvas = s.get_string("canvas").to_owned();
            let Some(clone) = props.get_mut("clone") else { return true };
            clone.list_clear();
            let scenes = if canvas.is_empty() { None } else { n.canvas(&canvas) };
            for e in scenes.or(n.canvas(MAIN_CANVAS)).unwrap_or_default() {
                add_sorted(clone, &e.name);
            }
            for e in n.inputs.iter().chain(&n.globals) {
                add_sorted(clone, &e.name);
            }
            true
        });
    }
    if let Some(p) = props.add_list("clone", "Clone", ComboType::Editable, ComboFormat::String) {
        for e in &names.inputs {
            add_sorted(p, &e.name);
        }
        for (_, scenes) in &names.canvases {
            for e in scenes {
                add_sorted(p, &e.name);
            }
        }
        for e in &names.globals {
            add_sorted(p, &e.name);
        }
        p.list_insert(0, Some(""), ListValue::String(Some("".into())));
        let (n, me) = (names.clone(), me.clone());
        p.set_modified_callback(move |props, _, s| {
            source_changed(props, s, &n, &me);
            true
        });
    }
    props.add_bool("audio", "Audio");
    if let Some(p) = props.add_list("buffer_frame", "Tampon vidéo", ComboType::List, ComboFormat::Int) {
        p.list_add_int("Aucun", 0);
        p.list_add_int("Complet", 1);
        p.list_add_int("Moitié", 2);
        p.list_add_int("Tiers", 3);
        p.list_add_int("Quart", 4);
    }
    props.add_bool("active_clone", "Clone actif");
    props.add_bool("no_filters", "Sans filtres");
    if let Some(p) = props.add_text("same_clones", "Mêmes clones", TextType::Info) {
        p.set_visible(false);
    }
    props.add_text("plugin_info", PLUGIN_INFO, TextType::Info);
    props
}

/// `source_clone_save` après un renommage : le nom de la cible suit.
pub(crate) fn rename_in_settings(s: &mut Data, old: &str, new: &str) {
    if s.get_int("clone_type") == CLONE_SOURCE && s.get_string("clone") == old {
        s.set_string("clone", new);
    }
}

/// La source a-t-elle du son à reprendre (`obs_source_set_audio_active`) :
/// « Audio » coché et une cible qui en a.
pub(crate) fn audio_active(l: &Loaded, target: Option<&str>) -> bool {
    let Some(t) = target else { return false };
    let src = l.source(t).or_else(|| l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == t));
    src.is_some_and(|s| flags_of(s) & AUDIO != 0)
}

impl crate::App {
    /// Source dont « Source Clone » `uuid` reprend le son : sa cible, si
    /// « Audio » est coché et que la cible en a.
    pub(crate) fn clone_audio_target(&self, uuid: &str) -> Option<String> {
        let l = self.loaded.as_ref().ok()?;
        let src = l.source(uuid)?;
        if !src.settings.get_bool("audio") {
            return None;
        }
        let target = self.video.as_ref()?.clone_targets().remove(uuid)?.0;
        audio_active(l, Some(&target)).then_some(target)
    }

    /// Chaque image : la tranche d'un « Source Clone » apparaît ou
    /// disparaît avec le son de sa cible (`obs_source_set_audio_active`),
    /// et suit la cible quand elle change (`source_clone_switch_source`).
    pub(crate) fn follow_clone_audio(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let mut scenes = vec![self.scene.as_str()];
        if self.studio && self.program != self.scene {
            scenes.push(self.program.as_str());
        }
        let shown: Vec<String> = scenes
            .into_iter()
            .flat_map(|n| l.sources_in_scene(n))
            .filter(|s| s.id == ID && s.settings.get_bool("audio"))
            .map(|s| s.uuid.clone())
            .collect();
        let stale =
            shown.iter().any(|u| self.strips.iter().any(|s| s.uuid == *u) != self.clone_audio_target(u).is_some())
                || self.strips.iter().any(|s| s.kind == ID && !shown.contains(&s.uuid));
        if stale {
            self.rebuild_strips();
        }
        let targets: Vec<Option<String>> =
            self.strips.iter().map(|s| (s.kind == ID).then(|| self.clone_audio_target(&s.uuid)).flatten()).collect();
        for (s, t) in self.strips.iter_mut().zip(targets) {
            if s.kind == ID {
                s.follow_clone(t.as_deref());
            }
        }
    }
}

#[cfg(test)]
mod tests;
