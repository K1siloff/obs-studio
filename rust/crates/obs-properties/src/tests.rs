use super::*;
use std::sync::Mutex;

fn names(p: &Properties) -> Vec<&str> {
    p.iter().map(Property::name).collect()
}

#[test]
fn ajout_ordre_et_unicite() {
    let mut p = Properties::new();
    p.add_bool("a", "A").unwrap();
    p.add_int("b", "B", 0, 100, 1).unwrap().int_set_suffix(Some(" px"));
    assert!(p.add_float("a", "doublon", 0.0, 1.0, 0.1).is_none());
    p.add_text("c", "C", TextType::Info).unwrap().text_set_info_type(TextInfoType::Warning);
    assert_eq!(names(&p), ["a", "b", "c"]);
    assert_eq!(p.get("b").unwrap().int().unwrap().suffix.as_deref(), Some(" px"));
    assert!(p.get("c").unwrap().text().unwrap().info_word_wrap);

    // Une liste modifiable doit être de texte.
    assert!(p.add_list("l", "L", ComboType::Editable, ComboFormat::Int).is_none());
    let l = p.add_list("l", "L", ComboType::List, ComboFormat::Int).unwrap();
    assert_eq!(l.list_add_int("un", 1), Some(0));
    assert_eq!(l.list_add_string("faux", "x"), None);
    assert!(l.list_insert(0, Some("zéro"), ListValue::Int(0)));
    assert!(!l.list_insert(9, Some("loin"), ListValue::Int(9)));
    l.list_item_disable(1, true);
    assert_eq!(l.list_item_count(), 2);
    assert!(l.list().unwrap().items[1].disabled);

    p.remove("b");
    assert_eq!(names(&p), ["a", "c", "l"]);
}

#[test]
fn groupes() {
    let mut inner = Properties::new();
    inner.add_bool("x", "X").unwrap();
    let mut p = Properties::new();
    p.add_bool("a", "A").unwrap();
    p.add_group("g", "G", GroupType::Checkable, inner).unwrap();
    assert!(p.get("x").is_some());
    assert!(p.add_bool("x", "doublon").is_none());

    // Contenu en double : refusé.
    let mut dup = Properties::new();
    dup.add_bool("a", "A").unwrap();
    assert!(p.add_group("g2", "G2", GroupType::Normal, dup).is_none());

    // Ajout dans un groupe déjà attaché, vérifié sur tout l'arbre.
    let mut g = p.group_mut("g").unwrap();
    assert!(g.add_bool("a", "doublon").is_none());
    g.add_int("y", "Y", 0, 1, 1).unwrap();
    assert_eq!(names(p.get("g").unwrap().group_content().unwrap()), ["x", "y"]);

    p.remove("y");
    assert!(p.get("y").is_none());
    p.remove("g");
    assert!(p.get("x").is_none());
}

#[test]
fn rappels_du_dernier_au_premier() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let cb = |log: &Arc<Mutex<Vec<String>>>| {
        let log = log.clone();
        move |_: &mut Properties, name: &str, _: &mut Data| {
            log.lock().unwrap().push(name.to_owned());
            true
        }
    };
    let mut inner = Properties::new();
    inner.add_bool("g1", "").unwrap().set_modified_callback(cb(&log));
    inner.add_bool("g2", "").unwrap().set_modified_callback(cb(&log));
    let mut p = Properties::new();
    p.add_bool("a", "").unwrap().set_modified_callback(cb(&log));
    p.add_group("g", "", GroupType::Normal, inner).unwrap().set_modified_callback(cb(&log));
    p.add_bool("b", "").unwrap();
    p.add_bool("c", "").unwrap().set_modified_callback(cb(&log));

    p.apply_settings(&mut Data::new());
    assert_eq!(*log.lock().unwrap(), ["c", "g", "g2", "g1", "a"]);
}

#[test]
fn un_rappel_peut_modifier_la_liste() {
    let mut p = Properties::new();
    p.add_list("mode", "Mode", ComboType::List, ComboFormat::String).unwrap().set_modified_callback(
        |props, _, settings| {
            let custom = settings.get_string("mode") == "custom";
            props.get_mut("width").unwrap().set_visible(custom);
            if !custom {
                props.remove("mode");
            }
            true
        },
    );
    p.add_int("width", "Largeur", 1, 8192, 1).unwrap();
    let mut s = Data::new();
    s.set_string("mode", "custom");
    assert!(p.property_modified("mode", &mut s));
    assert!(p.get("width").unwrap().visible());
    s.set_string("mode", "auto");
    p.apply_settings(&mut s);
    assert!(!p.get("width").unwrap().visible());
    assert!(p.get("mode").is_none());
}

#[test]
fn boutons_et_frequences() {
    let mut p = Properties::new();
    p.add_button("refresh", "Actualiser", |props, _| {
        props.get_mut("fps").unwrap().frame_rate_option_add(Some("match"), Some("Comme la sortie"));
        true
    })
    .unwrap()
    .button_set_type(ButtonType::Url)
    .button_set_url(Some("https://obsproject.com"));
    let fps = p.add_frame_rate("fps", "Images par seconde").unwrap();
    assert_eq!(fps.frame_rate_fps_range_add(FramesPerSecond::new(1, 1), FramesPerSecond::new(60, 1)), Some(0));
    assert!(p.button_clicked("refresh"));
    assert!(!p.button_clicked("fps"));
    let fr = p.get("fps").unwrap().frame_rate().unwrap();
    assert_eq!(fr.options.len(), 1);
    assert_eq!(fr.ranges[0].1, FramesPerSecond::new(60, 1));
    assert_eq!(p.get("refresh").unwrap().button().unwrap().url.as_deref(), Some("https://obsproject.com"));
}
