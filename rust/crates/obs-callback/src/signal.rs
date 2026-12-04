//! Gestionnaire de signaux (`callback/signal.c`).
//!
//! Un objet (source, sortie, scène…) déclare ses signaux avec une chaîne de
//! type prototype C, puis les émet avec une [`Calldata`]. Les abonnés sont
//! appelés dans l'ordre de connexion, puis les abonnés « globaux » qui
//! reçoivent aussi le nom du signal.
//!
//! Différences voulues avec le C :
//! - les signaux sont rangés dans une table de hachage au lieu d'une liste
//!   chaînée parcourue avec `strcmp` ;
//! - l'émission travaille sur une copie de la liste des abonnés (partagée,
//!   sans recopie tant qu'elle ne change pas) : aucun verrou n'est tenu
//!   pendant les rappels, un abonné peut connecter, déconnecter ou émettre
//!   depuis n'importe quel fil sans risque d'interblocage. Un abonné
//!   connecté pendant une émission n'est appelé qu'à la suivante ;
//! - une connexion est identifiée par un [`ConnectionId`] : une fermeture
//!   Rust n'a pas d'identité comparable au couple `(callback, data)` du C,
//!   donc connecter deux fois ajoute deux abonnés.
//!
//! Comme en C, un abonné déconnecté pendant une émission n'est plus appelé,
//! et [`remove_current`] retire l'abonné en cours depuis son propre rappel.

use crate::calldata::Calldata;
use crate::decl::{DeclError, DeclInfo, parse_decl};
use compact_str::CompactString;
use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

type Hasher = foldhash::fast::RandomState;

/// Identifiant d'une connexion, pour la défaire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConnectionId(u64);

struct Slot<F: ?Sized> {
    id: u64,
    removed: AtomicBool,
    callback: Box<F>,
}

type SignalFn = dyn Fn(&mut Calldata) + Send + Sync;
type GlobalFn = dyn Fn(&str, &mut Calldata) + Send + Sync;

/// Liste d'abonnés copiée à l'écriture.
struct Slots<F: ?Sized> {
    list: Mutex<Arc<[Arc<Slot<F>>]>>,
}

impl<F: ?Sized> Slots<F> {
    fn new() -> Self {
        Self { list: Mutex::new(Arc::from([])) }
    }

    fn snapshot(&self) -> Arc<[Arc<Slot<F>>]> {
        self.list.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn push(&self, slot: Arc<Slot<F>>) {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<Arc<Slot<F>>> = list.iter().cloned().collect();
        v.push(slot);
        *list = v.into();
    }

    /// Retire l'abonné `id` (ou tous ceux marqués si `id` vaut `None`).
    fn remove(&self, id: Option<u64>) -> bool {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let keep = |s: &Arc<Slot<F>>| match id {
            Some(id) => s.id != id,
            None => !s.removed.load(Ordering::Relaxed),
        };
        if list.iter().all(keep) {
            return false;
        }
        for s in list.iter().filter(|s| !keep(s)) {
            s.removed.store(true, Ordering::Relaxed);
        }
        *list = list.iter().filter(|s| keep(s)).cloned().collect::<Vec<_>>().into();
        true
    }

    fn len(&self) -> usize {
        self.list.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

thread_local! {
    /// Profondeur d'appel de rappels sur ce fil.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Le rappel en cours a demandé à être retiré.
    static REMOVE: Cell<bool> = const { Cell::new(false) };
}

/// `signal_handler_remove_current` : à appeler depuis un rappel pour se
/// déconnecter. Sans effet hors d'un rappel.
pub fn remove_current() {
    if DEPTH.with(Cell::get) > 0 {
        REMOVE.with(|r| r.set(true));
    }
}

/// Appelle `f` comme rappel ; vrai s'il a demandé son retrait.
#[inline]
fn run_callback(f: impl FnOnce()) -> bool {
    let outer = REMOVE.with(|r| r.replace(false));
    DEPTH.with(|d| d.set(d.get() + 1));
    // Le compteur est rétabli même si le rappel panique.
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            DEPTH.with(|d| d.set(d.get() - 1));
        }
    }
    let guard = Restore;
    f();
    drop(guard);
    REMOVE.with(|r| r.replace(outer))
}

struct SignalInfo {
    decl: DeclInfo,
    slots: Slots<SignalFn>,
}

/// Erreur de `SignalHandler::add`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddError {
    /// Déclaration invalide.
    Invalid(DeclError),
    /// Un signal de ce nom existe déjà.
    Exists(String),
}

impl fmt::Display for AddError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddError::Invalid(e) => write!(f, "déclaration invalide : {e}"),
            AddError::Exists(n) => write!(f, "le signal « {n} » existe déjà"),
        }
    }
}

impl std::error::Error for AddError {}

pub struct SignalHandler {
    signals: RwLock<HashMap<CompactString, Arc<SignalInfo>, Hasher>>,
    globals: Slots<GlobalFn>,
    next_id: AtomicU64,
}

impl Default for SignalHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for SignalHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let signals = self.signals.read().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("SignalHandler").field("signals", &signals.len()).finish_non_exhaustive()
    }
}

impl SignalHandler {
    pub fn new() -> Self {
        Self { signals: RwLock::new(HashMap::default()), globals: Slots::new(), next_id: AtomicU64::new(1) }
    }

    /// `signal_handler_add`
    pub fn add(&self, decl: &str) -> Result<(), AddError> {
        let info = parse_decl(decl).map_err(|e| {
            log::error!("Signal declaration invalid: {decl}");
            AddError::Invalid(e)
        })?;
        let mut signals = self.signals.write().unwrap_or_else(|e| e.into_inner());
        if signals.contains_key(info.name.as_str()) {
            log::warn!("Signal declaration '{}' exists", info.name);
            return Err(AddError::Exists(info.name));
        }
        signals
            .insert(CompactString::from(info.name.as_str()), Arc::new(SignalInfo { decl: info, slots: Slots::new() }));
        Ok(())
    }

    /// `signal_handler_add_array` : vrai si toutes ont été ajoutées.
    pub fn add_all<'a>(&self, decls: impl IntoIterator<Item = &'a str>) -> bool {
        // Comme en C, on essaie toutes les déclarations même après un échec.
        let mut ok = true;
        for d in decls {
            ok &= self.add(d).is_ok();
        }
        ok
    }

    fn find(&self, name: &str) -> Option<Arc<SignalInfo>> {
        self.signals.read().unwrap_or_else(|e| e.into_inner()).get(name).cloned()
    }

    /// Déclaration d'un signal.
    pub fn declaration(&self, name: &str) -> Option<DeclInfo> {
        self.find(name).map(|s| s.decl.clone())
    }

    /// Noms des signaux déclarés, triés.
    pub fn names(&self) -> Vec<String> {
        let signals = self.signals.read().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<String> = signals.keys().map(|k| k.to_string()).collect();
        v.sort_unstable();
        v
    }

    fn id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// `signal_handler_connect` : `None` si le signal n'existe pas.
    pub fn connect(
        &self,
        signal: &str,
        callback: impl Fn(&mut Calldata) + Send + Sync + 'static,
    ) -> Option<ConnectionId> {
        let Some(sig) = self.find(signal) else {
            log::warn!("signal_handler_connect: signal '{signal}' not found");
            return None;
        };
        let id = self.id();
        sig.slots.push(Arc::new(Slot { id, removed: AtomicBool::new(false), callback: Box::new(callback) }));
        Some(ConnectionId(id))
    }

    /// `signal_handler_disconnect` : vrai si la connexion existait.
    pub fn disconnect(&self, signal: &str, id: ConnectionId) -> bool {
        self.find(signal).is_some_and(|s| s.slots.remove(Some(id.0)))
    }

    /// Nombre d'abonnés d'un signal.
    pub fn connection_count(&self, signal: &str) -> usize {
        self.find(signal).map_or(0, |s| s.slots.len())
    }

    /// `signal_handler_connect_global` : reçoit tous les signaux émis.
    pub fn connect_global(&self, callback: impl Fn(&str, &mut Calldata) + Send + Sync + 'static) -> ConnectionId {
        let id = self.id();
        self.globals.push(Arc::new(Slot { id, removed: AtomicBool::new(false), callback: Box::new(callback) }));
        ConnectionId(id)
    }

    /// `signal_handler_disconnect_global`
    pub fn disconnect_global(&self, id: ConnectionId) -> bool {
        self.globals.remove(Some(id.0))
    }

    /// `signal_handler_signal` : appelle les abonnés du signal, puis les
    /// abonnés globaux. Sans effet si le signal n'existe pas.
    pub fn signal(&self, signal: &str, params: &mut Calldata) {
        let list = {
            let signals = self.signals.read().unwrap_or_else(|e| e.into_inner());
            let Some(sig) = signals.get(signal) else { return };
            sig.slots.snapshot()
        };
        let mut removed = false;
        for slot in list.iter() {
            if !slot.removed.load(Ordering::Relaxed) && run_callback(|| (slot.callback)(params)) {
                slot.removed.store(true, Ordering::Relaxed);
                removed = true;
            }
        }
        if removed && let Some(sig) = self.find(signal) {
            sig.slots.remove(None);
        }

        let globals = self.globals.snapshot();
        if globals.is_empty() {
            return;
        }
        let mut removed = false;
        for slot in globals.iter() {
            if !slot.removed.load(Ordering::Relaxed) && run_callback(|| (slot.callback)(signal, params)) {
                slot.removed.store(true, Ordering::Relaxed);
                removed = true;
            }
        }
        if removed {
            self.globals.remove(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn ordre_deconnexion_et_retrait() {
        let h = Arc::new(SignalHandler::new());
        assert!(h.add_all(["void update(ptr source)", "void volume(ptr source, in out float volume)"]));
        assert!(matches!(h.add("void update(ptr source)"), Err(AddError::Exists(_))));
        assert!(matches!(h.add("void (ptr source)"), Err(AddError::Invalid(_))));

        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        let a = h.connect("volume", move |cd| {
            l.lock().unwrap().push(format!("a{}", cd.float("volume")));
            cd.set_float("volume", 0.5);
        });
        let l = log.clone();
        h.connect("volume", move |cd| l.lock().unwrap().push(format!("b{}", cd.float("volume"))));
        let l = log.clone();
        h.connect("volume", move |_| {
            l.lock().unwrap().push("c".into());
            remove_current();
        });
        let l = log.clone();
        let g = h.connect_global(move |name, _| l.lock().unwrap().push(format!("g:{name}")));
        assert!(h.connect("inconnu", |_| {}).is_none());

        let mut cd = Calldata::new();
        cd.set_float("volume", 1.0);
        h.signal("volume", &mut cd);
        assert_eq!(*log.lock().unwrap(), ["a1", "b0.5", "c", "g:volume"]);
        assert_eq!(h.connection_count("volume"), 2);

        log.lock().unwrap().clear();
        assert!(h.disconnect("volume", a.unwrap()));
        assert!(!h.disconnect("volume", a.unwrap()));
        assert!(h.disconnect_global(g));
        h.signal("volume", &mut cd);
        h.signal("inconnu", &mut cd);
        assert_eq!(*log.lock().unwrap(), ["b0.5"]);
    }

    #[test]
    fn deconnexion_pendant_l_emission() {
        let h = Arc::new(SignalHandler::new());
        h.add("void update(ptr source)").unwrap();
        let count = Arc::new(AtomicU64::new(0));
        let second = Arc::new(Mutex::new(None));

        let (h2, s2) = (h.clone(), second.clone());
        h.connect("update", move |_| {
            // Déconnecte l'abonné suivant, et se reconnecte un nouvel abonné
            // (appelé seulement à la prochaine émission).
            if let Some(id) = s2.lock().unwrap().take() {
                h2.disconnect("update", id);
            }
        });
        let c = count.clone();
        *second.lock().unwrap() = h.connect("update", move |_| {
            c.fetch_add(1, Ordering::Relaxed);
        });
        let (h3, c3) = (h.clone(), count.clone());
        h.connect("update", move |_| {
            let c = c3.clone();
            h3.connect("update", move |_| {
                c.fetch_add(100, Ordering::Relaxed);
            });
            remove_current();
        });

        h.signal("update", &mut Calldata::new());
        assert_eq!(count.load(Ordering::Relaxed), 0);
        h.signal("update", &mut Calldata::new());
        assert_eq!(count.load(Ordering::Relaxed), 100);
        assert_eq!(h.connection_count("update"), 2);
    }

    #[test]
    fn emission_depuis_plusieurs_fils() {
        let h = Arc::new(SignalHandler::new());
        h.add("void tick(int n)").unwrap();
        let total = Arc::new(AtomicU64::new(0));
        let t = total.clone();
        h.connect("tick", move |cd| {
            t.fetch_add(cd.int("n") as u64, Ordering::Relaxed);
        });
        std::thread::scope(|s| {
            for _ in 0..4 {
                let h = h.clone();
                s.spawn(move || {
                    let mut cd = Calldata::new();
                    for i in 1..=1000 {
                        cd.set_int("n", i);
                        h.signal("tick", &mut cd);
                    }
                });
            }
        });
        assert_eq!(total.load(Ordering::Relaxed), 4 * 500_500);
    }
}
