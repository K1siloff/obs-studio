//! Une scène : la liste ordonnée de ses éléments (`scene_load` / `scene_save`).

use crate::item::{ItemKind, SceneItem};
use crate::source::Source;
use obs_data::{Data, DataArray};

/// Taille d'un canevas en pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new(1920, 1080)
    }
}

impl Canvas {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn size_f32(&self) -> (f32, f32) {
        (self.width as f32, self.height as f32)
    }
}

/// Longueur d'un UUID sous forme texte (`UUID_STR_LENGTH`).
const UUID_STR_LENGTH: usize = 36;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// Éléments, du plus bas (dessiné en premier) au plus haut.
    pub items: Vec<SceneItem>,
    pub id_counter: i64,
    /// Taille propre à la scène (sinon celle du canevas principal).
    pub custom_size: Option<Canvas>,
    /// Contenu d'un groupe : ses éléments se placent sur le canevas
    /// principal, pas sur la taille du groupe (`get_scene_dimensions`).
    pub is_group: bool,
    /// Taille du canevas de la scène quand ce n'est pas le principal
    /// (`canvas_uuid`, OBS 31+) ; pas enregistrée dans la scène.
    pub canvas_size: Option<Canvas>,
}

impl Scene {
    /// Lit les réglages d'une scène ou d'un groupe. `sources` sert à
    /// retrouver la source de chaque élément (par UUID, puis par nom) ; un
    /// élément dont la source est introuvable est ignoré, comme dans libobs.
    pub fn from_settings<'a>(
        settings: &Data,
        base: Canvas,
        is_group: bool,
        find: impl Fn(&str, &str) -> Option<&'a Source>,
    ) -> Self {
        Self::from_settings_kinds(settings, base, is_group, |uuid, name| {
            find(uuid, name).map(|s| (s.is_scene(), s.is_group()))
        })
    }

    /// Comme [`Scene::from_settings`], avec seulement la nature de chaque
    /// source : `kind(uuid, nom)` donne `(est une scène, est un groupe)`.
    pub fn from_settings_kinds(
        settings: &Data,
        base: Canvas,
        is_group: bool,
        kind: impl Fn(&str, &str) -> Option<(bool, bool)>,
    ) -> Self {
        let custom_size = settings
            .get_bool("custom_size")
            .then(|| Canvas::new(settings.get_int("cx") as u32, settings.get_int("cy") as u32));
        let mut scene = Scene {
            items: Vec::new(),
            id_counter: if settings.has_user_value("id_counter") { settings.get_int("id_counter") } else { 0 },
            custom_size,
            is_group,
            canvas_size: None,
        };
        let canvas = scene.canvas(base);

        let mut backups = Vec::new();
        for item_data in settings.get_array("items").into_iter().flatten() {
            if item_data.get_bool("group_item_backup") {
                backups.push(item_data.clone());
                continue;
            }
            let uuid = item_data.get_string("source_uuid");
            let name = item_data.get_string("name");
            let source = (uuid.len() == UUID_STR_LENGTH).then(|| kind(uuid, "")).flatten().or_else(|| kind("", name));
            let Some((src_is_scene, src_is_group)) = source else {
                log::warn!("[scene_load_item] source « {name} » introuvable, élément ignoré");
                backups.clear();
                continue;
            };
            let item_kind = ItemKind { is_group: src_is_group, is_scene: src_is_scene, in_group: is_group };
            let mut item = SceneItem::from_data(item_data, canvas, item_kind);
            item.group_backups = std::mem::take(&mut backups);
            scene.items.push(item);
        }
        scene
    }

    /// Canevas où se placent les éléments (`get_scene_dimensions`) : celui
    /// de la scène, ou le canevas du groupe (le principal sans canevas).
    pub fn canvas(&self, base: Canvas) -> Canvas {
        if self.is_group { self.canvas_size.unwrap_or(base) } else { self.size(base) }
    }

    /// Taille de la scène, celle de sa source (`scene_getwidth`) : la sienne,
    /// sinon celle de son canevas.
    pub fn size(&self, base: Canvas) -> Canvas {
        self.custom_size.or(self.canvas_size).unwrap_or(base)
    }

    /// `scene_save` : met à jour les réglages en place.
    pub fn save_into(&self, settings: &mut Data, base: Canvas) {
        let canvas = self.canvas(base);
        let mut items = DataArray::new();
        for item in &self.items {
            item.save_into(&mut items, canvas);
        }
        settings.set_int("id_counter", self.id_counter);
        settings.set_bool("custom_size", self.custom_size.is_some());
        if let Some(size) = self.custom_size {
            settings.set_int("cx", i64::from(size.width));
            settings.set_int("cy", i64::from(size.height));
        }
        settings.set_array("items", items);
    }
}
