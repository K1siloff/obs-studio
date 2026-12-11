//! Ajout d'OBS en Rust à egui 0.38 : tout texte de l'interface peut être
//! remplacé par sa traduction juste avant sa mise en page.
//!
//! Le texte tapé dans un champ n'est jamais touché. Pour du texte qui
//! vient de l'utilisateur (nom d'une source, message d'un chat), dessinez
//! dans [`untranslated`].

use std::cell::Cell;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Rend la traduction d'un texte, ou `None` pour le laisser tel quel.
pub type Translator = fn(&str) -> Option<String>;

static ON: AtomicBool = AtomicBool::new(false);
static HOOK: RwLock<Option<Translator>> = RwLock::new(None);

thread_local! {
    static RAW: Cell<u32> = const { Cell::new(0) };
}

/// Pose (ou retire) le traducteur de tout le programme.
pub fn set_translator(f: Option<Translator>) {
    ON.store(f.is_some(), Ordering::Release);
    if let Ok(mut h) = HOOK.write() {
        *h = f;
    }
}

/// Dessine sans traduire.
pub fn untranslated<R>(f: impl FnOnce() -> R) -> R {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            RAW.with(|r| r.set(r.get() - 1));
        }
    }
    RAW.with(|r| r.set(r.get() + 1));
    let _guard = Guard;
    f()
}

/// La traduction d'un texte, s'il en a une.
pub fn translate(text: &str) -> Option<String> {
    if !ON.load(Ordering::Acquire) || text.is_empty() || RAW.with(Cell::get) > 0 {
        return None;
    }
    let f = (*HOOK.read().ok()?)?;
    f(text)
}

/// Le texte traduit, ou lui-même.
pub(crate) fn translated(text: String) -> String {
    translate(&text).unwrap_or(text)
}
