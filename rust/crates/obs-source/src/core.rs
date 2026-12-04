//! Le cœur : registre, sources publiques, signaux globaux, chargement et
//! enregistrement (`obs.c`).

use crate::hotkeys::{AudioHotkeys, SourceHotkeys, init_audio_hotkeys};
use crate::registry::{RegisterError, Registry};
use crate::scene::{GroupType, SceneType};
use crate::source::{Source, SourceInner, State};
use crate::{LoadContext, OBS_SIGNALS, SOURCE_SIGNALS, SaveContext, SourceKind, SourceType};
use obs_callback::{Calldata, ProcHandler, SignalHandler};
use obs_data::{Data, DataArray};
use obs_hotkey::Hotkeys;
use obs_scene::{Canvas, SceneCollection, semantic_version};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard};

pub(crate) struct CoreShared {
    pub(crate) signals: Arc<SignalHandler>,
    pub(crate) hotkeys: Arc<Hotkeys>,
    pub(crate) registry: RwLock<Registry>,
    /// Sources publiques, dans l'ordre de création.
    pub(crate) sources: RwLock<Vec<Source>>,
}

impl CoreShared {
    /// Retire une source de la liste publique.
    pub(crate) fn forget(&self, source: &Source) {
        self.sources.write().unwrap_or_else(|e| e.into_inner()).retain(|s| s != source);
    }
}

/// Le moteur (`obs_core` réduit aux sources).
pub struct Obs {
    shared: Arc<CoreShared>,
    api_version: u32,
    base_canvas: Mutex<Canvas>,
}

impl Default for Obs {
    fn default() -> Self {
        Self::new()
    }
}

/// `LIBOBS_API_VER` de ce dépôt (`libobs/obs-config.h`).
pub const LIBOBS_API_VER: u32 = semantic_version(33, 0, 1);

impl Obs {
    /// Moteur avec les types « scene » et « group » déjà enregistrés.
    pub fn new() -> Self {
        Self::with_api_version(LIBOBS_API_VER)
    }

    /// Comme [`Obs::new`], en écrivant `api_version` dans `prev_ver` à
    /// l'enregistrement (libobs y met toujours sa propre version).
    pub fn with_api_version(api_version: u32) -> Self {
        let signals = Arc::new(SignalHandler::new());
        signals.add_all(OBS_SIGNALS);
        let obs = Self {
            shared: Arc::new(CoreShared {
                hotkeys: Arc::new(Hotkeys::new(Some(signals.clone()))),
                signals,
                registry: RwLock::new(Registry::new()),
                sources: RwLock::new(Vec::new()),
            }),
            api_version,
            base_canvas: Mutex::new(Canvas::default()),
        };
        obs.register_source(SceneType::new(GroupType::Scene)).expect("type scene");
        obs.register_source(SceneType::new(GroupType::Group)).expect("type group");
        obs
    }

    pub fn api_version(&self) -> u32 {
        self.api_version
    }

    /// Signaux globaux (`obs_get_signal_handler`).
    pub fn signals(&self) -> &SignalHandler {
        &self.shared.signals
    }

    /// Raccourcis clavier (`obs->hotkeys`) ; leurs signaux passent par
    /// [`Obs::signals`].
    pub fn hotkeys(&self) -> &Arc<Hotkeys> {
        &self.shared.hotkeys
    }

    pub fn base_canvas(&self) -> Canvas {
        *self.base_canvas.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_base_canvas(&self, c: Canvas) {
        *self.base_canvas.lock().unwrap_or_else(|e| e.into_inner()) = c;
    }

    /// `obs_register_source`
    pub fn register_source(&self, info: impl SourceType) -> Result<(), RegisterError> {
        self.shared.registry.write().unwrap_or_else(|e| e.into_inner()).register(Arc::new(info)).map(|_| ())
    }

    pub fn registry(&self) -> RwLockReadGuard<'_, Registry> {
        self.shared.registry.read().unwrap_or_else(|e| e.into_inner())
    }

    // ------------------------------------------------------------ création

    /// `obs_source_create` : nouvel UUID, réglages complétés par les valeurs
    /// par défaut du type. Un type inconnu donne une source sans instance.
    pub fn create_source(&self, versioned_id: &str, name: &str, settings: Option<&Data>) -> Source {
        let uuid = uuid::Uuid::new_v4().to_string();
        let mut model = obs_scene::Source::from_data(&Data::new());
        model.settings = settings.cloned().unwrap_or_default();
        self.create_internal(versioned_id, name, &uuid, model, Data::new(), false)
    }

    /// `obs_source_create_private` : absente de la liste publique.
    pub fn create_private_source(&self, versioned_id: &str, name: &str, settings: Option<&Data>) -> Source {
        let uuid = uuid::Uuid::new_v4().to_string();
        let mut model = obs_scene::Source::from_data(&Data::new());
        model.settings = settings.cloned().unwrap_or_default();
        self.create_internal(versioned_id, name, &uuid, model, Data::new(), true)
    }

    fn create_internal(
        &self,
        versioned_id: &str,
        name: &str,
        uuid: &str,
        mut model: obs_scene::Source,
        saved: Data,
        mut private: bool,
    ) -> Source {
        let reg = self.registry().find(versioned_id).cloned();
        match &reg {
            None => {
                log::error!("Source ID '{versioned_id}' not found");
                if model.id.is_empty() {
                    model.id = versioned_id.to_owned();
                }
            }
            Some(r) => {
                // Les filtres sont toujours privés.
                if r.kind() == SourceKind::Filter {
                    private = true;
                }
                model.id = r.id().to_owned();
            }
        }
        model.versioned_id = versioned_id.to_owned();
        model.name = name.to_owned();
        model.uuid = uuid.to_owned();
        model.filters.clear();

        if let Some(r) = &reg {
            r.info.defaults(&mut model.settings);
        }
        let settings = model.settings.clone();
        let hotkeys = self.shared.hotkeys.clone();
        let ctx = hotkeys.create_context(std::mem::take(&mut model.hotkeys));

        let signals = SignalHandler::new();
        signals.add_all(SOURCE_SIGNALS);
        let source = Source(Arc::new_cyclic(|weak| SourceInner {
            uuid: uuid.to_owned(),
            reg: reg.clone(),
            private,
            signals,
            procs: ProcHandler::new(),
            state: Mutex::new(State { model, filters: Vec::new(), instance: None, saved }),
            core: Arc::downgrade(&self.shared),
            hotkeys: SourceHotkeys { hotkeys, ctx, source: weak.clone(), private },
            audio_hotkeys: Mutex::new(AudioHotkeys::default()),
            user_push_to_mute_pressed: AtomicBool::new(false),
            user_push_to_talk_pressed: AtomicBool::new(false),
        }));

        // Comme obs_source_create_internal : raccourcis audio, puis création
        // de l'instance (qui peut enregistrer les siens).
        let audio = init_audio_hotkeys(&source, source.hotkeys());
        *source.0.audio_hotkeys.lock().unwrap_or_else(|e| e.into_inner()) = audio;
        let mut instance = reg.as_ref().and_then(|r| {
            let i = r.info.create(&settings);
            if i.is_none() {
                log::error!("Failed to create source '{name}'!");
            }
            i
        });
        if let Some(i) = instance.as_mut() {
            i.init_hotkeys(source.hotkeys());
        }
        source.lock().instance = instance;

        if !private {
            self.shared.sources.write().unwrap_or_else(|e| e.into_inner()).push(source.clone());
            let mut cd = Calldata::new();
            cd.set_ptr("source", Some(source.0.clone()));
            self.shared.signals.signal("source_create", &mut cd);
        }
        source
    }

    // ------------------------------------------------------------ recherche

    /// Sources publiques, dans l'ordre de création.
    pub fn sources(&self) -> Vec<Source> {
        self.shared.sources.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// `obs_get_source_by_name`
    pub fn source_by_name(&self, name: &str) -> Option<Source> {
        self.sources().into_iter().find(|s| s.name() == name)
    }

    /// `obs_get_source_by_uuid`
    pub fn source_by_uuid(&self, uuid: &str) -> Option<Source> {
        self.shared.sources.read().unwrap_or_else(|e| e.into_inner()).iter().find(|s| s.uuid() == uuid).cloned()
    }

    // ------------------------------------------------------------ chargement

    /// `obs_load_source` : une source et ses filtres, depuis un document
    /// enregistré (valeurs par défaut et migrations de libobs).
    pub fn load_source(&self, d: &Data) -> Source {
        self.load_source_type(d, false)
    }

    fn load_source_type(&self, d: &Data, private: bool) -> Source {
        let mut model = obs_scene::Source::from_data(d);
        let filters = std::mem::take(&mut model.filters);
        let versioned_id = model.versioned_id.clone();
        let (name, uuid) = (model.name.clone(), model.uuid.clone());
        let source = self.create_internal(&versioned_id, &name, &uuid, model, d.clone(), private);

        // Rejoue les réglages comme obs_load_source_type, pour que les
        // abonnés et les règles des accesseurs s'appliquent.
        let m = source.lock().model.clone();
        source.set_volume(m.volume);
        source.set_balance(m.balance);
        source.set_sync_offset(m.sync);
        source.set_enabled(m.enabled);
        source.set_muted(m.muted);

        let saved_filters = d.get_array("filters");
        for (i, _) in filters.iter().enumerate() {
            if let Some(fd) = saved_filters.and_then(|a| a.get(i)) {
                let filter = self.load_source_type(fd, true);
                source.add_filter(&filter);
            }
        }
        source
    }

    /// `obs_load_sources` : crée toutes les sources puis les charge, pour
    /// que les scènes retrouvent leurs éléments.
    pub fn load_sources(&self, arrays: &[&DataArray]) -> Vec<Source> {
        let created: Vec<Source> = arrays.iter().flat_map(|a| a.iter()).map(|d| self.load_source(d)).collect();

        // Nature des sources, pour les éléments de scène.
        let kinds: Vec<(String, String, bool, bool)> =
            created.iter().map(|s| (s.uuid().to_owned(), s.name(), s.is_scene(), s.is_group())).collect();
        let find = |uuid: &str, name: &str| {
            kinds
                .iter()
                .find(|(u, n, _, _)| if uuid.is_empty() { n == name } else { u == uuid })
                .map(|(_, _, scene, group)| (*scene, *group))
        };
        let ctx = LoadContext { base_canvas: self.base_canvas(), kinds: &find, hotkeys: None };
        for s in &created {
            s.load(&ctx);
        }
        created
    }

    /// Charge une collection de scènes : canevas, sources et groupes.
    pub fn load_collection(&self, collection: &SceneCollection) -> Vec<Source> {
        self.set_base_canvas(collection.base_canvas());
        let empty = DataArray::new();
        let sources = collection.data.get_array("sources").unwrap_or(&empty);
        let groups = collection.data.get_array("groups").unwrap_or(&empty);
        let loaded = self.load_sources(&[sources, groups]);
        let mut cd = Calldata::new();
        cd.set_int("sources", loaded.len() as i64);
        self.shared.signals.signal("collection_loaded", &mut cd);
        loaded
    }

    // ------------------------------------------------------------ enregistrement

    /// `obs_save_source`
    pub fn save_source(&self, source: &Source) -> Data {
        source.save(&SaveContext { base_canvas: self.base_canvas() }, self.api_version)
    }

    /// Réécrit les tableaux `sources` et `groups` de la collection à partir
    /// des sources vivantes : celles du fichier gardent leur place, les
    /// nouvelles sont ajoutées à la fin, les sources retirées disparaissent.
    pub fn save_collection(&self, collection: &mut SceneCollection) {
        let live = self.sources();
        let mut written = vec![false; live.len()];
        for key in ["sources", "groups"] {
            let old = collection.data.get_array(key).cloned().unwrap_or_default();
            let mut out = DataArray::new();
            for d in old.iter() {
                let (uuid, name) = (d.get_string("uuid"), d.get_string("name"));
                let found = live.iter().position(|s| if uuid.is_empty() { s.name() == name } else { s.uuid() == uuid });
                if let Some(i) = found {
                    written[i] = true;
                    out.push(self.save_source(&live[i]));
                }
            }
            for (i, s) in live.iter().enumerate() {
                if !written[i] && (s.is_group() == (key == "groups")) {
                    written[i] = true;
                    out.push(self.save_source(s));
                }
            }
            if collection.data.contains(key) || !out.is_empty() {
                collection.data.set_array(key, out);
            }
        }
    }
}
