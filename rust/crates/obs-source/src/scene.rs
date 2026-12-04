//! Types « scene » et « group » intégrés (`obs-scene.c`) : leurs éléments
//! sont lus au chargement et réécrits à l'enregistrement.

use crate::{LoadContext, SaveContext, Source, SourceHotkeys, SourceImpl, SourceKind, SourceType, flags};
use obs_data::Data;
use obs_hotkey::PairId;
use obs_scene::{Scene, SceneItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupType {
    Scene,
    Group,
}

/// Type de source d'une scène ou d'un groupe.
pub struct SceneType {
    group: GroupType,
}

impl SceneType {
    pub fn new(group: GroupType) -> Self {
        Self { group }
    }
}

impl SourceType for SceneType {
    fn id(&self) -> &str {
        match self.group {
            GroupType::Scene => obs_scene::source::SCENE_ID,
            GroupType::Group => obs_scene::source::GROUP_ID,
        }
    }
    fn kind(&self) -> SourceKind {
        SourceKind::Scene
    }
    fn output_flags(&self) -> u32 {
        flags::VIDEO
            | flags::CUSTOM_DRAW
            | flags::COMPOSITE
            | flags::DO_NOT_DUPLICATE
            | flags::SRGB
            | flags::REQUIRES_CANVAS
    }
    fn display_name(&self) -> String {
        match self.group {
            GroupType::Scene => "Scène".into(),
            GroupType::Group => "Groupe".into(),
        }
    }
    fn has_audio_render(&self) -> bool {
        true
    }
    fn create(&self, _settings: &Data) -> Option<Box<dyn SourceImpl>> {
        Some(Box::new(SceneSource { is_group: self.group == GroupType::Group, scene: None, item_hotkeys: Vec::new() }))
    }
}

/// Instance d'une scène.
pub struct SceneSource {
    is_group: bool,
    /// `None` tant que la scène n'a pas été chargée.
    scene: Option<Scene>,
    /// Raccourcis « afficher / masquer » de chaque élément (identifiant
    /// d'élément, paire).
    item_hotkeys: Vec<(i64, PairId)>,
}

impl SceneSource {
    pub fn scene(&self) -> Option<&Scene> {
        self.scene.as_ref()
    }

    pub fn scene_mut(&mut self) -> Option<&mut Scene> {
        self.scene.as_mut()
    }

    /// Paire de raccourcis de l'élément `id`.
    pub fn item_hotkeys(&self, id: i64) -> Option<PairId> {
        self.item_hotkeys.iter().find(|(i, _)| *i == id).map(|(_, p)| *p)
    }
}

/// Modifie l'élément `id` d'une scène vivante.
pub fn with_scene_item<R>(source: &Source, id: i64, f: impl FnOnce(&mut SceneItem) -> R) -> Option<R> {
    source.with_instance_mut(|i| {
        let scene = i?.as_any_mut()?.downcast_mut::<SceneSource>()?.scene.as_mut()?;
        scene.items.iter_mut().find(|it| it.id == id).map(f)
    })
}

/// `init_hotkeys` d'`obs-scene.c` : paire « afficher / masquer » d'un
/// élément, après migration des anciens noms (fondés sur le nom de la source).
fn init_item_hotkeys(hk: &SourceHotkeys, item: &SceneItem) -> PairId {
    let show = format!("libobs.show_scene_item.{}", item.id);
    let hide = format!("libobs.hide_scene_item.{}", item.id);
    let texts = hk.manager().texts();
    let show_desc = texts.sceneitem_show.replace("%1", &item.name);
    let hide_desc = texts.sceneitem_hide.replace("%1", &item.name);

    hk.update_data(|d| {
        for (legacy, new) in [
            (format!("libobs.show_scene_item.{}", item.name), &show),
            (format!("libobs.hide_scene_item.{}", item.name), &hide),
        ] {
            if let Some(array) = d.get_array(&legacy).cloned() {
                d.set_array(new, array);
            }
        }
    });

    let id = item.id;
    hk.register_pair(
        [&show, &hide],
        [&show_desc, &hide_desc],
        move |s, pressed| {
            with_scene_item(s, id, |it| {
                let act = pressed && !it.visible;
                if act {
                    it.visible = true;
                }
                act
            })
            .unwrap_or(false)
        },
        move |s, pressed| {
            with_scene_item(s, id, |it| {
                let act = pressed && it.visible;
                if act {
                    it.visible = false;
                }
                act
            })
            .unwrap_or(false)
        },
    )
}

impl SourceImpl for SceneSource {
    fn load(&mut self, settings: &Data, ctx: &LoadContext<'_>) {
        let scene = Scene::from_settings_kinds(settings, ctx.base_canvas, self.is_group, |uuid, name| {
            ctx.source_kind(uuid, name)
        });
        if let Some(hk) = ctx.hotkeys() {
            for (_, pair) in self.item_hotkeys.drain(..) {
                hk.manager().unregister_pair(pair);
            }
            if !hk.private {
                self.item_hotkeys = scene.items.iter().map(|it| (it.id, init_item_hotkeys(hk, it))).collect();
            }
        }
        self.scene = Some(scene);
    }

    fn save(&mut self, settings: &mut Data, ctx: &SaveContext) {
        if let Some(scene) = &self.scene {
            scene.save_into(settings, ctx.base_canvas);
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}
