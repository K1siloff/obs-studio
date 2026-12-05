//! Une collection de scènes (`basic/scenes/*.json`), telle que le frontend
//! d'OBS l'enregistre.

use crate::scene::{Canvas, Scene};
use crate::source::Source;
use obs_data::{Data, DataArray, JsonError};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneCollection {
    /// Document complet ; les vues typées sont lues et réécrites dedans.
    pub data: Data,
}

impl SceneCollection {
    /// Charge le fichier ; s'il est abîmé, reprend `fichier.bak` comme OBS.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, JsonError> {
        Ok(Self { data: Data::from_json_file_safe(path, Some("bak"))? })
    }

    pub fn from_data(data: Data) -> Self {
        Self { data }
    }

    /// Enregistre au format d'OBS (JSON indenté, `.tmp` puis `.bak`).
    pub fn save(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        self.data.save_json_pretty_safe(path, "tmp", Some("bak"))
    }

    pub fn name(&self) -> &str {
        self.data.get_string("name")
    }

    /// Taille du canevas principal lors de l'enregistrement (`resolution`),
    /// 1920×1080 si elle est absente.
    pub fn base_canvas(&self) -> Canvas {
        match self.data.get_obj("resolution") {
            Some(r) if r.get_int("x") > 0 && r.get_int("y") > 0 => {
                Canvas::new(r.get_int("x") as u32, r.get_int("y") as u32)
            }
            _ => Canvas::default(),
        }
    }

    pub fn sources(&self) -> Vec<Source> {
        Self::parse_sources(self.data.get_array("sources"))
    }

    pub fn groups(&self) -> Vec<Source> {
        Self::parse_sources(self.data.get_array("groups"))
    }

    fn parse_sources(array: Option<&DataArray>) -> Vec<Source> {
        array.into_iter().flatten().map(Source::from_data).collect()
    }

    /// Noms des scènes dans l'ordre de la liste d'OBS.
    pub fn scene_order(&self) -> Vec<String> {
        self.data.get_array("scene_order").into_iter().flatten().map(|d| d.get_string("name").to_owned()).collect()
    }

    pub fn current_scene(&self) -> &str {
        self.data.get_string("current_scene")
    }

    pub fn current_program_scene(&self) -> &str {
        self.data.get_string("current_program_scene")
    }

    pub fn current_transition(&self) -> &str {
        self.data.get_string("current_transition")
    }

    /// Durée de la transition, en millisecondes.
    pub fn transition_duration(&self) -> i64 {
        self.data.get_int("transition_duration")
    }

    /// Lit toutes les scènes et tous les groupes avec leurs éléments.
    pub fn scenes(&self) -> Vec<(Source, Scene)> {
        self.scenes_at(self.base_canvas())
    }

    /// Comme `scenes`, pour un canevas vidéo donné : libobs convertit les
    /// coordonnées avec la résolution de base en cours (`obs_get_video_info`).
    pub fn scenes_at(&self, base: Canvas) -> Vec<(Source, Scene)> {
        let sources = self.sources();
        let groups = self.groups();
        let all: Vec<&Source> = sources.iter().chain(groups.iter()).collect();
        let find = |uuid: &str, name: &str| -> Option<&Source> {
            if uuid.is_empty() {
                all.iter().copied().find(|s| s.name == name)
            } else {
                all.iter().copied().find(|s| s.uuid == uuid)
            }
        };
        sources
            .iter()
            .chain(groups.iter())
            .filter(|s| s.is_scene() || s.is_group())
            .map(|s| (s.clone(), Scene::from_settings(&s.settings, base, s.is_group(), find)))
            .collect()
    }

    /// Relit chaque source, scène et élément dans le modèle typé, puis les
    /// réécrit dans une copie du document. Sert à vérifier que le modèle ne
    /// perd ni ne modifie rien.
    pub fn resave(&self) -> Data {
        let mut out = self.data.clone();
        let scenes = self.scenes();
        let base = self.base_canvas();
        for key in ["sources", "groups"] {
            let Some(array) = out.get_array_mut(key) else { continue };
            for d in array.iter_mut() {
                let mut source = Source::from_data(d);
                if let Some((_, scene)) = scenes.iter().find(|(s, _)| s.uuid == source.uuid && s.name == source.name) {
                    scene.save_into(&mut source.settings, base);
                }
                source.save_into(d);
            }
        }
        out
    }
}
