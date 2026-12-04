use super::*;
use std::sync::Mutex as StdMutex;

type Log = Arc<StdMutex<Vec<String>>>;

fn log() -> (Log, impl Fn(HotkeyId, &HotkeyInfo, bool) + Send + Sync + 'static) {
    let log = Arc::new(StdMutex::new(Vec::new()));
    let l = log.clone();
    (log, move |id, _: &HotkeyInfo, p| l.lock().unwrap().push(format!("{id}:{p}")))
}

#[test]
fn noms_des_touches() {
    assert_eq!(Key::NONE.name(), "OBS_KEY_NONE");
    assert_eq!(Key::from_name("OBS_KEY_A"), Key::A);
    assert_eq!(Key::from_name("inconnue"), Key::NONE);
    assert_eq!(Key(KEY_COUNT).name(), "");
    assert_eq!(Key::from_name(Key::MOUSE1.name()), Key::MOUSE1);
}

#[test]
fn enregistrement_chargement_sauvegarde() {
    let hk = Hotkeys::default();
    let (_, f) = log();
    let ctx = hk.create_context(
        Data::from_json(r#"{"libobs.mute":[{"control":true,"key":"OBS_KEY_M"},{"key":"OBS_KEY_NONE"}],"autre":[]}"#)
            .unwrap(),
    );
    let id = hk.register(Some(ctx), RegistererType::Source, None, "libobs.mute", "Mute", Arc::new(f));
    let b = hk.bindings();
    assert_eq!(b.len(), 2, "la combinaison vide est gardée comme en C");
    assert_eq!(b[0].key, KeyCombination::new(modifiers::CONTROL, Key::M));
    let saved = hk.save_context_data(ctx);
    assert_eq!(saved.to_json(), r#"{"libobs.mute":[{"control":true,"key":"OBS_KEY_M"},{"key":"OBS_KEY_NONE"}]}"#);
    hk.release_context(ctx);
    assert!(hk.info(id).is_none());
    assert!(hk.bindings().is_empty());
}

#[test]
fn appui_et_paires() {
    let hk = Hotkeys::default();
    let (log, f) = log();
    let id = hk.register_frontend("a", "A", f);
    hk.load_bindings(id, &[KeyCombination::new(0, Key::A), KeyCombination::new(modifiers::SHIFT, Key::A)]);
    hk.inject_event(KeyCombination::new(0, Key::A), true);
    hk.inject_event(KeyCombination::new(modifiers::SHIFT, Key::A), true);
    assert_eq!(hk.pressed_count(id), Some(2));
    hk.query(|_| false);
    assert_eq!(*log.lock().unwrap(), ["0:true", "0:false"]);

    let shown = Arc::new(StdMutex::new(true));
    let (s0, s1) = (shown.clone(), shown.clone());
    let pair = hk.register_pair_frontend(
        ["show", "hide"],
        ["Afficher", "Masquer"],
        [
            Arc::new(move |_, _, p| {
                let mut v = s0.lock().unwrap();
                if p && !*v {
                    *v = true;
                    return true;
                }
                false
            }),
            Arc::new(move |_, _, p| {
                let mut v = s1.lock().unwrap();
                if p && *v {
                    *v = false;
                    return true;
                }
                false
            }),
        ],
    );
    let ids = hk.pair(pair).unwrap().id;
    assert_eq!(hk.info(ids[0]).unwrap().pair_partner_id, ids[1]);
    hk.load_bindings(ids[1], &[KeyCombination::new(0, Key::H)]);
    hk.inject_event(KeyCombination::new(0, Key::H), true);
    assert!(!*shown.lock().unwrap());
    assert!(hk.pair(pair).unwrap().pressed1);
    hk.unregister_pair(pair);
    assert!(hk.pair(pair).is_none() && hk.info(ids[0]).is_none());
}

#[test]
fn signaux() {
    let sh = Arc::new(SignalHandler::new());
    sh.add_all(HOTKEY_SIGNALS);
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let s = seen.clone();
    sh.connect_global(move |name, cd| {
        let info = cd.get_object::<HotkeyInfo>("key").unwrap();
        s.lock().unwrap().push(format!("{name}:{}", info.name));
    });
    let hk = Hotkeys::new(Some(sh));
    let id = hk.register_frontend("x", "X", |_, _, _| {});
    hk.load_bindings(id, &[KeyCombination::new(0, Key::X)]);
    hk.unregister(id);
    assert_eq!(*seen.lock().unwrap(), ["hotkey_register:x", "hotkey_bindings_changed:x", "hotkey_unregister:x"]);
}

#[test]
fn rappel_qui_rappelle_le_moteur() {
    let hk = Arc::new(Hotkeys::default());
    let h = hk.clone();
    let id = hk.register_frontend("r", "R", move |_, _, p| {
        if p {
            h.register_frontend("créé", "", |_, _, _| {});
        }
    });
    hk.load_bindings(id, &[KeyCombination::new(0, Key::R)]);
    hk.inject_event(KeyCombination::new(0, Key::R), true);
    assert_eq!(hk.hotkeys().len(), 2);
}
