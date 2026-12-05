//! Raccourcis des scènes et des groupes : « Passer à la scène », que
//! l'interface d'OBS enregistre pour chaque scène (`OBSBasic::AddScene`),
//! puis la paire « Afficher » / « Cacher » de chaque élément
//! (`init_hotkeys` de scene.c, `libobs.show_scene_item.<id>`). Leurs
//! touches sont dans « hotkeys » de la scène ou du groupe.

use obs_data::Data;
use obs_hotkey::{ContextId, HotkeyId, Hotkeys, PairFn, PairId, RegistererType};
use obs_scene::{Scene, Source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// `Basic.Hotkeys.SelectScene`
pub(crate) const SELECT_SCENE: &str = "Passer à la scène";
/// `SceneItemShow` et `SceneItemHide` (`%1` : nom de la source).
const SHOW: &str = "Afficher '%1'";
const HIDE: &str = "Cacher '%1'";

/// Ce qu'un raccourci demande à l'interface, appliqué à l'image suivante.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// `SetCurrentScene(source, false)` : programme hors mode studio,
    /// aperçu en mode studio.
    Select(String),
    /// `obs_sceneitem_set_visible` d'un élément (scène par identifiant).
    Visible { scene: String, id: i64, visible: bool },
}

pub(crate) type Queue = Arc<Mutex<Vec<Action>>>;

fn push(q: &Queue, a: Action) {
    q.lock().unwrap_or_else(|e| e.into_inner()).push(a);
}

struct ItemHotkeys {
    id: i64,
    pair: PairId,
    name: String,
    /// État vu par le fil des raccourcis (`hotkey_show_sceneitem` ne fait
    /// rien si l'élément est déjà affiché).
    visible: Arc<AtomicBool>,
}

/// Raccourcis d'une scène ou d'un groupe ; retirés avec elle.
pub(crate) struct SceneHotkeys {
    hotkeys: Arc<Hotkeys>,
    queue: Queue,
    pub ctx: ContextId,
    pub uuid: String,
    pub name: String,
    /// Scène (et non groupe) : rangée avec les scènes dans les paramètres.
    pub is_scene: bool,
    select: Option<HotkeyId>,
    items: Vec<ItemHotkeys>,
}

impl SceneHotkeys {
    /// `names` : nom actuel d'une source d'après son identifiant.
    pub fn new(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source, scene: &Scene, names: impl Fn(&str) -> Option<String>) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        let select = src.is_scene().then(|| {
            let (q, uuid) = (queue.clone(), src.uuid.clone());
            hk.register(
                Some(ctx),
                RegistererType::Source,
                None,
                "OBSBasic.SelectScene",
                SELECT_SCENE,
                Arc::new(move |_, _, pressed| {
                    if pressed {
                        push(&q, Action::Select(uuid.clone()));
                    }
                }),
            )
        });
        let mut s = Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            is_scene: src.is_scene(),
            select,
            items: Vec::new(),
        };
        s.sync(src, scene, names);
        s
    }

    fn register_item(&self, id: i64, name: &str, visible: bool) -> ItemHotkeys {
        let flag = Arc::new(AtomicBool::new(visible));
        let f = |on: bool| -> PairFn {
            let (q, flag, scene) = (self.queue.clone(), flag.clone(), self.uuid.clone());
            Arc::new(move |_, _, pressed| {
                if !pressed || flag.load(Ordering::SeqCst) == on {
                    return false;
                }
                flag.store(on, Ordering::SeqCst);
                push(&q, Action::Visible { scene: scene.clone(), id, visible: on });
                true
            })
        };
        let pair = self.hotkeys.register_pair(
            Some(self.ctx),
            RegistererType::Source,
            None,
            [&format!("libobs.show_scene_item.{id}"), &format!("libobs.hide_scene_item.{id}")],
            [&SHOW.replace("%1", name), &HIDE.replace("%1", name)],
            [f(true), f(false)],
        );
        ItemHotkeys { id, pair, name: name.to_owned(), visible: flag }
    }

    /// Suit la collection : nom, éléments ajoutés ou retirés, visibilité,
    /// source renommée (`sceneitem_rename_hotkey`).
    pub fn sync(&mut self, src: &Source, scene: &Scene, names: impl Fn(&str) -> Option<String>) {
        self.name = src.name.clone();
        let hk = self.hotkeys.clone();
        self.items.retain(|it| {
            let keep = scene.items.iter().any(|i| i.id == it.id);
            if !keep {
                hk.unregister_pair(it.pair);
            }
            keep
        });
        for item in &scene.items {
            let name = names(&item.source_uuid).unwrap_or_else(|| item.name.clone());
            match self.items.iter_mut().find(|it| it.id == item.id) {
                Some(it) => {
                    it.visible.store(item.visible, Ordering::SeqCst);
                    if it.name != name {
                        hk.pair_set_descriptions(it.pair, [&SHOW.replace("%1", &name), &HIDE.replace("%1", &name)]);
                        it.name = name;
                    }
                }
                None => {
                    let it = self.register_item(item.id, &name, item.visible);
                    self.items.push(it);
                }
            }
        }
    }

    /// Raccourcis dans l'ordre d'enregistrement.
    pub fn ids(&self) -> Vec<HotkeyId> {
        let mut ids: Vec<HotkeyId> = self.select.into_iter().collect();
        for it in &self.items {
            ids.extend(self.hotkeys.pair(it.pair).map(|p| p.id).unwrap_or_default());
        }
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        ids.sort_unstable();
        ids
    }

    /// Ce que `obs_save_source` écrit dans « hotkeys ».
    pub fn data(&self) -> Data {
        self.hotkeys.save_context_data(self.ctx)
    }
}

impl Drop for SceneHotkeys {
    fn drop(&mut self) {
        self.hotkeys.release_context(self.ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_hotkey::{Key, KeyCombination, modifiers};

    fn scene_json() -> (Source, Scene) {
        let d = Data::from_json(
            r#"{"name":"Jeu","uuid":"s1","id":"scene","versioned_id":"scene","settings":{"items":[
                {"name":"Cam","source_uuid":"c1","id":4,"visible":true},
                {"name":"Titre","source_uuid":"t1","id":7,"visible":false}]},
                "hotkeys":{"OBSBasic.SelectScene":[{"key":"OBS_KEY_F1"}],
                           "libobs.hide_scene_item.4":[{"key":"OBS_KEY_H","shift":true}]}}"#,
        )
        .unwrap();
        let src = Source::from_data(&d);
        let scene = Scene::from_settings_kinds(&src.settings, obs_scene::Canvas::new(1920, 1080), false, |_, _| Some((false, false)));
        (src, scene)
    }

    #[test]
    fn scene_et_elements_comme_obs() {
        let hk = Arc::new(Hotkeys::new(None));
        let q: Queue = Arc::default();
        let (src, scene) = scene_json();
        let names = |u: &str| (u == "c1").then(|| "Webcam".to_owned());
        let mut s = SceneHotkeys::new(&hk, &q, &src, &scene, names);
        let desc: Vec<String> = s.ids().iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
        assert_eq!(desc, ["Passer à la scène", "Afficher 'Webcam'", "Cacher 'Webcam'", "Afficher 'Titre'", "Cacher 'Titre'"]);
        // Touches lues dans « hotkeys » de la scène.
        let b = hk.bindings();
        assert!(b.iter().any(|b| b.key == KeyCombination::new(0, Key::F1)));
        assert!(b.iter().any(|b| b.key == KeyCombination::new(modifiers::SHIFT, Key::H)));
        // Passe d'armement (modificateurs stricts), puis F1 puis Maj+H.
        hk.query(|_| false);
        hk.query(|k| k == Key::F1);
        hk.query(|_| false);
        hk.query(|k| k == Key::SHIFT);
        hk.query(|k| k == Key::H || k == Key::SHIFT);
        hk.query(|_| false);
        let got = std::mem::take(&mut *q.lock().unwrap());
        assert_eq!(got, [Action::Select("s1".into()), Action::Visible { scene: "s1".into(), id: 4, visible: false }]);
        // Déjà caché : rien de plus.
        hk.query(|k| k == Key::H || k == Key::SHIFT);
        assert!(q.lock().unwrap().is_empty());
        // Élément retiré, source renommée.
        let mut scene2 = scene.clone();
        scene2.items.retain(|i| i.id == 4);
        s.sync(&src, &scene2, |_| Some("Caméra".to_owned()));
        let desc: Vec<String> = s.ids().iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
        assert_eq!(desc, ["Passer à la scène", "Afficher 'Caméra'", "Cacher 'Caméra'"]);
        let data = s.data();
        assert_eq!(data.get_array("OBSBasic.SelectScene").unwrap().len(), 1);
        drop(s);
        assert!(hk.hotkeys().is_empty());
    }
}
