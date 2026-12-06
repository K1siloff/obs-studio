use super::*;
use obs_properties::PropertyKind;
use obs_scene::Canvas;

/// Collection : scènes A et B (canevas principal), V (canevas
/// « Vertical »), une image, une couleur, un média, deux clones.
fn collection() -> Loaded {
    let json = r#"{"name": "T", "current_scene": "A", "current_program_scene": "A",
        "scene_order": [{"name": "A"}, {"name": "B"}],
        "canvases": [{"name": "Vertical", "uuid": "cv", "flags": 0, "obs_rs_cx": 1080, "obs_rs_cy": 1920,
            "obs_rs_current_scene": "V"}],
        "sources": [
          {"name": "A", "id": "scene", "versioned_id": "scene", "uuid": "a",
            "settings": {"items": [{"name": "Clone", "source_uuid": "k1", "id": 1, "visible": true}]}},
          {"name": "B", "id": "scene", "versioned_id": "scene", "uuid": "b", "settings": {"items": []}},
          {"name": "V", "id": "scene", "versioned_id": "scene", "uuid": "v", "canvas_uuid": "cv",
            "settings": {"items": []}},
          {"name": "Image", "id": "image_source", "versioned_id": "image_source", "uuid": "img", "settings": {}},
          {"name": "Couleur", "id": "color_source", "versioned_id": "color_source_v3", "uuid": "col",
            "settings": {"width": 100, "height": 80}},
          {"name": "Média", "id": "ffmpeg_source", "versioned_id": "ffmpeg_source", "uuid": "med", "settings": {}},
          {"name": "Clone", "id": "source-clone", "versioned_id": "source-clone", "uuid": "k1",
            "settings": {"clone": "Image"}},
          {"name": "Autre clone", "id": "source-clone", "versioned_id": "source-clone", "uuid": "k2",
            "settings": {"clone": "Image"}}
        ]}"#;
    let c = obs_scene::SceneCollection::from_data(Data::from_json(json).unwrap());
    Loaded::from_collection(&c, Canvas::new(1920, 1080))
}

fn settings(json: &str) -> Data {
    Data::from_json(json).unwrap()
}

#[test]
fn cible_par_nom_canevas_et_sans_filtres() {
    let l = collection();
    let n = Names::of(&l);
    let mut st = CloneState::create();
    st.update(&n, "k1", &settings(r#"{"clone": "Image", "no_filters": true}"#));
    assert_eq!(st.target.as_deref(), Some("img"));
    // Une image n'est ni asynchrone ni à dessin propre : « Sans filtres » joue.
    assert!(st.no_filter);
    // Un nom introuvable garde la cible (`source_clone_update`).
    st.update(&n, "k1", &settings(r#"{"clone": "Inconnue", "no_filters": true}"#));
    assert_eq!(st.target.as_deref(), Some("img"));
    assert!(!st.no_filter, "sans source trouvée, le module suppose une source asynchrone");
    // Couleur (dessin propre) et média (asynchrone) : toujours filtrés.
    for name in ["Couleur", "Média"] {
        st.update(&n, "k1", &settings(&format!(r#"{{"clone": "{name}", "no_filters": true}}"#)));
        assert!(!st.no_filter, "{name}");
    }
    // Jamais lui-même.
    st.update(&n, "k1", &settings(r#"{"clone": "Clone"}"#));
    assert_eq!(st.target.as_deref(), Some("med"));
    // Scène d'un autre canevas : cherchée dans ce canevas, et seulement là
    // (`obs_get_source_by_name` ne voit que le canevas principal).
    st.update(&n, "k1", &settings(r#"{"clone": "V"}"#));
    assert_eq!(st.target.as_deref(), Some("med"));
    st.update(&n, "k1", &settings(r#"{"clone": "V", "canvas": "Vertical"}"#));
    assert_eq!(st.target.as_deref(), Some("v"));
    st.update(&n, "k1", &settings(r#"{"clone": "B", "canvas": "Vertical"}"#));
    assert_eq!(st.target.as_deref(), Some("b"), "repli sur toutes les sources");
    assert!(!st.stale(&settings(r#"{"clone": "B", "canvas": "Vertical"}"#)));
    assert!(st.stale(&settings(r#"{"clone": "A"}"#)));
}

#[test]
fn scene_actuelle_precedente_et_tampon() {
    let l = collection();
    let n = Names::of(&l);
    let sizes = |u: &str, base: bool| match (u, base) {
        ("a" | "b", _) => Some((1920, 1080)),
        ("col", false) => Some((200, 80)),
        ("col", true) => Some((100, 80)),
        _ => None,
    };
    // Scène actuelle : suit le programme.
    let mut st = CloneState::create();
    st.update(&n, "k1", &settings(r#"{"clone_type": 1}"#));
    st.tick(st.current_scene(&l, "A"), sizes);
    assert_eq!(st.target.as_deref(), Some("a"));
    st.tick(st.current_scene(&l, "B"), sizes);
    assert_eq!(st.target.as_deref(), Some("b"));
    // Canevas « Vertical » : sa scène en sortie.
    st.update(&n, "k1", &settings(r#"{"clone_type": 1, "canvas": "Vertical"}"#));
    st.tick(st.current_scene(&l, "B"), sizes);
    assert_eq!(st.target.as_deref(), Some("v"));
    // Scène précédente : rien d'abord, puis celle quittée.
    let mut st = CloneState::create();
    st.update(&n, "k1", &settings(r#"{"clone_type": 2}"#));
    st.tick(st.current_scene(&l, "A"), sizes);
    assert_eq!(st.target, None);
    st.tick(st.current_scene(&l, "A"), sizes);
    assert_eq!(st.target, None);
    st.tick(st.current_scene(&l, "B"), sizes);
    assert_eq!(st.target.as_deref(), Some("a"));
    st.tick(st.current_scene(&l, "A"), sizes);
    assert_eq!(st.target.as_deref(), Some("b"));
    // Tampon « Moitié » : taille de la cible filtrée divisée par 2 ;
    // « Sans filtres » : taille de base.
    let mut st = CloneState::create();
    st.update(&n, "k1", &settings(r#"{"clone": "Couleur", "buffer_frame": 2}"#));
    assert!(st.tick(None, sizes), "taille changée : tampon à refaire");
    assert_eq!((st.cx, st.cy, st.source_cx, st.source_cy), (100, 40, 200, 80));
    assert!(!st.tick(None, sizes));
    st.update(&n, "k1", &settings(r#"{"clone": "Image", "buffer_frame": 3, "no_filters": true}"#));
    // Taille inconnue : `buffer_frame` divisé par lui-même.
    assert!(st.tick(None, sizes));
    assert_eq!((st.cx, st.cy), (1, 1));
    st.update(&n, "k1", &settings(r#"{"clone": "Couleur", "buffer_frame": 1}"#));
    st.tick(None, sizes);
    assert_eq!((st.cx, st.cy), (200, 80));
    assert!(!st.processed);
}

fn list(p: &Properties, key: &str) -> Vec<String> {
    match p.get(key).unwrap().kind() {
        PropertyKind::List(d) => d
            .items
            .iter()
            .map(|i| match &i.value {
                ListValue::String(Some(s)) => s.to_string(),
                ListValue::Int(v) => v.to_string(),
                _ => String::new(),
            })
            .collect(),
        _ => panic!("{key} n'est pas une liste"),
    }
}

#[test]
fn proprietes_listes_et_memes_clones() {
    let l = collection();
    let mut p = properties(&l, "k1");
    assert_eq!(list(&p, "clone_type"), ["0", "1", "2"]);
    assert_eq!(list(&p, "canvas"), ["", "Main", "Vertical"]);
    assert_eq!(list(&p, "buffer_frame"), ["0", "1", "2", "3", "4"]);
    // Avant les rappels : entrées, scènes de chaque canevas, triées, avec
    // l'entrée vide en tête.
    assert_eq!(list(&p, "clone"), ["", "A", "Autre clone", "B", "Clone", "Couleur", "Image", "Média", "V"]);
    assert!(!p.get("same_clones").unwrap().visible());
    let mut s = settings(r#"{"clone": "Image"}"#);
    defaults(&mut s);
    p.apply_settings(&mut s);
    // `source_clone_canvas_changed` refait la liste sans l'entrée vide ni
    // les scènes des autres canevas.
    assert_eq!(list(&p, "clone"), ["A", "Autre clone", "B", "Clone", "Couleur", "Image", "Média"]);
    assert!(p.get("no_filters").unwrap().visible(), "image : « Sans filtres » proposé");
    assert!(p.get("same_clones").unwrap().visible());
    assert_eq!(s.get_string("same_clones"), "Autre clone");
    // Couleur : plus de « Sans filtres », plus d'autre clone.
    s.set_string("clone", "Couleur");
    p.property_modified("clone", &mut s);
    assert!(!p.get("no_filters").unwrap().visible());
    assert!(!p.get("same_clones").unwrap().visible());
    assert!(!s.has_user_value("same_clones"));
    // Scène actuelle : la liste des sources est cachée ; les clones du
    // même type sont comptés.
    s.set_int("clone_type", CLONE_CURRENT_SCENE);
    p.property_modified("clone_type", &mut s);
    assert!(!p.get("clone").unwrap().visible());
    assert!(!p.get("same_clones").unwrap().visible());
    // Canevas « Vertical » : ses scènes à la place de celles du principal.
    s.set_string("canvas", "Vertical");
    p.property_modified("canvas", &mut s);
    assert_eq!(list(&p, "clone"), ["Autre clone", "Clone", "Couleur", "Image", "Média", "V"]);
}

#[test]
fn renommage_et_son() {
    let mut s = settings(r#"{"clone": "Image"}"#);
    rename_in_settings(&mut s, "Image", "Photo");
    assert_eq!(s.get_string("clone"), "Photo");
    let mut s = settings(r#"{"clone": "Image", "clone_type": 1}"#);
    rename_in_settings(&mut s, "Image", "Photo");
    assert_eq!(s.get_string("clone"), "Image");
    let l = collection();
    assert!(audio_active(&l, Some("med")));
    assert!(!audio_active(&l, Some("img")));
    assert!(!audio_active(&l, Some("a")));
    assert!(!audio_active(&l, None));
}
