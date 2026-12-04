use super::*;

#[test]
fn lecture_de_base() {
    let c = Config::parse("[General]\nName=OBS\nCount=0x10\nOn=TRUE\n\n[Video]\nBaseCX=1920\nFPS=59.94\n");
    assert_eq!(c.get_string("General", "Name"), Some("OBS"));
    assert_eq!(c.get_int("General", "Count"), 16);
    assert!(c.get_bool("General", "On"));
    assert_eq!(c.get_uint("Video", "BaseCX"), 1920);
    assert_eq!(c.get_double("Video", "FPS"), 59.94);
    assert_eq!(c.get_string("Video", "Absent"), None);
    assert_eq!(c.num_sections(), 2);
    assert_eq!(c.section_name(1), Some("Video"));
}

#[test]
fn espaces_non_retires_comme_obs() {
    let c = Config::parse("[S]\n  a = b \n");
    assert_eq!(c.get_string("S", "a "), Some(" b "));
    assert_eq!(c.get_string("S", "a"), None);
}

#[test]
fn commentaires_lignes_invalides_et_fin_de_fichier() {
    let c = Config::parse("hors section\n[S]\n# commentaire=1\nsans_egal\nk=v\r\nfin");
    let items: Vec<_> = c.section_items("S").collect();
    assert_eq!(items, vec![("k", "v"), ("fin", "")]);
}

#[test]
fn section_vide_arrete_la_lecture() {
    let c = Config::parse("[A]\nx=1\n[]\n[B]\ny=2\n");
    assert_eq!(c.num_sections(), 1);
}

#[test]
fn echappements_aller_retour() {
    let mut c = Config::parse("[S]\nv=a\\nb\\\\c\\rd\\x\n");
    assert_eq!(c.get_string("S", "v"), Some("a\nb\\c\rd\\x"));
    c.set_string("S", "w", "1\n2\\");
    let text = c.to_ini_string();
    assert_eq!(text, "[S]\nv=a\\nb\\\\c\\rd\\\\x\nw=1\\n2\\\\\n");
    let again = Config::parse(&text);
    assert_eq!(again.get_string("S", "w"), Some("1\n2\\"));
}

#[test]
fn defaut_recopie_en_valeur_utilisateur() {
    let mut c = Config::parse("[S]\nexistant=5\n");
    c.set_default_int("S", "existant", 1);
    c.set_default_double("S", "r", 0.1);
    assert_eq!(c.get_int("S", "existant"), 5);
    assert_eq!(c.get_default_int("S", "existant"), 1);
    assert_eq!(c.get_string("S", "r"), Some("0.1"));
    c.set_double("S", "d", 0.1);
    assert_eq!(c.get_string("S", "d"), Some("0.10000000000000001"));
    c.set_double("S", "e", 2.0);
    assert_eq!(c.get_string("S", "e"), Some("2.0"));
    assert!(c.remove_value("S", "existant"));
    assert_eq!(c.get_int("S", "existant"), 1);
}

#[test]
fn ecriture_sur_disque() {
    let dir = std::env::temp_dir().join(format!("obs-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("basic.ini");
    assert!(matches!(Config::open(&file, OpenType::Existing), Err(ConfigError::FileNotFound(_))));
    let mut c = Config::open(&file, OpenType::Always).unwrap();
    c.set_string("General", "Name", "Profil é");
    c.save_safe("tmp", Some("bak")).unwrap();
    let again = Config::open(&file, OpenType::Existing).unwrap();
    assert_eq!(again.get_string("General", "Name"), Some("Profil é"));
    assert_eq!(&std::fs::read(&file).unwrap()[..3] == b"\xEF\xBB\xBF", cfg!(windows));
    std::fs::remove_dir_all(&dir).unwrap();
}
