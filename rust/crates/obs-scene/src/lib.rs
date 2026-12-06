//! Modèle des collections de scènes, porté de `obs.c` (`obs_load_source`,
//! `obs_save_source`) et `obs-scene.c` (`scene_load_item`, `scene_save_item`).
//!
//! Les types sont des vues typées sur le document [`obs_data::Data`] : on lit
//! les champs avec les mêmes valeurs par défaut que libobs, et on les
//! réécrit dans le même ordre, si bien qu'une collection relue puis
//! réenregistrée reste identique.

pub mod collection;
pub mod group;
pub mod item;
pub mod ops;
pub mod scene;
pub mod source;
pub mod transform;
pub mod types;

pub use collection::{CanvasInfo, MAIN_CANVAS_UUID, SceneCollection, VERTICAL_SIZE, canvas_flags};
pub use item::{ItemTransition, SceneItem, TransitionRef};
pub use scene::{Canvas, Scene};
pub use source::{Source, semantic_version, split_version};
pub use transform::{Affine2, ItemTransform};
pub use types::*;
