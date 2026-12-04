//! Types « scene » et « group » intégrés (`obs-scene.c`) : leurs éléments
//! sont lus au chargement et réécrits à l'enregistrement.

use crate::{LoadContext, SaveContext, SourceImpl, SourceKind, SourceType, flags};
use obs_data::Data;
use obs_scene::Scene;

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
        Some(Box::new(SceneSource { is_group: self.group == GroupType::Group, scene: None }))
    }
}

/// Instance d'une scène.
pub struct SceneSource {
    is_group: bool,
    /// `None` tant que la scène n'a pas été chargée.
    scene: Option<Scene>,
}

impl SceneSource {
    pub fn scene(&self) -> Option<&Scene> {
        self.scene.as_ref()
    }
}

impl SourceImpl for SceneSource {
    fn load(&mut self, settings: &Data, ctx: &LoadContext<'_>) {
        self.scene = Some(Scene::from_settings_kinds(settings, ctx.base_canvas, self.is_group, |uuid, name| {
            ctx.source_kind(uuid, name)
        }));
    }

    fn save(&mut self, settings: &mut Data, ctx: &SaveContext) {
        if let Some(scene) = &self.scene {
            scene.save_into(settings, ctx.base_canvas);
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
