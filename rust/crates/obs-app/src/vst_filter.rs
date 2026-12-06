//! Filtre « Plug-in VST 2.x » d'`obs-vst` (`obs-vst.cpp`) : un plug-in
//! par filtre, chargé et réglé par le fil de l'interface (`vst_update`),
//! appliqué par le fil de capture de la tranche (`vst_filter_audio`).
//! Son état part dans la collection à chaque enregistrement (`vst_save` :
//! `chunk_data`, `chunk_hash`).

use crate::model::Loaded;
use base64::Engine as _;
use obs_audio::filters::{AudioFilter, AudioInfo};
use obs_data::Data;
use obs_platform::vst::Effect;
use obs_scene::Source;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

pub const ID: &str = "vst_filter";
/// `OPEN_VST_SETTINGS`
pub const OPEN: &str = "open_vst_settings";
/// `CLOSE_VST_SETTINGS`
pub const CLOSE: &str = "close_vst_settings";
/// `OPEN_WHEN_ACTIVE_VST_SETTINGS`
pub const OPEN_WHEN_ACTIVE: &str = "open_when_active_vst_settings";

/// Un filtre VST de la collection.
struct Entry {
    /// Application qui tient le filtre (une seule hors des essais).
    owner: u64,
    /// Source du filtre.
    parent: String,
    /// `pluginPath` : chemin tenté (vide après `unloadEffect`).
    path: String,
    effect: Option<Arc<Effect>>,
    /// Pourquoi le plug-in n'est pas chargé.
    error: Option<String>,
    /// Réglages lus au dernier `vst_update` (`None` : pas encore créé).
    settings: Option<Data>,
    /// « source: filtre », début du titre de l'interface.
    names: (String, String),
}

static REGISTRY: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Change quand un plug-in est chargé ou retiré : la chaîne audio relit.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static OWNERS: AtomicU64 = AtomicU64::new(0);

/// Identifiant d'une application, propriétaire de ses filtres.
pub fn new_owner() -> u64 {
    OWNERS.fetch_add(1, Ordering::Relaxed)
}

fn registry() -> MutexGuard<'static, HashMap<String, Entry>> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

fn bump() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

fn b64() -> base64::engine::GeneralPurpose {
    // `QByteArray::fromBase64` tolère un remplissage absent.
    base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    )
}

impl Entry {
    fn title(&self, effect: &Effect) -> String {
        let (source, filter) = &self.names;
        let source = if source.is_empty() { "VST 2.x" } else { source.as_str() };
        if filter.is_empty() {
            format!("{source} - {}", effect.name)
        } else {
            format!("{source}: {filter} - {}", effect.name)
        }
    }

    /// `unloadEffect`
    fn unload(&mut self) {
        if let Some(e) = self.effect.take() {
            e.close_editor();
            bump();
        }
        self.error = None;
        self.path.clear();
    }

    /// `vst_update`
    fn update(&mut self, settings: &Data) {
        self.settings = Some(settings.clone());
        let path = settings.get_string("plugin_path").to_owned();
        if path.is_empty() {
            self.unload();
            return;
        }
        // `loadEffectFromPath`
        if self.path != path {
            self.unload();
            log::info!("User selected new VST plugin: '{path}'");
        }
        if self.effect.is_none() {
            self.path.clone_from(&path);
            match Effect::load(&path, f64::from(crate::audio::output_rate())) {
                Ok(e) => {
                    let e = Arc::new(e);
                    self.effect = Some(e.clone());
                    self.error = None;
                    bump();
                    if settings.get_bool(OPEN_WHEN_ACTIVE)
                        && let Err(err) = e.open_editor(&self.title(&e))
                    {
                        log::warn!("VST Plug-in: {err}");
                    }
                }
                Err(err) => {
                    log::warn!("VST Plug-in: Can't load effect! ({err})");
                    self.error = Some(err);
                }
            }
        }
        let Some(e) = &self.effect else { return };
        let hash = obs_platform::vst::file_md5(&path);
        let chunk_hash = settings.get_string("chunk_hash");
        let chunk_data = settings.get_string("chunk_data");
        let hashes_match = !chunk_hash.is_empty() && hash == chunk_hash;
        if !chunk_data.is_empty() && (hashes_match || chunk_hash.is_empty()) {
            e.set_chunk(&b64().decode(chunk_data.trim()).unwrap_or_default());
        }
    }

    /// `vst_save` : état du plug-in et empreinte de son fichier.
    fn saved(&self) -> (String, String) {
        match &self.effect {
            Some(e) => {
                (base64::engine::general_purpose::STANDARD.encode(e.chunk()), obs_platform::vst::file_md5(e.path()))
            }
            None => (String::new(), obs_platform::vst::file_md5(&self.path)),
        }
    }
}

/// Filtres VST de la collection : `(source, filtre)`.
fn vst_filters(l: &Loaded) -> Vec<(&Source, &Source)> {
    let parents = l.sources.iter().chain(l.scenes.iter().map(|(s, _)| s)).chain(l.globals.iter().map(|(_, g)| g));
    parents.flat_map(|p| p.filters.iter().filter(|f| f.id == ID).map(move |f| (p, f))).collect()
}

/// Suit la collection : un filtre nouveau ou dont les réglages changent
/// passe par `vst_update`, un filtre disparu est détruit (`vst_destroy`).
pub fn sync(owner: u64, l: Option<&Loaded>) {
    let mut reg = registry();
    let mut seen = HashSet::new();
    for (parent, f) in l.map(vst_filters).unwrap_or_default() {
        seen.insert(f.uuid.clone());
        let e = reg.entry(f.uuid.clone()).or_insert_with(|| Entry {
            owner,
            parent: parent.uuid.clone(),
            path: String::new(),
            effect: None,
            error: None,
            settings: None,
            names: Default::default(),
        });
        e.parent.clone_from(&parent.uuid);
        e.names = (parent.name.clone(), f.name.clone());
        if e.settings.as_ref() != Some(&f.settings) {
            e.update(&f.settings);
        }
    }
    let gone: Vec<String> =
        reg.iter().filter(|(k, e)| e.owner == owner && !seen.contains(*k)).map(|(k, _)| k.clone()).collect();
    for k in gone {
        if let Some(mut e) = reg.remove(&k) {
            e.unload();
        }
    }
}

/// Plug-in chargé du filtre.
pub fn effect(uuid: &str) -> Option<Arc<Effect>> {
    registry().get(uuid).and_then(|e| e.effect.clone())
}

/// `(vstLoaded, isEditorOpen)` pour les propriétés du filtre.
pub fn state(uuid: &str) -> (bool, bool) {
    match effect(uuid) {
        Some(e) => (true, e.is_editor_open()),
        None => (false, false),
    }
}

/// Pourquoi le filtre ne traite pas le son.
pub fn problem(uuid: &str) -> Option<String> {
    let reg = registry();
    let Some(e) = reg.get(uuid) else { return Some("aucun plug-in choisi".into()) };
    if e.effect.is_some() {
        return None;
    }
    Some(match &e.error {
        Some(err) => format!("plug-in non chargé : {err}"),
        None => "aucun plug-in choisi".into(),
    })
}

/// Bouton des propriétés : `open_editor_button_clicked`,
/// `close_editor_button_clicked`.
pub fn click(uuid: &str, key: &str) -> Option<String> {
    let reg = registry();
    let entry = reg.get(uuid)?;
    let e = entry.effect.as_ref()?;
    match key {
        OPEN => e.open_editor(&entry.title(e)).err(),
        CLOSE => {
            e.close_editor();
            None
        }
        _ => None,
    }
}

/// Interfaces fermées par leur croix depuis l'appel précédent.
pub fn poll(owner: u64) -> bool {
    let reg = registry();
    let mut any = false;
    for e in reg.values().filter(|e| e.owner == owner).filter_map(|e| e.effect.as_ref()) {
        any |= e.poll_editor();
    }
    any
}

/// `vst_save` de chaque filtre : écrit `chunk_data` et `chunk_hash` dans
/// ses réglages quand ils diffèrent. Vrai si la collection a changé.
pub fn save_chunks(owner: u64, doc: &mut crate::doc::Doc) -> bool {
    let mut reg = registry();
    let mut changed = false;
    for (uuid, e) in reg.iter_mut().filter(|(_, e)| e.owner == owner) {
        let (data, hash) = e.saved();
        let s = e.settings.get_or_insert_with(Data::new);
        if s.has_user_value("chunk_data")
            && s.has_user_value("chunk_hash")
            && s.get_string("chunk_data") == data
            && s.get_string("chunk_hash") == hash
        {
            continue;
        }
        s.set_string("chunk_data", &data);
        s.set_string("chunk_hash", &hash);
        changed |= doc.edit_filter_quiet(&e.parent, uuid, |s| {
            s.set_string("chunk_data", &data);
            s.set_string("chunk_hash", &hash);
        });
    }
    changed
}

/// Le filtre dans la chaîne audio de la tranche (`vst_filter_audio`).
pub struct VstFilter {
    uuid: String,
    rate: f64,
    generation: u64,
    effect: Option<Arc<Effect>>,
}

impl VstFilter {
    pub fn new(uuid: &str, info: AudioInfo) -> Self {
        Self { uuid: uuid.to_owned(), rate: f64::from(info.sample_rate), generation: u64::MAX, effect: None }
    }
}

impl AudioFilter for VstFilter {
    fn update(&mut self, _settings: &mut Data) {}

    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        let g = GENERATION.load(Ordering::Relaxed);
        // Le fil de l'interface charge peut-être un plug-in : on garde
        // l'ancien jusqu'au paquet suivant plutôt que d'attendre.
        if g != self.generation
            && let Ok(reg) = REGISTRY.try_lock()
        {
            self.effect = reg.get(&self.uuid).and_then(|e| e.effect.clone());
            self.generation = g;
        }
        if let Some(e) = &self.effect {
            e.set_sample_rate(self.rate);
            e.process(planes, frames);
        }
    }
}

impl crate::App {
    /// Chaque image : une interface fermée par sa croix enregistre l'état
    /// du plug-in, comme avant chaque écriture de la collection.
    pub(crate) fn vst_frame(&mut self) {
        let closed = poll(self.vst_owner);
        if closed || self.doc.as_ref().is_some_and(|d| d.save_due()) {
            self.vst_save();
        }
    }

    /// `vst_save` de tous les filtres VST.
    pub(crate) fn vst_save(&mut self) {
        let owner = self.vst_owner;
        let changed = self.doc.as_mut().is_some_and(|d| save_chunks(owner, d));
        if changed {
            self.refresh();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    /// Plug-in VST 2 de la machine de développement, s'il est là.
    pub(crate) fn fabfilter(name: &str) -> Option<String> {
        let p = format!(
            "{}/Steinberg/VstPlugins/FabFilter/{name}.dll",
            std::env::var("ProgramFiles").ok()?.replace('\\', "/")
        );
        std::path::Path::new(&p).is_file().then_some(p)
    }
}
