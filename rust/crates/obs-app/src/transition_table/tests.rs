use super::*;

fn data(json: &str) -> Data {
    Data::from_json(json).unwrap()
}

fn info(t: &str, ms: i32) -> Info {
    Info { transition: t.to_owned(), duration: ms }
}

#[test]
fn chargement_et_enregistrement() {
    let modules = data(
        r#"{"transition-table": {"transitions": [
            {"from_scene": "B", "to_scene": "A", "transition": "Fondu", "duration": 700},
            {"canvas": "Vertical", "from_scene": "Any", "to_scene": "V", "transition": "Coupure", "duration": 4294967295},
            {"from_scene": "A", "to_scene": "B", "transition": "Glissement", "duration": 1200}],
          "dialog_width": 400, "dialog_height": 400, "enable_hotkey": [{"key": "OBS_KEY_F1"}]}}"#,
    );
    let (s, migrated) = Stored::load(Some(&modules), &[]);
    assert!(!migrated);
    assert_eq!(s.table[MAIN]["A"]["B"], info("Glissement", 1200));
    // `uint32_t` rangé dans un `int`.
    assert_eq!(s.table["Vertical"][ANY]["V"].duration, -1);
    assert_eq!(s.size, (400, 400));
    assert!(s.enable_hotkey.is_some() && s.disable_hotkey.is_none());
    let out = s.to_data();
    // Triées comme `std::map` ; taille trop petite non écrite.
    let rows: Vec<(String, String, String)> = out
        .get_array("transitions")
        .unwrap()
        .iter()
        .map(|d| (d.get_string("canvas").into(), d.get_string("from_scene").into(), d.get_string("to_scene").into()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Main".into(), "A".into(), "B".into()),
            ("Main".into(), "B".into(), "A".into()),
            ("Vertical".into(), "Any".into(), "V".into())
        ]
    );
    assert!(!out.has_user_value("dialog_width"));
    assert!(out.get_array("enable_hotkey").is_some());
    // Rien dans la collection : table vide.
    let (s, migrated) = Stored::load(None, &[("A".into(), "Fondu".into(), 300)]);
    assert!(s.table.is_empty() && !migrated);
}

#[test]
fn ancien_module_et_transitions_forcees() {
    let modules = data(
        r#"{"obs-transition-matrix": {"matrix": [
            {"scene": "A", "data": [{"to": "B", "transition": "Fondu", "duration": 900}, {"to": "", "transition": "X"}]},
            {"scene": "", "data": [{"to": "C", "transition": "Y"}]}]}}"#,
    );
    let scenes = [("C".to_owned(), "Coupure".to_owned(), 300), ("B".to_owned(), String::new(), 300)];
    let (s, migrated) = Stored::load(Some(&modules), &scenes);
    assert!(migrated);
    assert_eq!(s.table[MAIN]["A"].len(), 1);
    assert_eq!(s.table[MAIN]["A"]["B"], info("Fondu", 900));
    assert_eq!(s.table[MAIN][ANY]["C"], info("Coupure", 300));
    assert!(!s.table[MAIN].contains_key(""));
}

#[test]
fn recherche_dans_la_table() {
    let mut t = Table::new();
    let mut set = |f: &str, to: &str, tr: &str, ms| {
        t.entry(MAIN.into()).or_default().entry(f.into()).or_default().insert(to.into(), info(tr, ms));
    };
    set("A", "B", "AB", 1);
    set("A", ANY, "A*", 2);
    set(ANY, "C", "*C", 3);
    set(ANY, ANY, "**", 4);
    assert_eq!(get_transition(&t, MAIN, "A", "B"), ("AB".into(), 1));
    assert_eq!(get_transition(&t, MAIN, "A", "C"), ("A*".into(), 2), "départ d'abord");
    assert_eq!(get_transition(&t, MAIN, "B", "C"), ("*C".into(), 3));
    assert_eq!(get_transition(&t, MAIN, "B", "A"), ("**".into(), 4));
    assert_eq!(get_transition(&t, "Vertical", "A", "B"), (String::new(), 0));
    let scenes = ["A".to_owned(), "B".into(), "C".into()];
    assert_eq!(
        overrides(&t, MAIN, "A", &scenes).unwrap(),
        [Some(("A*".into(), 2)), Some(("AB".into(), 1)), Some(("A*".into(), 2))]
    );
    // Scène actuelle inconnue : seulement « Any ».
    assert_eq!(
        overrides(&t, MAIN, "", &scenes).unwrap(),
        [Some(("**".into(), 4)), Some(("**".into(), 4)), Some(("*C".into(), 3))]
    );
    assert!(overrides(&t, "Vertical", "A", &scenes).is_none());
    // Renommage : départ et arrivée.
    assert!(rename(&mut t, MAIN, "A", "Z"));
    assert!(t[MAIN].contains_key("Z") && !t[MAIN].contains_key("A"));
    assert!(rename(&mut t, MAIN, "C", "D"));
    assert_eq!(t[MAIN][ANY]["D"], info("*C", 3));
    assert!(!rename(&mut t, "Vertical", "Z", "Y"));
    // Matrice : « Any » puis les scènes triées.
    let (heads, cells) = matrix(&t, MAIN);
    assert_eq!(heads, [ANY, "B", "D", "Z"]);
    assert_eq!(cells[0], ["**", "", "*C", ""]);
    assert_eq!(cells[3], ["A*", "AB", "", ""]);
}

#[test]
fn requetes_du_vendeur_et_export() {
    let mut t = Table::new();
    assert_eq!(vendor_set(&mut t, &data(r#"{"to_scene": "B"}"#)), Err("'from_scene' not set"));
    assert_eq!(vendor_set(&mut t, &data(r#"{"from_scene": "A"}"#)), Err("'to_scene' not set"));
    assert_eq!(vendor_set(&mut t, &data(r#"{"from_scene": "A", "to_scene": "B"}"#)), Err("Canvas not found in table"));
    vendor_set(&mut t, &data(r#"{"from_scene": "A", "to_scene": "B", "transition": "Fondu", "duration": 800}"#))
        .unwrap();
    assert_eq!(t[MAIN]["A"]["B"], info("Fondu", 800));
    assert_eq!(
        vendor_set(&mut t, &data(r#"{"from_scene": "C", "to_scene": "B"}"#)),
        Err("'from_scene' not found in table")
    );
    assert_eq!(
        vendor_set(&mut t, &data(r#"{"from_scene": "A", "to_scene": "C"}"#)),
        Err("'to_scene' not found for this 'from_scene'")
    );
    vendor_set(&mut t, &data(r#"{"from_scene": "A", "to_scene": "Any", "transition": "Coupure"}"#)).unwrap();
    assert_eq!(table_json(&t).len(), 2);
    // Export : lignes cochées, sinon tout le canevas.
    let e = export_json(&t[MAIN], &[("A".into(), "Any".into())]);
    assert_eq!(e.get_array("transitions").unwrap().len(), 1);
    let e = export_json(&t[MAIN], &[]);
    assert_eq!(e.get_array("transitions").unwrap().len(), 2);
    vendor_set(&mut t, &data(r#"{"from_scene": "A", "to_scene": "B"}"#)).unwrap();
    assert_eq!(table_json(&t).len(), 1);
}
