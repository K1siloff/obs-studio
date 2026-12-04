//! Moteur de sources : types enregistrés, sources vivantes, signaux,
//! chargement et enregistrement d'une collection (`obs-source.c`,
//! `obs-module.c` pour `obs_register_source`, `obs.c` pour le chargement).
//!
//! - [`SourceType`] remplace `struct obs_source_info` : un type de source
//!   (entrée, filtre, transition, scène) décrit ses réglages par défaut,
//!   ses propriétés et crée des instances [`SourceImpl`] ;
//! - [`Registry`] reprend les règles de `obs_register_source_s`
//!   (identifiants versionnés, drapeaux imposés, combinaisons interdites) ;
//! - [`Source`] est une source vivante : réglages, état audio, filtres et
//!   les 40 signaux de `obs-source.c` ;
//! - [`Obs`] tient le registre, les sources publiques, les signaux
//!   globaux et les raccourcis, et charge ou enregistre une collection
//!   comme libobs ;
//! - [`SourceHotkeys`] : les raccourcis d'une source (muet, écoute,
//!   push-to-talk, afficher/masquer les éléments d'une scène), chargés
//!   depuis le fichier et réécrits à l'enregistrement.
//!
//! Une source dont le type n'est pas enregistré est gardée telle quelle,
//! comme dans libobs : ses réglages survivent à l'enregistrement.

mod core;
pub mod hotkeys;
mod registry;
pub mod scene;
mod source;

pub use crate::core::{LIBOBS_API_VER, Obs};
pub use hotkeys::{AudioHotkeys, SourceHotkeys};
pub use registry::{RegisterError, RegisteredType, Registry};
pub use scene::{GroupType, SceneType};
pub use source::{Source, source_param};

use obs_data::Data;
use obs_properties::Properties;
use obs_scene::Canvas;

/// Drapeaux de sortie d'un type de source (`OBS_SOURCE_*`).
pub mod flags {
    pub const VIDEO: u32 = 1 << 0;
    pub const AUDIO: u32 = 1 << 1;
    pub const ASYNC: u32 = 1 << 2;
    pub const ASYNC_VIDEO: u32 = ASYNC | VIDEO;
    pub const CUSTOM_DRAW: u32 = 1 << 3;
    pub const INTERACTION: u32 = 1 << 5;
    pub const COMPOSITE: u32 = 1 << 6;
    pub const DO_NOT_DUPLICATE: u32 = 1 << 7;
    pub const DEPRECATED: u32 = 1 << 8;
    pub const DO_NOT_SELF_MONITOR: u32 = 1 << 9;
    pub const CAP_DISABLED: u32 = 1 << 10;
    pub const MONITOR_BY_DEFAULT: u32 = 1 << 11;
    pub const SUBMIX: u32 = 1 << 12;
    pub const CONTROLLABLE_MEDIA: u32 = 1 << 13;
    pub const CEA_708: u32 = 1 << 14;
    pub const SRGB: u32 = 1 << 15;
    pub const CAP_DONT_SHOW_PROPERTIES: u32 = 1 << 16;
    pub const REQUIRES_CANVAS: u32 = 1 << 17;
}

/// `enum obs_source_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Input,
    Filter,
    Transition,
    Scene,
}

impl SourceKind {
    pub const fn to_int(self) -> i32 {
        match self {
            SourceKind::Input => 0,
            SourceKind::Filter => 1,
            SourceKind::Transition => 2,
            SourceKind::Scene => 3,
        }
    }
}

/// Recherche de la nature d'une source par UUID ou par nom.
pub(crate) type KindLookup<'a> = &'a dyn Fn(&str, &str) -> Option<(bool, bool)>;

/// Ce qu'une instance voit des autres sources au chargement : pour un
/// élément de scène, la nature de sa source (`(est une scène, est un groupe)`).
pub struct LoadContext<'a> {
    pub base_canvas: Canvas,
    pub(crate) kinds: KindLookup<'a>,
    pub(crate) hotkeys: Option<SourceHotkeys>,
}

impl LoadContext<'_> {
    /// Raccourcis de la source chargée.
    pub fn hotkeys(&self) -> Option<&SourceHotkeys> {
        self.hotkeys.as_ref()
    }

    /// Nature de la source d'UUID `uuid` (ou de nom `name` si l'UUID est vide).
    pub fn source_kind(&self, uuid: &str, name: &str) -> Option<(bool, bool)> {
        (self.kinds)(uuid, name)
    }
}

/// Contexte d'enregistrement.
pub struct SaveContext {
    pub base_canvas: Canvas,
}

/// Un type de source (`struct obs_source_info`).
pub trait SourceType: Send + Sync + 'static {
    /// Identifiant sans version (`id`).
    fn id(&self) -> &str;
    /// Version du type : l'identifiant enregistré devient `id_vN` si non nulle.
    fn version(&self) -> u32 {
        0
    }
    fn kind(&self) -> SourceKind;
    fn output_flags(&self) -> u32;
    /// Nom affiché (`get_name`), obligatoire.
    fn display_name(&self) -> String;
    /// `get_defaults` : valeurs par défaut posées sur les réglages.
    fn defaults(&self, _settings: &mut Data) {}
    /// `get_properties` du type (sans instance).
    fn properties(&self) -> Properties {
        Properties::new()
    }
    /// `create` : `None` si la création échoue (la source est quand même
    /// gardée, sans instance, pour ne pas perdre les réglages).
    fn create(&self, settings: &Data) -> Option<Box<dyn SourceImpl>>;
    /// Le type sait donner sa taille (obligatoire en C pour une source
    /// vidéo synchrone qui n'est ni un filtre ni une transition).
    fn has_size(&self) -> bool {
        true
    }
    /// Le type sait mixer son audio (`audio_render`, obligatoire pour une
    /// source composite).
    fn has_audio_render(&self) -> bool {
        false
    }
}

/// Une instance de source (`void *data` et les rappels de `obs_source_info`).
pub trait SourceImpl: Send {
    fn update(&mut self, _settings: &Data) {}
    fn width(&self) -> u32 {
        0
    }
    fn height(&self) -> u32 {
        0
    }
    fn activate(&mut self) {}
    fn deactivate(&mut self) {}
    fn show(&mut self) {}
    fn hide(&mut self) {}
    fn video_tick(&mut self, _seconds: f32) {}
    /// Propriétés propres à l'instance ; `None` pour celles du type.
    fn properties(&self) -> Option<Properties> {
        None
    }
    /// `save` : peut compléter les réglages avant leur écriture.
    fn save(&mut self, _settings: &mut Data, _ctx: &SaveContext) {}
    /// `load` : appelé une fois toutes les sources créées.
    fn load(&mut self, _settings: &Data, _ctx: &LoadContext<'_>) {}
    /// Accès au type concret (pour les scènes, par exemple).
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }
    /// Appelé juste après `create` : la source peut enregistrer ses
    /// raccourcis (`obs_hotkey_register_source` dans `create` en C).
    fn init_hotkeys(&mut self, _hotkeys: &SourceHotkeys) {}
}

/// Signaux d'une source (`source_signals` de `obs-source.c`).
pub const SOURCE_SIGNALS: [&str; 40] = [
    "void destroy(ptr source)",
    "void remove(ptr source)",
    "void update(ptr source)",
    "void save(ptr source)",
    "void load(ptr source)",
    "void activate(ptr source)",
    "void deactivate(ptr source)",
    "void show(ptr source)",
    "void hide(ptr source)",
    "void mute(ptr source, bool muted)",
    "void push_to_mute_changed(ptr source, bool enabled)",
    "void push_to_mute_delay(ptr source, int delay)",
    "void push_to_talk_changed(ptr source, bool enabled)",
    "void push_to_talk_delay(ptr source, int delay)",
    "void enable(ptr source, bool enabled)",
    "void rename(ptr source, string new_name, string prev_name)",
    "void volume(ptr source, in out float volume)",
    "void update_properties(ptr source)",
    "void update_flags(ptr source, int flags)",
    "void audio_sync(ptr source, int out int offset)",
    "void audio_balance(ptr source, in out float balance)",
    "void audio_mixers(ptr source, in out int mixers)",
    "void audio_monitoring(ptr source, int type)",
    "void monitor(ptr source, bool monitor)",
    "void audio_activate(ptr source)",
    "void audio_deactivate(ptr source)",
    "void filter_add(ptr source, ptr filter)",
    "void filter_remove(ptr source, ptr filter)",
    "void reorder_filters(ptr source)",
    "void transition_start(ptr source)",
    "void transition_video_stop(ptr source)",
    "void transition_stop(ptr source)",
    "void media_play(ptr source)",
    "void media_pause(ptr source)",
    "void media_restart(ptr source)",
    "void media_stopped(ptr source)",
    "void media_next(ptr source)",
    "void media_previous(ptr source)",
    "void media_started(ptr source)",
    "void media_ended(ptr source)",
];

/// Signaux globaux (`obs_signals` de `obs.c`).
pub const OBS_SIGNALS: [&str; 33] = [
    "void source_create(ptr source)",
    "void source_create_canvas(ptr source, ptr canvas)",
    "void source_destroy(ptr source)",
    "void source_remove(ptr source)",
    "void source_update(ptr source)",
    "void source_save(ptr source)",
    "void source_load(ptr source)",
    "void source_activate(ptr source)",
    "void source_deactivate(ptr source)",
    "void source_show(ptr source)",
    "void source_hide(ptr source)",
    "void source_audio_activate(ptr source)",
    "void source_audio_deactivate(ptr source)",
    "void source_filter_add(ptr source, ptr filter)",
    "void source_filter_remove(ptr source, ptr filter)",
    "void source_rename(ptr source, string new_name, string prev_name)",
    "void source_volume(ptr source, in out float volume)",
    "void source_volume_level(ptr source, float level, float magnitude, float peak)",
    "void source_transition_start(ptr source)",
    "void source_transition_video_stop(ptr source)",
    "void source_transition_stop(ptr source)",
    "void channel_change(int channel, in out ptr source, ptr prev_source)",
    "void hotkey_layout_change()",
    "void hotkey_register(ptr hotkey)",
    "void hotkey_unregister(ptr hotkey)",
    "void hotkey_bindings_changed(ptr hotkey)",
    "void canvas_create(ptr canvas)",
    "void canvas_remove(ptr canvas)",
    "void canvas_destroy(ptr canvas)",
    "void canvas_video_reset(ptr canvas)",
    "void canvas_rename(ptr canvas, string new_name, string prev_name)",
    "void video_reset()",
    // Signal propre au moteur Rust : une collection vient d'être chargée.
    "void collection_loaded(int sources)",
];

#[cfg(test)]
mod tests;
