use super::*;

#[test]
fn lecture_utilisateur_puis_defaut_puis_autoselect() {
    let mut d = Data::new();
    d.set_autoselect_int("n", 3);
    assert_eq!(d.get_int("n"), 3);
    d.set_default_int("n", 2);
    assert_eq!(d.get_int("n"), 2);
    d.set_int("n", 1);
    assert_eq!(d.get_int("n"), 1);
    assert_eq!(d.get_default_int("n"), 2);
    assert_eq!(d.get_autoselect_int("n"), 3);
    d.unset_user_value("n");
    assert_eq!(d.get_int("n"), 2);
    assert!(!d.has_user_value("n") && d.has_default_value("n"));
}

#[test]
fn conversions_de_nombres_et_types() {
    let mut d = Data::new();
    d.set_double("x", 2.9);
    assert_eq!(d.get_int("x"), 2);
    d.set_int("y", 7);
    assert_eq!(d.get_double("y"), 7.0);
    assert_eq!(d.number_type("x"), NumberType::Double);
    assert_eq!(d.number_type("y"), NumberType::Int);
    // Mauvais type : valeur nulle, comme en C.
    assert_eq!(d.get_string("x"), "");
    assert!(!d.get_bool("x"));
    assert_eq!(d.get_int("absent"), 0);
}

#[test]
fn defaut_d_un_autre_type_ignore() {
    let mut d = Data::new();
    d.set_string("k", "texte");
    d.set_default_int("k", 5);
    assert!(!d.has_default_value("k"));
    assert_eq!(d.get_string("k"), "texte");
}

#[test]
fn json_ne_contient_que_les_valeurs_utilisateur() {
    let mut d = Data::new();
    d.set_default_int("def", 1);
    d.set_string("nom", "a");
    assert_eq!(d.to_json(), r#"{"nom":"a"}"#);
    assert_eq!(d.to_json_with_defaults(), r#"{"def":1,"nom":"a"}"#);
}

#[test]
fn format_jansson_indente() {
    let d = Data::from_json(r#"{"a":1,"b":1.0,"c":[{"x":0.5},{}],"d":{},"e":null,"f":[],"g":"é\n\u0001"}"#).unwrap();
    let expected = "{\n    \"a\": 1,\n    \"b\": 1.0,\n    \"c\": [\n        {\n            \"x\": 0.5\n        },\n        {}\n    ],\n    \"d\": {},\n    \"e\": null,\n    \"f\": [],\n    \"g\": \"é\\n\\u0001\"\n}";
    assert_eq!(d.to_json_pretty(), expected);
    assert_eq!(d.to_json(), r#"{"a":1,"b":1.0,"c":[{"x":0.5},{}],"d":{},"e":null,"f":[],"g":"é\n\u0001"}"#);
}

#[test]
fn json_refuse_les_doublons_et_filtre_les_tableaux() {
    assert!(Data::from_json(r#"{"a":1,"a":2}"#).is_err());
    let d = Data::from_json(r#"{"t":[1,"x",{"k":true},null]}"#).unwrap();
    assert_eq!(d.get_array("t").unwrap().len(), 1);
    assert!(Data::from_json("[1,2]").unwrap().is_empty());
    assert!(Data::from_json("12").is_err());
    assert!(Data::from_json("{} x").is_err());
}

#[test]
fn null_reste_null() {
    let d = Data::from_json(r#"{"o":null}"#).unwrap();
    assert!(d.has_user_value("o"));
    assert!(d.get_obj("o").is_none());
    assert_eq!(d.to_json(), r#"{"o":null}"#);
}

#[test]
fn nan_disparait_du_json() {
    let mut d = Data::new();
    d.set_double("bad", f64::NAN);
    d.set_double("ok", 2.0);
    assert_eq!(d.to_json(), r#"{"ok":2.0}"#);
}

#[test]
fn apply_copie_en_profondeur_les_valeurs_utilisateur() {
    let mut src = Data::new();
    let mut inner = Data::new();
    inner.set_int("v", 1);
    inner.set_default_int("d", 9);
    src.set_obj("o", inner);
    src.set_default_string("seulement_defaut", "x");
    src.set_string("s", "y");

    let mut dst = Data::new();
    dst.apply(&src);
    assert_eq!(dst.get_string("s"), "y");
    assert!(!dst.contains("seulement_defaut"));
    let o = dst.get_obj("o").unwrap();
    assert_eq!(o.get_int("v"), 1);
    assert!(!o.contains("d"));
}

#[test]
fn get_defaults_recursif() {
    let mut d = Data::new();
    d.set_default_int("a", 4);
    d.set_int("a", 5);
    d.set_default_double("r", 0.25);
    let mut sub = Data::new();
    sub.set_default_bool("b", true);
    d.set_default_obj("o", sub);
    let defs = d.get_defaults();
    assert_eq!(defs.get_int("a"), 4);
    assert_eq!(defs.get_double("r"), 0.25);
    assert!(defs.get_obj("o").unwrap().get_bool("b"));
}

#[test]
fn objets_imbriques_modifiables() {
    let mut d = Data::from_json(r#"{"o":{"n":1}}"#).unwrap();
    d.get_obj_mut("o").unwrap().set_int("n", 2);
    assert_eq!(d.get_obj("o").unwrap().get_int("n"), 2);
}

#[test]
fn vecteurs_et_fps() {
    let mut d = Data::new();
    d.set_vec2("p", Vec2::new(1.5, -2.0));
    assert_eq!(d.get_vec2("p"), Some(Vec2::new(1.5, -2.0)));
    assert_eq!(d.to_json(), r#"{"p":{"x":1.5,"y":-2.0}}"#);

    d.set_frames_per_second("fps", &FpsValue::Fps(FramesPerSecond::new(60000, 1001)));
    assert_eq!(d.get_frames_per_second("fps"), Some(FpsValue::Fps(FramesPerSecond::new(60000, 1001))));
    d.set_frames_per_second("fps", &FpsValue::Option("auto".into()));
    assert_eq!(d.get_frames_per_second("fps"), Some(FpsValue::Option("auto".into())));
    d.set_frames_per_second("zero", &FpsValue::Fps(FramesPerSecond::new(0, 1)));
    assert_eq!(d.get_frames_per_second("zero"), None);
}

#[test]
fn ordre_d_insertion_conserve() {
    let text = r#"{"z":1,"a":2,"m":{"y":true,"b":false}}"#;
    assert_eq!(Data::from_json(text).unwrap().to_json(), text);
}

#[test]
fn reprise_de_la_sauvegarde() {
    let dir = std::env::temp_dir().join(format!("obs-data-safe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("c.json");
    std::fs::write(&file, "{abîmé").unwrap();
    std::fs::write(dir.join("c.json.bak"), r#"{"ok":true}"#).unwrap();
    let d = Data::from_json_file_safe(&file, Some("bak")).unwrap();
    assert!(d.get_bool("ok"));
    assert!(!dir.join("c.json.bak").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Garde-fou de performance : un item reste compact (224 octets avant).
#[test]
fn tailles_memoire() {
    assert!(std::mem::size_of::<Value>() <= 32);
    assert!(std::mem::size_of::<Item>() <= 48);
}
