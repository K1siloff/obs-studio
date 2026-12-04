//! Un élément de scène (`scene_load_item` / `scene_save_item`).
//!
//! Depuis OBS 31, les positions sont stockées en coordonnées relatives : la
//! hauteur du canevas va de -1 à 1 et la largeur suit le rapport d'aspect.
//! Les valeurs absolues (`pos`, `scale`, `bounds`) sont aussi écrites pour
//! les anciennes versions. Les calculs sont faits en `f32`, dans le même
//! ordre qu'en C, pour obtenir exactement les mêmes nombres.

use crate::scene::Canvas;
use crate::types::{Alignment, BlendMethod, BlendType, BoundsType, Crop, ScaleFilter};
use obs_data::{Data, DataArray, Vec2};

/// Transition d'apparition ou de disparition d'un élément.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemTransition {
    pub transition: Option<TransitionRef>,
    /// Durée en millisecondes.
    pub duration: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransitionRef {
    pub id: String,
    pub versioned_id: String,
    pub name: String,
    pub settings: Data,
}

impl ItemTransition {
    /// `obs_sceneitem_transition_load`
    pub fn from_data(d: &Data) -> Self {
        let id = d.get_string("id");
        let transition = (!id.is_empty()).then(|| TransitionRef {
            id: id.to_owned(),
            versioned_id: match d.get_string("versioned_id") {
                "" => id.to_owned(),
                v => v.to_owned(),
            },
            name: d.get_string("name").to_owned(),
            settings: d.get_obj("transition").cloned().unwrap_or_default(),
        });
        Self { transition, duration: d.get_int("duration") as u32 }
    }

    /// `obs_sceneitem_transition_save`
    pub fn to_data(&self) -> Data {
        let mut d = Data::new();
        if let Some(t) = &self.transition {
            d.set_string("id", &t.id);
            d.set_string("versioned_id", &t.versioned_id);
            d.set_string("name", &t.name);
            d.set_obj("transition", t.settings.clone());
        }
        d.set_int("duration", i64::from(self.duration));
        d
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneItem {
    pub id: i64,
    /// Nom de la source au moment de l'enregistrement.
    pub name: String,
    pub source_uuid: String,
    pub visible: bool,
    pub locked: bool,
    /// Rotation en degrés.
    pub rot: f32,
    /// Position en coordonnées relatives.
    pub pos: Vec2,
    /// Échelle relative à `scale_ref`.
    pub scale: Vec2,
    /// Taille du canevas pour laquelle `scale` a été réglé.
    pub scale_ref: Vec2,
    pub align: Alignment,
    pub bounds_type: BoundsType,
    pub bounds_align: Alignment,
    pub crop_to_bounds: bool,
    /// Taille du cadre en coordonnées relatives.
    pub bounds: Vec2,
    pub crop: Crop,
    pub scale_filter: ScaleFilter,
    pub blend_method: BlendMethod,
    pub blend_type: BlendType,
    pub show_transition: ItemTransition,
    pub hide_transition: ItemTransition,
    pub private_settings: Data,
    /// La source est un groupe.
    pub is_group: bool,
    /// La source est une scène imbriquée.
    pub is_scene: bool,
    /// L'élément fait partie d'un groupe.
    pub in_group: bool,
    /// Copies « dégroupées » des éléments d'un groupe, écrites juste avant
    /// lui pour les anciennes versions d'OBS (ignorées à la lecture par
    /// libobs ; gardées telles quelles ici).
    pub group_backups: Vec<Data>,
}

/// Nature de la source d'un élément.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemKind {
    pub is_group: bool,
    pub is_scene: bool,
    pub in_group: bool,
}

// ----------------------------------------------- conversions de coordonnées

/// Arrondit au demi-pixel (`nudge_abs_values`).
fn nudge(v: Vec2) -> Vec2 {
    Vec2::new((v.x * 2.0 + 0.5).floor() / 2.0, (v.y * 2.0 + 0.5).floor() / 2.0)
}

pub fn pos_from_absolute(v: Vec2, c: Canvas) -> Vec2 {
    let (x, y) = c.size_f32();
    Vec2::new((2.0 * v.x - x) / y, 2.0 * v.y / y - 1.0)
}

pub fn pos_to_absolute(v: Vec2, c: Canvas, nudged: bool) -> Vec2 {
    let (x, y) = c.size_f32();
    let r = Vec2::new((v.x * y + x) / 2.0, (v.y * y + y) / 2.0);
    if nudged { nudge(r) } else { r }
}

pub fn size_from_absolute(v: Vec2, c: Canvas) -> Vec2 {
    let (_, y) = c.size_f32();
    Vec2::new((2.0 * v.x) / y, 2.0 * v.y / y)
}

pub fn size_to_absolute(v: Vec2, c: Canvas, nudged: bool) -> Vec2 {
    let (_, y) = c.size_f32();
    let r = Vec2::new((v.x * y) / 2.0, (v.y * y) / 2.0);
    if nudged { nudge(r) } else { r }
}

impl SceneItem {
    /// `scene_load_item` (mode coordonnées relatives, celui par défaut).
    pub fn from_data(d: &Data, canvas: Canvas, kind: ItemKind) -> Self {
        let has = |k: &str| d.has_user_value(k);
        let (cx, cy) = canvas.size_f32();

        let (pos, scale, scale_ref) = if has("pos_rel") && has("scale_rel") && has("scale_ref") {
            (
                d.get_vec2("pos_rel").unwrap_or_default(),
                d.get_vec2("scale_rel").unwrap_or_default(),
                d.get_vec2("scale_ref").unwrap_or_default(),
            )
        } else {
            let abs = d.get_vec2("pos").unwrap_or_default();
            (pos_from_absolute(abs, canvas), d.get_vec2("scale").unwrap_or(Vec2::new(1.0, 1.0)), Vec2::new(cx, cy))
        };

        let bounds = if has("bounds_rel") {
            d.get_vec2("bounds_rel").unwrap_or_default()
        } else {
            size_from_absolute(d.get_vec2("bounds").unwrap_or_default(), canvas)
        };

        let align = if d.contains("align") { Alignment(d.get_int("align") as u32) } else { Alignment::TOP_LEFT };

        SceneItem {
            id: d.get_int("id"),
            name: d.get_string("name").to_owned(),
            source_uuid: d.get_string("source_uuid").to_owned(),
            visible: d.get_bool("visible"),
            locked: d.get_bool("locked"),
            rot: d.get_double("rot") as f32,
            pos,
            scale,
            scale_ref,
            align,
            bounds_type: BoundsType::from_int(d.get_int("bounds_type")),
            bounds_align: Alignment(d.get_int("bounds_align") as u32),
            crop_to_bounds: d.get_bool("bounds_crop"),
            bounds,
            crop: Crop {
                left: d.get_int("crop_left") as u32,
                top: d.get_int("crop_top") as u32,
                right: d.get_int("crop_right") as u32,
                bottom: d.get_int("crop_bottom") as u32,
            },
            scale_filter: ScaleFilter::parse(d.get_string("scale_filter")),
            blend_method: BlendMethod::parse(d.get_string("blend_method")),
            blend_type: BlendType::parse(d.get_string("blend_type")),
            show_transition: d.get_obj("show_transition").map(ItemTransition::from_data).unwrap_or_default(),
            hide_transition: d.get_obj("hide_transition").map(ItemTransition::from_data).unwrap_or_default(),
            private_settings: d.get_obj("private_settings").cloned().unwrap_or_default(),
            is_group: kind.is_group,
            is_scene: kind.is_scene,
            in_group: kind.in_group,
            group_backups: Vec::new(),
        }
    }

    fn nudged(&self) -> bool {
        !self.is_group && !self.in_group
    }

    /// Position en pixels dans le canevas.
    pub fn absolute_pos(&self, canvas: Canvas) -> Vec2 {
        pos_to_absolute(self.pos, canvas, self.nudged())
    }

    /// Taille du cadre en pixels.
    pub fn absolute_bounds(&self, canvas: Canvas) -> Vec2 {
        size_to_absolute(self.bounds, canvas, self.nudged())
    }

    /// Échelle ramenée au canevas actuel (`item_canvas_scale`).
    pub fn canvas_scale(&self, canvas: Canvas) -> Vec2 {
        if self.is_group || self.is_scene {
            return self.scale;
        }
        let (_, y) = canvas.size_f32();
        let f = y / self.scale_ref.y;
        Vec2::new(self.scale.x * f, self.scale.y * f)
    }

    /// `scene_save_item` : ajoute les copies de groupe puis l'élément.
    pub fn save_into(&self, array: &mut DataArray, canvas: Canvas) {
        for backup in &self.group_backups {
            array.push(backup.clone());
        }

        let mut d = Data::new();
        d.set_string("name", &self.name);
        d.set_string("source_uuid", &self.source_uuid);
        d.set_bool("visible", self.visible);
        d.set_bool("locked", self.locked);
        d.set_double("rot", f64::from(self.rot));
        d.set_vec2("scale_ref", self.scale_ref);
        d.set_int("align", i64::from(self.align.0 as i32));
        d.set_int("bounds_type", self.bounds_type.to_int());
        d.set_int("bounds_align", i64::from(self.bounds_align.0 as i32));
        d.set_bool("bounds_crop", self.crop_to_bounds);
        d.set_int("crop_left", i64::from(self.crop.left as i32));
        d.set_int("crop_top", i64::from(self.crop.top as i32));
        d.set_int("crop_right", i64::from(self.crop.right as i32));
        d.set_int("crop_bottom", i64::from(self.crop.bottom as i32));
        d.set_int("id", self.id);
        d.set_bool("group_item_backup", false);

        d.set_vec2("pos", self.absolute_pos(canvas));
        d.set_vec2("pos_rel", self.pos);
        d.set_vec2("scale", self.canvas_scale(canvas));
        d.set_vec2("scale_rel", self.scale);
        d.set_vec2("bounds", self.absolute_bounds(canvas));
        d.set_vec2("bounds_rel", self.bounds);

        d.set_string("scale_filter", self.scale_filter.as_str());
        d.set_string("blend_method", self.blend_method.as_str());
        d.set_string("blend_type", self.blend_type.as_str());
        d.set_obj("show_transition", self.show_transition.to_data());
        d.set_obj("hide_transition", self.hide_transition.to_data());
        d.set_obj("private_settings", self.private_settings.clone());
        array.push(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordonnees_relatives_aller_retour() {
        let c = Canvas::new(1920, 1080);
        let rel = pos_from_absolute(Vec2::new(0.0, 0.0), c);
        assert_eq!(rel, Vec2::new(-1.7777778, -1.0));
        assert_eq!(f64::from(rel.x), -1.7777777910232544);
        assert_eq!(pos_to_absolute(rel, c, true), Vec2::new(0.0, 0.0));
        let center = pos_from_absolute(Vec2::new(960.0, 540.0), c);
        assert_eq!(center, Vec2::new(0.0, 0.0));
        let size = size_from_absolute(Vec2::new(1920.0, 1080.0), c);
        assert_eq!(size_to_absolute(size, c, true), Vec2::new(1920.0, 1080.0));
        assert_eq!(nudge(Vec2::new(10.26, 10.24)), Vec2::new(10.5, 10.0));
    }
}
