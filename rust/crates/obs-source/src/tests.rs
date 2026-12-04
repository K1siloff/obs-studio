use super::*;
use obs_callback::Calldata;
use obs_data::Data;
use obs_scene::SceneCollection;
use std::sync::{Arc, Mutex};

/// Type de test : une couleur unie (vidéo synchrone, version 3).
struct Color {
    updates: Arc<Mutex<Vec<i64>>>,
}

struct ColorImpl {
    width: u32,
    updates: Arc<Mutex<Vec<i64>>>,
}

impl SourceType for Color {
    fn id(&self) -> &str {
        "color_source"
    }
    fn version(&self) -> u32 {
        3
    }
    fn kind(&self) -> SourceKind {
        SourceKind::Input
    }
    fn output_flags(&self) -> u32 {
        flags::VIDEO | flags::CUSTOM_DRAW | flags::SRGB
    }
    fn display_name(&self) -> String {
        "Couleur".into()
    }
    fn defaults(&self, s: &mut Data) {
        s.set_default_int("color", 0xFFD1D1D1);
        s.set_default_int("width", 1920);
        s.set_default_int("height", 1080);
    }
    fn create(&self, s: &Data) -> Option<Box<dyn SourceImpl>> {
        Some(Box::new(ColorImpl { width: s.get_int("width") as u32, updates: self.updates.clone() }))
    }
}

impl SourceImpl for ColorImpl {
    fn update(&mut self, s: &Data) {
        self.width = s.get_int("width") as u32;
        self.updates.lock().unwrap().push(s.get_int("width"));
    }
    fn width(&self) -> u32 {
        self.width
    }
}

/// Filtre audio de test (sans le drapeau vidéo).
struct Gain;

impl SourceType for Gain {
    fn id(&self) -> &str {
        "gain_filter"
    }
    fn kind(&self) -> SourceKind {
        SourceKind::Filter
    }
    fn output_flags(&self) -> u32 {
        flags::AUDIO
    }
    fn display_name(&self) -> String {
        "Gain".into()
    }
    fn create(&self, _: &Data) -> Option<Box<dyn SourceImpl>> {
        Some(Box::new(GainImpl))
    }
}

struct GainImpl;
impl SourceImpl for GainImpl {}

struct Bad(u32, SourceKind);

impl SourceType for Bad {
    fn id(&self) -> &str {
        "bad"
    }
    fn kind(&self) -> SourceKind {
        self.1
    }
    fn output_flags(&self) -> u32 {
        self.0
    }
    fn display_name(&self) -> String {
        "bad".into()
    }
    fn has_size(&self) -> bool {
        false
    }
    fn create(&self, _: &Data) -> Option<Box<dyn SourceImpl>> {
        None
    }
}

fn obs_with_types() -> (Obs, Arc<Mutex<Vec<i64>>>) {
    let obs = Obs::new();
    let updates = Arc::new(Mutex::new(Vec::new()));
    obs.register_source(Color { updates: updates.clone() }).unwrap();
    obs.register_source(Gain).unwrap();
    (obs, updates)
}

#[test]
fn regles_d_enregistrement() {
    let (obs, updates) = obs_with_types();
    assert!(matches!(obs.register_source(Color { updates }), Err(RegisterError::Duplicate(_))));
    let reg = obs.registry();
    assert_eq!(reg.find("color_source_v3").unwrap().id(), "color_source");
    assert!(reg.find("color_source").is_none());
    // Filtre audio seul : rendu asynchrone d'office.
    assert_eq!(reg.find("gain_filter").unwrap().output_flags, flags::AUDIO | flags::ASYNC);
    assert!(reg.find("scene").is_some() && reg.find("group").is_some());
    drop(reg);

    assert!(matches!(
        obs.register_source(Bad(flags::COMPOSITE | flags::AUDIO | flags::VIDEO, SourceKind::Input)),
        Err(RegisterError::CompositeWithAudioOrAsync(_))
    ));
    assert!(matches!(
        obs.register_source(Bad(flags::VIDEO, SourceKind::Input)),
        Err(RegisterError::MissingCallback(_, _))
    ));
    // Asynchrone : la taille n'est pas exigée.
    assert!(obs.register_source(Bad(flags::ASYNC_VIDEO, SourceKind::Input)).is_ok());
}

#[test]
fn creation_reglages_et_signaux() {
    let (obs, updates) = obs_with_types();
    let log = Arc::new(Mutex::new(Vec::<String>::new()));
    let l = log.clone();
    obs.signals().connect("source_create", move |cd| {
        l.lock().unwrap().push(format!("create:{}", source_param(cd, "source").unwrap().name()));
    });
    let l = log.clone();
    obs.signals().connect("source_update", move |_| l.lock().unwrap().push("update".into()));
    let l = log.clone();
    obs.signals().connect("source_rename", move |cd| {
        l.lock().unwrap().push(format!(
            "rename:{}>{}",
            cd.string("prev_name").unwrap(),
            cd.string("new_name").unwrap()
        ));
    });

    let s = obs.create_source("color_source_v3", "Fond", None);
    assert_eq!(s.uuid().len(), 36);
    assert_eq!(s.id(), "color_source");
    assert_eq!(s.width(), 1920);
    assert_eq!(obs.source_by_name("Fond").unwrap(), s);
    assert_eq!(obs.source_by_uuid(s.uuid()).unwrap(), s);

    let mut new = Data::new();
    new.set_int("width", 1280);
    s.update(Some(&new));
    assert_eq!(s.width(), 1280);
    assert_eq!(*updates.lock().unwrap(), [1280]);
    // Les valeurs par défaut ne sont pas écrites dans le fichier.
    assert_eq!(s.settings().to_json(), r#"{"width":1280}"#);

    s.set_name("Arrière-plan");
    s.set_name("Arrière-plan");
    assert_eq!(*log.lock().unwrap(), ["create:Fond", "update", "rename:Fond>Arrière-plan"]);

    // Un abonné de « volume » peut corriger la valeur.
    s.signal_handler().connect("volume", |cd: &mut Calldata| {
        let v = cd.float("volume");
        cd.set_float("volume", v.min(0.5));
    });
    s.set_volume(0.9);
    assert_eq!(s.volume(), 0.5);

    // Source vidéo seule : pas de pistes audio.
    s.set_audio_mixers(0x3);
    assert_eq!(s.audio_mixers(), 0);

    // Type inconnu : gardé sans instance.
    let m = obs.create_source("plugin_absent", "Inconnue", Some(&new));
    assert!(m.is_missing_type() && !m.has_instance());
    assert_eq!(m.settings().get_int("width"), 1280);
    m.remove();
    assert!(obs.source_by_name("Inconnue").is_none());
}

#[test]
fn filtres() {
    let (obs, _) = obs_with_types();
    let s = obs.create_source("color_source_v3", "Fond", None);
    let a = obs.create_private_source("gain_filter", "Gain A", None);
    let b = obs.create_source("gain_filter", "Gain B", None);
    // Les filtres sont toujours privés.
    assert!(b.is_private());
    assert!(obs.source_by_name("Gain B").is_none());

    let events = Arc::new(Mutex::new(Vec::new()));
    let e = events.clone();
    s.signal_handler().connect("filter_add", move |cd| {
        e.lock().unwrap().push(format!("+{}", source_param(cd, "filter").unwrap().name()));
    });
    let e = events.clone();
    s.signal_handler().connect("filter_remove", move |cd| {
        e.lock().unwrap().push(format!("-{}", source_param(cd, "filter").unwrap().name()));
    });

    assert!(s.add_filter(&a));
    assert!(s.add_filter(&b));
    assert!(!s.add_filter(&a));
    assert!(!s.add_filter(&s));
    let other = obs.create_source("color_source_v3", "Autre", None);
    assert!(!s.add_filter(&other));
    assert_eq!(s.filters().iter().map(Source::name).collect::<Vec<_>>(), ["Gain A", "Gain B"]);
    assert!(s.move_filter(&b, 0));
    assert_eq!(s.filters()[0], b);
    assert!(s.remove_filter(&a));
    assert_eq!(*events.lock().unwrap(), ["+Gain A", "+Gain B", "-Gain A"]);

    let saved = obs.save_source(&s);
    let filters = saved.get_array("filters").unwrap();
    assert_eq!(filters.len(), 1);
    assert_eq!(filters.get(0).unwrap().get_string("versioned_id"), "gain_filter");
    assert_eq!(saved.get_string("versioned_id"), "color_source_v3");
    assert_eq!(saved.get_int("prev_ver"), i64::from(obs.api_version()));
}

#[test]
fn collection_aller_retour() {
    let text = r#"{
    "current_scene": "Scène",
    "current_program_scene": "Scène",
    "scene_order": [
        {
            "name": "Scène"
        }
    ],
    "name": "Test",
    "sources": [
        {
            "prev_ver": 553779202,
            "name": "Fond",
            "uuid": "11111111-2222-3333-4444-555555555555",
            "id": "color_source",
            "versioned_id": "color_source_v3",
            "settings": {
                "color": 4278190335
            },
            "mixers": 0,
            "sync": 0,
            "flags": 0,
            "volume": 1.0,
            "balance": 0.5,
            "enabled": true,
            "muted": false,
            "push-to-mute": false,
            "push-to-mute-delay": 0,
            "push-to-talk": false,
            "push-to-talk-delay": 0,
            "hotkeys": {},
            "deinterlace_mode": 0,
            "deinterlace_field_order": 0,
            "monitoring_type": 0,
            "monitoring_enabled": false,
            "private_settings": {},
            "filters": [
                {
                    "prev_ver": 553779202,
                    "name": "Gain",
                    "uuid": "aaaaaaaa-2222-3333-4444-555555555555",
                    "id": "gain_filter",
                    "versioned_id": "gain_filter",
                    "settings": {
                        "db": -3.5
                    },
                    "mixers": 255,
                    "sync": 0,
                    "flags": 0,
                    "volume": 1.0,
                    "balance": 0.5,
                    "enabled": true,
                    "muted": false,
                    "push-to-mute": false,
                    "push-to-mute-delay": 0,
                    "push-to-talk": false,
                    "push-to-talk-delay": 0,
                    "hotkeys": {},
                    "deinterlace_mode": 0,
                    "deinterlace_field_order": 0,
                    "monitoring_type": 0,
                    "monitoring_enabled": false,
                    "private_settings": {}
                }
            ]
        },
        {
            "prev_ver": 553779202,
            "name": "Scène",
            "uuid": "99999999-2222-3333-4444-555555555555",
            "id": "scene",
            "versioned_id": "scene",
            "settings": {
                "id_counter": 1,
                "custom_size": false,
                "items": [
                    {
                        "name": "Fond",
                        "source_uuid": "11111111-2222-3333-4444-555555555555",
                        "visible": true,
                        "locked": false,
                        "rot": 0.0,
                        "scale_ref": {
                            "x": 1920.0,
                            "y": 1080.0
                        },
                        "align": 5,
                        "bounds_type": 0,
                        "bounds_align": 0,
                        "bounds_crop": false,
                        "crop_left": 0,
                        "crop_top": 0,
                        "crop_right": 0,
                        "crop_bottom": 0,
                        "id": 1,
                        "group_item_backup": false,
                        "pos": {
                            "x": 0.0,
                            "y": 0.0
                        },
                        "pos_rel": {
                            "x": -1.7777777910232544,
                            "y": -1.0
                        },
                        "scale": {
                            "x": 1.0,
                            "y": 1.0
                        },
                        "scale_rel": {
                            "x": 1.0,
                            "y": 1.0
                        },
                        "bounds": {
                            "x": 0.0,
                            "y": 0.0
                        },
                        "bounds_rel": {
                            "x": 0.0,
                            "y": 0.0
                        },
                        "scale_filter": "disable",
                        "blend_method": "default",
                        "blend_type": "normal",
                        "show_transition": {
                            "duration": 300
                        },
                        "hide_transition": {
                            "duration": 300
                        },
                        "private_settings": {}
                    }
                ]
            },
            "mixers": 0,
            "sync": 0,
            "flags": 0,
            "volume": 1.0,
            "balance": 0.5,
            "enabled": true,
            "muted": false,
            "push-to-mute": false,
            "push-to-mute-delay": 0,
            "push-to-talk": false,
            "push-to-talk-delay": 0,
            "hotkeys": {
                "libobs.show_scene_item.1": [
                    {
                        "control": true,
                        "key": "OBS_KEY_1"
                    }
                ],
                "libobs.hide_scene_item.1": []
            },
            "deinterlace_mode": 0,
            "deinterlace_field_order": 0,
            "monitoring_type": 0,
            "monitoring_enabled": false,
            "private_settings": {}
        }
    ]
}"#;
    let (_, updates) = obs_with_types();
    let obs = Obs::with_api_version(obs_scene::semantic_version(33, 2, 2));
    obs.register_source(Color { updates }).unwrap();
    obs.register_source(Gain).unwrap();

    let loaded = Arc::new(Mutex::new(0));
    let l = loaded.clone();
    obs.signals().connect("source_load", move |_| *l.lock().unwrap() += 1);

    let mut collection = SceneCollection::from_data(Data::from_json(text).unwrap());
    let sources = obs.load_collection(&collection);
    assert_eq!(sources.len(), 2);
    // Signal global pour les sources publiques seulement (pas le filtre).
    assert_eq!(*loaded.lock().unwrap(), 2);

    let scene = obs.source_by_name("Scène").unwrap();
    let items = scene.with_instance(|i| {
        i.and_then(SourceImpl::as_any)
            .and_then(|a| a.downcast_ref::<scene::SceneSource>())
            .map(|s| s.scene().unwrap().items.len())
    });
    assert_eq!(items, Some(1));
    assert_eq!(obs.source_by_name("Fond").unwrap().filters()[0].settings().get_double("db"), -3.5);

    // Raccourcis des éléments : Ctrl+1 masque puis réaffiche « Fond ».
    use obs_hotkey::{Key, KeyCombination, modifiers};
    let names: Vec<String> = obs.hotkeys().hotkeys().into_iter().map(|h| h.name.to_string()).collect();
    assert_eq!(names, ["libobs.show_scene_item.1", "libobs.hide_scene_item.1"]);
    let visible = || scene::with_scene_item(&scene, 1, |it| it.visible).unwrap();
    obs.hotkeys()
        .load_bindings(obs.hotkeys().hotkeys()[1].id, &[KeyCombination::new(modifiers::CONTROL, Key::DIGIT_2)]);
    obs.hotkeys().inject_event(KeyCombination::new(modifiers::CONTROL, Key::DIGIT_2), true);
    assert!(!visible());
    obs.hotkeys().query(|_| false);
    obs.hotkeys().inject_event(KeyCombination::new(modifiers::CONTROL, Key::DIGIT_1), true);
    assert!(visible());
    obs.hotkeys().query(|_| false);
    // Revient à l'état du fichier pour la comparaison.
    obs.hotkeys().load_bindings(obs.hotkeys().hotkeys()[1].id, &[]);

    obs.save_collection(&mut collection);
    assert_eq!(collection.data.to_json_pretty(), text);

    // Une nouvelle source s'ajoute à la fin ; une source retirée disparaît.
    obs.create_source("color_source_v3", "Nouvelle", None);
    obs.source_by_name("Fond").unwrap().remove();
    obs.save_collection(&mut collection);
    let names: Vec<String> =
        collection.data.get_array("sources").unwrap().iter().map(|d| d.get_string("name").to_owned()).collect();
    assert_eq!(names, ["Scène", "Nouvelle"]);
}

/// Entrée audio de test.
struct Mic;

impl SourceType for Mic {
    fn id(&self) -> &str {
        "mic"
    }
    fn kind(&self) -> SourceKind {
        SourceKind::Input
    }
    fn output_flags(&self) -> u32 {
        flags::AUDIO
    }
    fn display_name(&self) -> String {
        "Micro".into()
    }
    fn create(&self, _: &Data) -> Option<Box<dyn SourceImpl>> {
        Some(Box::new(GainImpl))
    }
}

#[test]
fn raccourcis_audio() {
    use obs_hotkey::{Key, KeyCombination};
    let obs = Obs::new();
    obs.register_source(Mic).unwrap();
    let hk_data = Data::from_json(r#"{"libobs.mute":[{"key":"OBS_KEY_M"}],"libobs.unmute":[{"key":"OBS_KEY_U"}],"libobs.push-to-talk":[{"key":"OBS_KEY_T"}]}"#).unwrap();
    let mut d = Data::new();
    d.set_string("id", "mic");
    d.set_string("versioned_id", "mic");
    d.set_string("name", "Micro");
    d.set_obj("hotkeys", hk_data);
    let mic = obs.load_source(&d);

    let names: Vec<String> = obs.hotkeys().hotkeys().into_iter().map(|h| h.name.to_string()).collect();
    assert_eq!(
        names,
        [
            "libobs.mute",
            "libobs.unmute",
            "libobs.monitor-on",
            "libobs.monitor-off",
            "libobs.push-to-mute",
            "libobs.push-to-talk"
        ]
    );
    let press = |k| {
        obs.hotkeys().inject_event(KeyCombination::new(0, k), true);
        obs.hotkeys().query(|_| false);
    };
    press(Key::M);
    assert!(mic.muted());
    press(Key::U);
    assert!(!mic.muted());
    obs.hotkeys().inject_event(KeyCombination::new(0, Key::T), true);
    assert!(mic.user_push_to_talk_pressed());
    obs.hotkeys().query(|_| false);
    assert!(!mic.user_push_to_talk_pressed());

    // Enregistrement : les raccourcis enregistrés remplacent les données lues.
    let saved = obs.save_source(&mic);
    assert_eq!(
        saved.get_obj("hotkeys").unwrap().to_json(),
        r#"{"libobs.mute":[{"key":"OBS_KEY_M"}],"libobs.unmute":[{"key":"OBS_KEY_U"}],"libobs.monitor-on":[],"libobs.monitor-off":[],"libobs.push-to-mute":[],"libobs.push-to-talk":[{"key":"OBS_KEY_T"}]}"#
    );

    // Les raccourcis disparaissent avec la source.
    mic.remove();
    drop(mic);
    assert!(obs.hotkeys().hotkeys().is_empty());
}
