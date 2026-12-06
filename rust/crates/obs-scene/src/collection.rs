//! Une collection de scènes (`basic/scenes/*.json`), telle que le frontend
//! d'OBS l'enregistre.

use crate::scene::{Canvas, Scene};
use crate::source::Source;
use obs_data::{Data, DataArray, JsonError};
use std::path::Path;

/// Drapeaux d'un canevas (`obs_canvas_flags`).
pub mod canvas_flags {
    pub const MAIN: i64 = 1 << 0;
    pub const ACTIVATE: i64 = 1 << 1;
    pub const MIX_AUDIO: i64 = 1 << 2;
    pub const SCENE_REF: i64 = 1 << 3;
    pub const EPHEMERAL: i64 = 1 << 4;
    /// `PROGRAM` : canevas qui sort une image.
    pub const PROGRAM: i64 = ACTIVATE | MIX_AUDIO | SCENE_REF;
}

/// UUID du canevas principal (`obs_get_main_canvas`).
pub const MAIN_CANVAS_UUID: &str = "6c69626f-6273-4c00-9d88-c5136d61696e";

/// Taille d'un canevas vertical neuf.
pub const VERTICAL_SIZE: Canvas = Canvas::new(1080, 1920);

/// Un canevas de plus que le principal (`canvases` de la collection,
/// `obs_save_canvas`). libobs n'en garde pas la taille : c'est le module
/// qui le crée qui la règle ; la nôtre est rangée à côté (`obs_rs_cx`,
/// `obs_rs_cy`), et un canevas sans taille prend celle d'un vertical.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasInfo {
    pub name: String,
    pub uuid: String,
    pub private: bool,
    pub flags: i64,
    pub size: Canvas,
    /// Scène en sortie sur ce canevas (`obs_rs_current_scene`).
    pub current_scene: String,
    /// Ordre de ses scènes dans la liste (`obs_rs_scene_order`).
    pub order: Vec<String>,
}

impl CanvasInfo {
    pub fn from_data(d: &Data) -> Self {
        let (cx, cy) = (d.get_int("obs_rs_cx"), d.get_int("obs_rs_cy"));
        Self {
            name: d.get_string("name").to_owned(),
            uuid: d.get_string("uuid").to_owned(),
            private: d.get_bool("private"),
            flags: d.get_int("flags"),
            size: if cx > 0 && cy > 0 { Canvas::new(cx as u32, cy as u32) } else { VERTICAL_SIZE },
            current_scene: d.get_string("obs_rs_current_scene").to_owned(),
            order: d
                .get_array("obs_rs_scene_order")
                .into_iter()
                .flatten()
                .map(|o| o.get_string("name").to_owned())
                .collect(),
        }
    }

    pub fn to_data(&self) -> Data {
        let mut d = Data::new();
        d.set_string("name", &self.name);
        d.set_string("uuid", &self.uuid);
        d.set_bool("private", self.private);
        d.set_int("flags", self.flags);
        d.set_int("obs_rs_cx", i64::from(self.size.width));
        d.set_int("obs_rs_cy", i64::from(self.size.height));
        d.set_string("obs_rs_current_scene", &self.current_scene);
        let order: DataArray = self
            .order
            .iter()
            .map(|n| {
                let mut o = Data::new();
                o.set_string("name", n);
                o
            })
            .collect();
        d.set_array("obs_rs_scene_order", order);
        d
    }
}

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

    /// Canevas de plus que le principal (`obs_load_canvas` retire le
    /// drapeau `MAIN`).
    pub fn canvases(&self) -> Vec<CanvasInfo> {
        self.data
            .get_array("canvases")
            .into_iter()
            .flatten()
            .map(CanvasInfo::from_data)
            .filter(|c| !c.uuid.is_empty() && c.uuid != MAIN_CANVAS_UUID)
            .map(|mut c| {
                c.flags &= !canvas_flags::MAIN;
                c
            })
            .collect()
    }

    /// Taille d'un canevas de plus ; `None` pour le principal ou un
    /// canevas inconnu (libobs place alors la scène sur le principal).
    pub fn canvas_size(&self, uuid: Option<&str>) -> Option<Canvas> {
        let uuid = uuid?;
        self.canvases().into_iter().find(|c| c.uuid == uuid).map(|c| c.size)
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
        let canvases = self.canvases();
        sources
            .iter()
            .chain(groups.iter())
            .filter(|s| s.is_scene() || s.is_group())
            .map(|s| {
                let own = s.canvas_uuid.as_deref().and_then(|u| canvases.iter().find(|c| c.uuid == u)).map(|c| c.size);
                let mut scene = Scene::from_settings(&s.settings, own.unwrap_or(base), s.is_group(), find);
                scene.canvas_size = own;
                (s.clone(), scene)
            })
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
