//! Une source vivante (`struct obs_source`).

use crate::core::CoreShared;
use crate::hotkeys::{AudioHotkeys, SourceHotkeys};
use crate::{LoadContext, RegisteredType, SaveContext, SourceImpl, SourceKind, flags};
use obs_callback::{Calldata, Object, ProcHandler, SignalHandler};
use obs_data::{Data, DataArray};
use obs_properties::Properties;
use obs_scene::{DeinterlaceFieldOrder, DeinterlaceMode};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

pub(crate) struct State {
    /// Champs enregistrés (nom, réglages, état audio…) ; `filters` y reste
    /// vide, les filtres vivants sont dans `State::filters`.
    pub(crate) model: obs_scene::Source,
    /// Filtres dans l'ordre de la liste d'OBS (celui du fichier). Le C les
    /// range à l'envers en mémoire (`da_insert(…, 0, …)`) et les réécrit
    /// dans cet ordre.
    pub(crate) filters: Vec<Source>,
    pub(crate) instance: Option<Box<dyn SourceImpl>>,
    /// Document d'origine : les clés inconnues du moteur y sont gardées.
    pub(crate) saved: Data,
}

pub(crate) struct SourceInner {
    pub(crate) uuid: String,
    pub(crate) reg: Option<RegisteredType>,
    pub(crate) private: bool,
    pub(crate) signals: SignalHandler,
    pub(crate) procs: ProcHandler,
    pub(crate) state: Mutex<State>,
    pub(crate) core: Weak<CoreShared>,
    pub(crate) hotkeys: SourceHotkeys,
    pub(crate) audio_hotkeys: Mutex<AudioHotkeys>,
    pub(crate) user_push_to_mute_pressed: AtomicBool,
    pub(crate) user_push_to_talk_pressed: AtomicBool,
}

impl Drop for SourceInner {
    /// `obs_context_data_free` : les raccourcis de la source disparaissent
    /// avec elle.
    fn drop(&mut self) {
        self.hotkeys.hotkeys.release_context(self.hotkeys.ctx);
    }
}

/// Référence partagée vers une source ; se clone à moindre coût.
#[derive(Clone)]
pub struct Source(pub(crate) Arc<SourceInner>);

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Source {}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.lock();
        f.debug_struct("Source")
            .field("name", &s.model.name)
            .field("id", &s.model.versioned_id)
            .field("uuid", &self.0.uuid)
            .finish_non_exhaustive()
    }
}

/// Source passée en paramètre `ptr` d'un signal.
pub fn source_param(cd: &Calldata, name: &str) -> Option<Source> {
    let obj = cd.get_ptr(name).flatten()?.clone();
    obj.downcast::<SourceInner>().ok().map(Source)
}

impl Source {
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn object(&self) -> Object {
        self.0.clone()
    }

    /// Calldata avec le paramètre `source`.
    fn calldata(&self) -> Calldata {
        let mut cd = Calldata::new();
        cd.set_ptr("source", Some(self.object()));
        cd
    }

    /// `obs_source_dosignal` : signal global (si publique) puis signal de la source.
    pub(crate) fn dosignal(&self, global: Option<&str>, local: Option<&str>) {
        let mut cd = self.calldata();
        if let Some(g) = global
            && !self.0.private
            && let Some(core) = self.0.core.upgrade()
        {
            core.signals.signal(g, &mut cd);
        }
        if let Some(l) = local {
            self.0.signals.signal(l, &mut cd);
        }
    }

    // ---------------------------------------------------------- identité

    pub fn uuid(&self) -> &str {
        &self.0.uuid
    }
    pub fn name(&self) -> String {
        self.lock().model.name.clone()
    }
    /// Identifiant sans version.
    pub fn id(&self) -> String {
        self.lock().model.id.clone()
    }
    pub fn versioned_id(&self) -> String {
        self.lock().model.versioned_id.clone()
    }
    /// `None` si le type n'est pas enregistré (source gardée telle quelle).
    pub fn kind(&self) -> Option<SourceKind> {
        self.0.reg.as_ref().map(RegisteredType::kind)
    }
    pub fn registered_type(&self) -> Option<&RegisteredType> {
        self.0.reg.as_ref()
    }
    pub fn is_private(&self) -> bool {
        self.0.private
    }
    /// Le type de la source n'est pas enregistré dans ce moteur.
    pub fn is_missing_type(&self) -> bool {
        self.0.reg.is_none()
    }
    /// La création de l'instance a réussi.
    pub fn has_instance(&self) -> bool {
        self.lock().instance.is_some()
    }
    pub fn is_scene(&self) -> bool {
        self.lock().model.is_scene()
    }
    pub fn is_group(&self) -> bool {
        self.lock().model.is_group()
    }
    /// `obs_source_get_output_flags`
    pub fn output_flags(&self) -> u32 {
        self.0.reg.as_ref().map_or(0, |r| r.output_flags)
    }
    pub fn signal_handler(&self) -> &SignalHandler {
        &self.0.signals
    }
    pub fn proc_handler(&self) -> &ProcHandler {
        &self.0.procs
    }

    /// Accès en lecture à l'instance (pour une scène, par exemple).
    pub fn with_instance<R>(&self, f: impl FnOnce(Option<&dyn SourceImpl>) -> R) -> R {
        let s = self.lock();
        f(s.instance.as_deref())
    }

    /// Accès en écriture à l'instance.
    pub fn with_instance_mut<R>(&self, f: impl FnOnce(Option<&mut dyn SourceImpl>) -> R) -> R {
        let mut s = self.lock();
        match s.instance.as_mut() {
            Some(i) => f(Some(&mut **i)),
            None => f(None),
        }
    }

    // ---------------------------------------------------------- raccourcis

    /// Raccourcis de la source.
    pub fn hotkeys(&self) -> &SourceHotkeys {
        &self.0.hotkeys
    }

    /// Identifiants des raccourcis audio (muet, écoute, push-to-mute/talk).
    pub fn audio_hotkeys(&self) -> AudioHotkeys {
        *self.0.audio_hotkeys.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Touche push-to-mute enfoncée (`user_push_to_mute_pressed`).
    pub fn user_push_to_mute_pressed(&self) -> bool {
        self.0.user_push_to_mute_pressed.load(Ordering::Relaxed)
    }

    pub fn user_push_to_talk_pressed(&self) -> bool {
        self.0.user_push_to_talk_pressed.load(Ordering::Relaxed)
    }

    pub(crate) fn set_user_push_to_mute_pressed(&self, pressed: bool) {
        self.0.user_push_to_mute_pressed.store(pressed, Ordering::Relaxed);
    }

    pub(crate) fn set_user_push_to_talk_pressed(&self, pressed: bool) {
        self.0.user_push_to_talk_pressed.store(pressed, Ordering::Relaxed);
    }

    // ---------------------------------------------------------- réglages

    /// Réglages (valeurs utilisateur et valeurs par défaut).
    pub fn settings(&self) -> Data {
        self.lock().model.settings.clone()
    }

    /// `obs_source_update` : fusionne `settings` dans les réglages, prévient
    /// l'instance puis émet « update ». Le C diffère l'appel au prochain
    /// rendu pour une source vidéo ; ici il est immédiat, il n'y a pas
    /// encore de rendu.
    pub fn update(&self, settings: Option<&Data>) {
        let updated = {
            let mut s = self.lock();
            if let Some(new) = settings {
                s.model.settings.apply(new);
            }
            let State { model, instance, .. } = &mut *s;
            match instance {
                Some(i) => {
                    i.update(&model.settings);
                    true
                }
                None => false,
            }
        };
        if updated {
            self.dosignal(Some("source_update"), Some("update"));
        }
    }

    /// `obs_source_set_name` : émet « rename » (et « source_rename » si
    /// la source est publique) avec l'ancien et le nouveau nom.
    pub fn set_name(&self, name: &str) {
        let prev = {
            let mut s = self.lock();
            if !name.is_empty() && s.model.name == name {
                return;
            }
            std::mem::replace(&mut s.model.name, name.to_owned())
        };
        let mut cd = self.calldata();
        cd.set_string("new_name", Some(name));
        cd.set_string("prev_name", Some(&prev));
        if !self.0.private
            && let Some(core) = self.0.core.upgrade()
        {
            core.signals.signal("source_rename", &mut cd);
        }
        self.0.signals.signal("rename", &mut cd);
    }

    /// Propriétés de l'instance, sinon celles du type.
    pub fn properties(&self) -> Properties {
        if let Some(p) = self.lock().instance.as_ref().and_then(|i| i.properties()) {
            return p;
        }
        self.0.reg.as_ref().map(|r| r.info.properties()).unwrap_or_default()
    }

    pub fn width(&self) -> u32 {
        self.lock().instance.as_ref().map_or(0, |i| i.width())
    }
    pub fn height(&self) -> u32 {
        self.lock().instance.as_ref().map_or(0, |i| i.height())
    }

    // ---------------------------------------------------------- audio

    pub fn volume(&self) -> f32 {
        self.lock().model.volume
    }

    /// `obs_source_set_volume` : les abonnés de « volume » peuvent modifier
    /// la valeur avant qu'elle soit appliquée.
    pub fn set_volume(&self, volume: f32) {
        let mut cd = self.calldata();
        cd.set_float("volume", f64::from(volume));
        self.0.signals.signal("volume", &mut cd);
        if !self.0.private
            && let Some(core) = self.0.core.upgrade()
        {
            core.signals.signal("source_volume", &mut cd);
        }
        self.lock().model.volume = cd.float("volume") as f32;
    }

    pub fn balance(&self) -> f32 {
        self.lock().model.balance
    }

    /// `obs_source_set_balance_value`
    pub fn set_balance(&self, balance: f32) {
        let mut cd = self.calldata();
        cd.set_float("balance", f64::from(balance));
        self.0.signals.signal("audio_balance", &mut cd);
        self.lock().model.balance = cd.float("balance") as f32;
    }

    /// Décalage de synchronisation, en nanosecondes.
    pub fn sync_offset(&self) -> i64 {
        self.lock().model.sync
    }

    /// `obs_source_set_sync_offset`
    pub fn set_sync_offset(&self, offset: i64) {
        let mut cd = self.calldata();
        cd.set_int("offset", offset);
        self.0.signals.signal("audio_sync", &mut cd);
        self.lock().model.sync = cd.int("offset");
    }

    fn audio_capable(&self) -> bool {
        self.is_missing_type() || self.output_flags() & flags::AUDIO != 0
    }

    /// `obs_source_get_audio_mixers` : 0 pour une source sans audio.
    pub fn audio_mixers(&self) -> u32 {
        if self.audio_capable() { self.lock().model.mixers } else { 0 }
    }

    /// `obs_source_set_audio_mixers` (sans effet sans audio, ou si inchangé).
    pub fn set_audio_mixers(&self, mixers: u32) {
        if !self.audio_capable() || self.lock().model.mixers == mixers {
            return;
        }
        let mut cd = self.calldata();
        cd.set_int("mixers", i64::from(mixers));
        self.0.signals.signal("audio_mixers", &mut cd);
        self.lock().model.mixers = cd.int("mixers") as u32;
    }

    pub fn muted(&self) -> bool {
        self.lock().model.muted
    }

    /// `obs_source_set_muted`
    pub fn set_muted(&self, muted: bool) {
        self.lock().model.muted = muted;
        let mut cd = self.calldata();
        cd.set_bool("muted", muted);
        self.0.signals.signal("mute", &mut cd);
    }

    pub fn enabled(&self) -> bool {
        self.lock().model.enabled
    }

    /// `obs_source_set_enabled`
    pub fn set_enabled(&self, enabled: bool) {
        self.lock().model.enabled = enabled;
        let mut cd = self.calldata();
        cd.set_bool("enabled", enabled);
        self.0.signals.signal("enable", &mut cd);
    }

    pub fn flags(&self) -> u32 {
        self.lock().model.flags
    }

    /// `obs_source_set_flags` : émet « update_flags » si la valeur change.
    pub fn set_flags(&self, flags: u32) {
        {
            let mut s = self.lock();
            if s.model.flags == flags {
                return;
            }
            s.model.flags = flags;
        }
        let mut cd = self.calldata();
        cd.set_int("flags", i64::from(flags));
        self.0.signals.signal("update_flags", &mut cd);
    }

    pub fn monitoring_enabled(&self) -> bool {
        self.lock().model.monitoring_enabled
    }

    /// `obs_source_set_monitoring_enabled` : « monitor » puis, pour les
    /// anciens abonnés, « audio_monitoring » avec le type équivalent.
    pub fn set_monitoring_enabled(&self, enabled: bool) {
        {
            let mut s = self.lock();
            if s.model.monitoring_enabled == enabled {
                return;
            }
            s.model.monitoring_enabled = enabled;
        }
        let mut cd = self.calldata();
        cd.set_bool("monitor", enabled);
        self.0.signals.signal("monitor", &mut cd);
        let mut compat = self.calldata();
        let ty = if enabled { obs_scene::MonitoringType::MonitorAndOutput } else { obs_scene::MonitoringType::None };
        compat.set_int("type", ty.to_int());
        self.0.signals.signal("audio_monitoring", &mut compat);
    }

    pub fn push_to_mute(&self) -> (bool, u64) {
        let s = self.lock();
        (s.model.push_to_mute, s.model.push_to_mute_delay)
    }

    /// `obs_source_enable_push_to_mute` (signal seulement si changé).
    pub fn enable_push_to_mute(&self, enabled: bool) {
        let changed = std::mem::replace(&mut self.lock().model.push_to_mute, enabled) != enabled;
        if changed {
            let mut cd = self.calldata();
            cd.set_bool("enabled", enabled);
            self.0.signals.signal("push_to_mute_changed", &mut cd);
        }
    }

    pub fn set_push_to_mute_delay(&self, delay: u64) {
        self.lock().model.push_to_mute_delay = delay;
        let mut cd = self.calldata();
        cd.set_int("delay", delay as i64);
        self.0.signals.signal("push_to_mute_delay", &mut cd);
    }

    pub fn push_to_talk(&self) -> (bool, u64) {
        let s = self.lock();
        (s.model.push_to_talk, s.model.push_to_talk_delay)
    }

    pub fn enable_push_to_talk(&self, enabled: bool) {
        let changed = std::mem::replace(&mut self.lock().model.push_to_talk, enabled) != enabled;
        if changed {
            let mut cd = self.calldata();
            cd.set_bool("enabled", enabled);
            self.0.signals.signal("push_to_talk_changed", &mut cd);
        }
    }

    pub fn set_push_to_talk_delay(&self, delay: u64) {
        self.lock().model.push_to_talk_delay = delay;
        let mut cd = self.calldata();
        cd.set_int("delay", delay as i64);
        self.0.signals.signal("push_to_talk_delay", &mut cd);
    }

    pub fn deinterlace(&self) -> (DeinterlaceMode, DeinterlaceFieldOrder) {
        let s = self.lock();
        (s.model.deinterlace_mode, s.model.deinterlace_field_order)
    }

    pub fn set_deinterlace(&self, mode: DeinterlaceMode, order: DeinterlaceFieldOrder) {
        let mut s = self.lock();
        s.model.deinterlace_mode = mode;
        s.model.deinterlace_field_order = order;
    }

    // ---------------------------------------------------------- filtres

    /// Filtres, dans l'ordre de la liste d'OBS.
    pub fn filters(&self) -> Vec<Source> {
        self.lock().filters.clone()
    }

    pub fn filter_by_name(&self, name: &str) -> Option<Source> {
        self.filters().into_iter().find(|f| f.name() == name)
    }

    /// `obs_source_filter_add` : refusé si déjà présent ou si ce n'est pas
    /// un filtre ; émet « source_filter_add » puis « filter_add ».
    pub fn add_filter(&self, filter: &Source) -> bool {
        if filter == self {
            return false;
        }
        // Le C n'impose le type qu'aux sources dont le type est connu.
        if !self.is_missing_type() && filter.kind() != Some(SourceKind::Filter) && !filter.is_missing_type() {
            log::warn!("« {} » n'est pas un filtre", filter.name());
            return false;
        }
        {
            let mut s = self.lock();
            if s.filters.contains(filter) {
                log::warn!("Tried to add a filter that was already present on the source");
                return false;
            }
            s.filters.push(filter.clone());
        }
        let mut cd = self.calldata();
        cd.set_ptr("filter", Some(filter.object()));
        if let Some(core) = self.0.core.upgrade() {
            core.signals.signal("source_filter_add", &mut cd);
        }
        self.0.signals.signal("filter_add", &mut cd);
        true
    }

    /// `obs_source_filter_remove`
    pub fn remove_filter(&self, filter: &Source) -> bool {
        {
            let mut s = self.lock();
            let Some(i) = s.filters.iter().position(|f| f == filter) else { return false };
            s.filters.remove(i);
        }
        let mut cd = self.calldata();
        cd.set_ptr("filter", Some(filter.object()));
        if let Some(core) = self.0.core.upgrade() {
            core.signals.signal("source_filter_remove", &mut cd);
        }
        self.0.signals.signal("filter_remove", &mut cd);
        true
    }

    /// Déplace un filtre à la position `index` de la liste ; émet
    /// « reorder_filters ».
    pub fn move_filter(&self, filter: &Source, index: usize) -> bool {
        {
            let mut s = self.lock();
            let Some(i) = s.filters.iter().position(|f| f == filter) else { return false };
            let f = s.filters.remove(i);
            let index = index.min(s.filters.len());
            s.filters.insert(index, f);
        }
        self.dosignal(None, Some("reorder_filters"));
        true
    }

    // ---------------------------------------------------------- cycle de vie

    /// Active la source (`obs_source_activate`, sans le rendu).
    pub fn activate(&self) {
        if let Some(i) = self.lock().instance.as_mut() {
            i.activate();
        }
        self.dosignal(Some("source_activate"), Some("activate"));
    }

    pub fn deactivate(&self) {
        if let Some(i) = self.lock().instance.as_mut() {
            i.deactivate();
        }
        self.dosignal(Some("source_deactivate"), Some("deactivate"));
    }

    pub fn show(&self) {
        if let Some(i) = self.lock().instance.as_mut() {
            i.show();
        }
        self.dosignal(Some("source_show"), Some("show"));
    }

    pub fn hide(&self) {
        if let Some(i) = self.lock().instance.as_mut() {
            i.hide();
        }
        self.dosignal(Some("source_hide"), Some("hide"));
    }

    pub fn video_tick(&self, seconds: f32) {
        if let Some(i) = self.lock().instance.as_mut() {
            i.video_tick(seconds);
        }
    }

    /// `obs_source_load` : appelle `load` de l'instance puis émet « load ».
    pub(crate) fn load_one(&self, ctx: &LoadContext<'_>) {
        let ctx = LoadContext { base_canvas: ctx.base_canvas, kinds: ctx.kinds, hotkeys: Some(self.0.hotkeys.clone()) };
        {
            let mut s = self.lock();
            let State { model, instance, .. } = &mut *s;
            if let Some(i) = instance {
                i.load(&model.settings, &ctx);
            }
        }
        self.dosignal(Some("source_load"), Some("load"));
    }

    /// `obs_source_load2` : la source puis ses filtres, du dernier au premier.
    pub(crate) fn load(&self, ctx: &LoadContext<'_>) {
        self.load_one(ctx);
        for f in self.filters().iter().rev() {
            f.load_one(ctx);
        }
    }

    /// `obs_save_source` : document complet de la source et de ses filtres.
    pub fn save(&self, ctx: &SaveContext, api_version: u32) -> Data {
        let mixers = self.audio_mixers();
        let (mut d, filters) = {
            let mut s = self.lock();
            let State { model, instance, saved, filters } = &mut *s;
            if let Some(i) = instance {
                i.save(&mut model.settings, ctx);
            }
            let mut m = model.clone();
            // obs_hotkeys_save_source : les raccourcis enregistrés
            // remplacent les données lues.
            m.hotkeys = self.0.hotkeys.hotkeys.save_context_data(self.0.hotkeys.ctx);
            m.prev_ver = api_version;
            m.mixers = mixers;
            let mut d = saved.clone();
            m.save_into(&mut d);
            (d, filters.clone())
        };
        self.dosignal(Some("source_save"), Some("save"));

        if filters.is_empty() {
            d.erase("filters");
        } else {
            let array: DataArray = filters.iter().map(|f| f.save(ctx, api_version)).collect();
            d.set_array("filters", array);
        }
        d
    }

    /// Retire la source (`obs_source_remove`) : émet « remove ».
    pub fn remove(&self) {
        if let Some(core) = self.0.core.upgrade() {
            core.forget(self);
        }
        self.dosignal(Some("source_remove"), Some("remove"));
    }
}
