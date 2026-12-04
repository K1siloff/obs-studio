//! Raccourcis rattachés à une source (`obs_hotkey_register_source`,
//! `obs_source_init_audio_hotkeys`).

use crate::source::{Source, SourceInner};
use crate::{SourceKind, flags};
use obs_data::Data;
use obs_hotkey::{ContextId, HotkeyId, Hotkeys, INVALID_HOTKEY_ID, INVALID_PAIR_ID, PairId, RegistererType};
use std::any::Any;
use std::sync::{Arc, Weak};

/// Les raccourcis d'une source : ils sont chargés depuis ses données
/// (« hotkeys » du fichier) et y sont réécrits à l'enregistrement.
#[derive(Clone)]
pub struct SourceHotkeys {
    pub(crate) hotkeys: Arc<Hotkeys>,
    pub(crate) ctx: ContextId,
    pub(crate) source: Weak<SourceInner>,
    pub(crate) private: bool,
}

impl SourceHotkeys {
    /// Le gestionnaire global.
    pub fn manager(&self) -> &Hotkeys {
        &self.hotkeys
    }

    fn registerer(&self) -> Option<Weak<dyn Any + Send + Sync>> {
        let w: Weak<dyn Any + Send + Sync> = self.source.clone();
        Some(w)
    }

    /// `obs_hotkey_register_source` : refusé pour une source privée.
    pub fn register(
        &self,
        name: &str,
        description: &str,
        func: impl Fn(&Source, bool) + Send + Sync + 'static,
    ) -> HotkeyId {
        if self.private {
            return INVALID_HOTKEY_ID;
        }
        let weak = self.source.clone();
        self.hotkeys.register(
            Some(self.ctx),
            RegistererType::Source,
            self.registerer(),
            name,
            description,
            Arc::new(move |_, _, pressed| {
                if let Some(inner) = weak.upgrade() {
                    func(&Source(inner), pressed);
                }
            }),
        )
    }

    /// `obs_hotkey_pair_register_source` : chaque rappel renvoie `true` si
    /// l'action a eu lieu.
    pub fn register_pair(
        &self,
        names: [&str; 2],
        descriptions: [&str; 2],
        func0: impl Fn(&Source, bool) -> bool + Send + Sync + 'static,
        func1: impl Fn(&Source, bool) -> bool + Send + Sync + 'static,
    ) -> PairId {
        if self.private {
            return INVALID_PAIR_ID;
        }
        let (w0, w1) = (self.source.clone(), self.source.clone());
        self.hotkeys.register_pair(
            Some(self.ctx),
            RegistererType::Source,
            self.registerer(),
            names,
            descriptions,
            [
                Arc::new(move |_, _, p| w0.upgrade().is_some_and(|i| func0(&Source(i), p))),
                Arc::new(move |_, _, p| w1.upgrade().is_some_and(|i| func1(&Source(i), p))),
            ],
        )
    }

    /// Données de raccourcis de la source (pour migrer d'anciens noms).
    pub fn update_data(&self, f: impl FnOnce(&mut Data)) {
        self.hotkeys.update_context_data(self.ctx, f);
    }

    pub fn data(&self) -> Data {
        self.hotkeys.context_data(self.ctx)
    }

    /// `obs_hotkeys_load_source` : ajoute les combinaisons de `data`.
    pub fn load(&self, data: &Data) {
        self.hotkeys.load_context(self.ctx, data);
    }

    /// `obs_hotkeys_save_source` : `None` si la source n'a enregistré aucun
    /// raccourci.
    pub fn save(&self) -> Option<Data> {
        self.hotkeys.save_context(self.ctx)
    }
}

/// Identifiants des raccourcis audio d'une source (`INVALID_*` sinon).
#[derive(Clone, Copy, Debug)]
pub struct AudioHotkeys {
    pub mute_unmute: PairId,
    pub monitor_on_off: PairId,
    pub push_to_mute: HotkeyId,
    pub push_to_talk: HotkeyId,
}

impl Default for AudioHotkeys {
    fn default() -> Self {
        Self {
            mute_unmute: INVALID_PAIR_ID,
            monitor_on_off: INVALID_PAIR_ID,
            push_to_mute: INVALID_HOTKEY_ID,
            push_to_talk: INVALID_HOTKEY_ID,
        }
    }
}

/// `obs_source_init_audio_hotkeys` : entrées audio publiques seulement.
pub(crate) fn init_audio_hotkeys(source: &Source, hk: &SourceHotkeys) -> AudioHotkeys {
    let is_audio_input =
        source.kind() == Some(SourceKind::Input) && source.output_flags() & flags::AUDIO != 0 && !hk.private;
    if !is_audio_input {
        return AudioHotkeys::default();
    }
    let t = hk.hotkeys.texts();
    let mute_unmute = hk.register_pair(
        ["libobs.mute", "libobs.unmute"],
        [&t.mute, &t.unmute],
        |s, pressed| {
            if !pressed || s.muted() {
                return false;
            }
            s.set_muted(true);
            true
        },
        |s, pressed| {
            if !pressed || !s.muted() {
                return false;
            }
            s.set_muted(false);
            true
        },
    );
    let monitor_on_off = hk.register_pair(
        ["libobs.monitor-on", "libobs.monitor-off"],
        [&t.monitor_on, &t.monitor_off],
        |s, pressed| {
            if !pressed || s.monitoring_enabled() {
                return false;
            }
            s.set_monitoring_enabled(true);
            true
        },
        |s, pressed| {
            if !pressed || !s.monitoring_enabled() {
                return false;
            }
            s.set_monitoring_enabled(false);
            true
        },
    );
    let push_to_mute = hk.register("libobs.push-to-mute", &t.push_to_mute, |s, pressed| {
        s.set_user_push_to_mute_pressed(pressed);
    });
    let push_to_talk = hk.register("libobs.push-to-talk", &t.push_to_talk, |s, pressed| {
        s.set_user_push_to_talk_pressed(pressed);
    });
    AudioHotkeys { mute_unmute, monitor_on_off, push_to_mute, push_to_talk }
}
