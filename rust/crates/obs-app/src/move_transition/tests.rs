use super::*;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

/// Valeurs d'`easing.c` calculées à la main.
#[test]
fn accelerations() {
    use ease::*;
    assert!(close(quadratic_in(0.5), 0.25));
    assert!(close(cubic_in_out(0.25), 0.0625));
    assert!(close(cubic_in_out(0.75), 0.9375));
    assert!(close(bounce_out(0.5), 0.71875));
    assert!(close(sine_out(0.5), std::f32::consts::FRAC_1_SQRT_2));
    assert!(close(exponential_in(0.5), 0.03125));
    assert!(close(back_in(0.5), -0.375));
    assert!(close(elastic_out(1.0), 1.0));
    assert!(close(get_eased(0.3, EASE_NONE, EASING_CUBIC), 0.3));
    assert!(close(get_eased(0.3, EASE_IN, 0), 0.3));
    assert!(close(get_eased(0.5, EASE_IN, EASING_QUARTIC), 0.0625));
    assert!(close(get_eased(0.5, EASE_OUT, EASING_QUADRATIC), 0.75));
    let (a, b) = audio_mix(0.25);
    assert!(close(a, 0.9375) && close(b, 0.0625));
}

#[test]
fn matrice_de_la_transition() {
    // Plus petite : à sa taille (maximum seulement), au centre.
    let m = transition_matrix((1920, 1080), (960, 540), SCALE_MAX_ONLY).unwrap();
    assert_eq!((m.a, m.d, m.tx, m.ty), (1.0, 1.0, 480.0, 270.0));
    let m = transition_matrix((1920, 1080), (960, 540), SCALE_ASPECT).unwrap();
    assert_eq!((m.a, m.d, m.tx, m.ty), (2.0, 2.0, 0.0, 0.0));
    let m = transition_matrix((1920, 1080), (100, 50), SCALE_STRETCH).unwrap();
    assert_eq!((m.a, m.d, m.tx, m.ty), (19.2, 21.6, 0.0, 0.0));
    // Plus grande : réduite en gardant les proportions, moitié entière.
    let m = transition_matrix((100, 100), (301, 150), SCALE_MAX_ONLY).unwrap();
    assert!(close(m.a, 100.0 / 301.0));
    assert_eq!((m.tx, m.ty), (0.0, 25.0));
    assert!(transition_matrix((100, 100), (0, 10), SCALE_ASPECT).is_none());
}

#[test]
fn reglages_et_anciens_zooms() {
    let s = Settings::read(&Data::new());
    assert_eq!((s.easing_move, s.easing_function_move), (EASE_IN_OUT, EASING_CUBIC));
    assert_eq!((s.position_in, s.position_out), (POS_EDGE | POS_LEFT, POS_EDGE | POS_RIGHT));
    assert_eq!((s.zoom_in, s.zoom_out, s.switch_percentage, s.nested_scenes), (0.0, 0.0, 50, true));
    let mut d = Data::new();
    d.set_bool("zoom_in", false);
    d.set_bool("zoom_out", true);
    let s = Settings::read(&d);
    // `zoom_in` booléen : faux = pas de zoom (100 %) ; `zoom_out` booléen
    // se lit 0 comme dans le plugin.
    assert_eq!((s.zoom_in, s.zoom_out), (1.0, 0.0));
    d.set_double("zoom_in", 50.0);
    assert_eq!(Settings::read(&d).zoom_in, 0.5);
}

fn collection(filters_b: &str) -> Loaded {
    let json = format!(
        r#"{{"name": "T", "current_scene": "A", "current_program_scene": "A",
        "scene_order": [{{"name": "A"}}, {{"name": "B"}}],
        "sources": [
          {{"name": "A", "id": "scene", "versioned_id": "scene", "uuid": "a",
            "settings": {{"items": [
              {{"name": "Fond", "source_uuid": "fond", "id": 1, "visible": true, "pos": {{"x": 0.0, "y": 0.0}}}},
              {{"name": "Carré", "source_uuid": "carre", "id": 2, "visible": true, "pos": {{"x": 100.0, "y": 700.0}}}}
            ]}}}},
          {{"name": "B", "id": "scene", "versioned_id": "scene", "uuid": "b", "filters": [{filters_b}],
            "settings": {{"items": [
              {{"name": "Logo", "source_uuid": "logo", "id": 1, "visible": true, "pos": {{"x": 10.0, "y": 10.0}}}},
              {{"name": "Carré", "source_uuid": "carre", "id": 2, "visible": true, "pos": {{"x": 300.0, "y": 900.0}}}}
            ]}}}},
          {{"name": "Fond", "id": "color_source", "versioned_id": "color_source_v3", "uuid": "fond",
            "settings": {{"color": 4291940817}}}},
          {{"name": "Carré", "id": "color_source", "versioned_id": "color_source_v3", "uuid": "carre",
            "settings": {{"color": 4278190335, "width": 100, "height": 100}}}},
          {{"name": "Logo", "id": "color_source", "versioned_id": "color_source_v3", "uuid": "logo",
            "settings": {{"color": 4278255360, "width": 50, "height": 50}}}}
        ]}}"#
    );
    let c = obs_scene::SceneCollection::from_data(Data::from_json(&json).unwrap());
    Loaded::from_collection(&c, Canvas::new(1920, 1080))
}

fn views(l: &Loaded) -> (View, View) {
    let cx = Ctx { l, over: None };
    let side = |n: &str| {
        let (s, _) = l.scene(n).unwrap();
        View { source: s.clone(), items: cx.items_of(s), size: (1920, 1080) }
    };
    (side("A"), side("B"))
}

fn plan_of(l: &Loaded) -> Plan {
    let (a, b) = views(l);
    let st = Settings::read(&Data::new());
    plan(&Ctx { l, over: None }, &st, Some(&a), Some(&b), (false, false))
}

fn side_name(it: &Option<It>) -> &str {
    it.as_ref().map_or("", |i| i.source.name.as_str())
}

fn names(p: &Plan) -> Vec<(&str, &str)> {
    p.items.iter().map(|m| (side_name(&m.a), side_name(&m.b))).collect()
}

/// `move_start_init` : Carré apparié par son nom, Fond sort, Logo entre ;
/// ordres de dessin calculés comme le plugin.
#[test]
fn appariement_et_ordres() {
    let l = collection("");
    let p = plan_of(&l);
    assert_eq!(names(&p), [("Fond", ""), ("Carré", "Carré"), ("", "Logo")]);
    assert_eq!(p.order_a, [2, 0, 1]);
    assert_eq!(p.order_b, [2, 0, 1]);
    let [fond, carre, logo] = &p.items[..] else { unreachable!() };
    assert_eq!((carre.easing, carre.easing_function), (EASE_IN_OUT, EASING_CUBIC));
    assert_eq!((fond.position, fond.zoom), (POS_EDGE | POS_RIGHT, 0.0));
    assert_eq!((logo.position, logo.zoom), (POS_EDGE | POS_LEFT, 0.0));
    assert!(carre.transition_name.is_none());
}

/// Filtres de surcharge sur la scène B : Logo s'apparie à Fond
/// (`match_source`), Carré prend un rebond, un délai de départ et sa
/// propre transition.
#[test]
fn filtre_de_surcharge() {
    let f = r#"{"name": "S1", "id": "move_transition_override_filter", "versioned_id": "move_transition_override_filter",
        "uuid": "f1", "enabled": true, "settings": {"source": "Logo", "match_source": "Fond"}},
      {"name": "S2", "id": "move_transition_override_filter", "versioned_id": "move_transition_override_filter",
        "uuid": "f2", "enabled": true, "settings": {"source": "Carré", "easing_function_match": 9,
        "start_delay_match_to": 20, "transition_match": "Fondu"}}"#;
    let l = collection(f);
    let p = plan_of(&l);
    assert_eq!(names(&p), [("Fond", "Logo"), ("Carré", "Carré")]);
    let carre = &p.items[1];
    assert_eq!((carre.easing_function, carre.start_percentage, carre.end_percentage), (EASING_BOUNCE, 20, 100));
    assert_eq!(carre.transition_name.as_deref(), Some("Fondu"));
    // Filtre désactivé : plus d'appariement forcé.
    let l = collection(&f.replacen("\"enabled\": true", "\"enabled\": false", 1));
    assert_eq!(plan_of(&l).items.len(), 3);
}

/// Départ de la transition : « Move sortant » sur A et ses éléments qui
/// sortent, « Move entrant » sur B et ceux qui entrent, « Move apparié »
/// sur Carré, puis le filtre que nomme la surcharge de Carré. Celle de
/// Logo (qui entre seul) ne lance rien : le plugin lit ce réglage dans
/// ceux de A, absents.
#[test]
fn declencheurs_des_filtres_move() {
    use crate::move_filter::Event;
    let f = r#"{"name": "S1", "id": "move_transition_override_filter", "versioned_id": "move_transition_override_filter",
        "uuid": "f1", "enabled": true, "settings": {"source": "Logo", "start_move_match_in": "X"}},
      {"name": "S2", "id": "move_transition_override_filter", "versioned_id": "move_transition_override_filter",
        "uuid": "f2", "enabled": true, "settings": {"source": "Carré", "start_move_match_to": "Glisser"}}"#;
    let l = collection(f);
    let (a, b) = views(&l);
    let p = plan_of(&l);
    let s = |x: &str| x.to_owned();
    assert_eq!(
        filter_events(&p, Some(&a), Some(&b)),
        [
            Event::MoveOut(s("a")),
            Event::MoveIn(s("b")),
            Event::MoveOut(s("fond")),
            Event::MoveMatch(s("carre")),
            Event::Start { scene: Some(s("b")), source: s("carre"), name: s("Glisser") },
            Event::MoveIn(s("logo")),
        ]
    );
}

/// `render2_item` à mi-course : Carré apparié à mi-chemin (matrices de A
/// et de B mêlées), Fond qui sort réduit de moitié vers le bord droit,
/// Logo qui entre du bord gauche.
#[test]
fn geometrie_a_mi_course() {
    let l = collection("");
    let mut p = plan_of(&l);
    let f = frame(&mut p.items[1], 0.5, (1920, 1080), Some((100, 100)), Some((100, 100)), false).unwrap();
    assert_eq!((f.xf.a, f.xf.d, f.xf.tx, f.xf.ty), (1.0, 1.0, 200.0, 800.0));
    assert!(f.texture.is_none());
    let f = frame(&mut p.items[0], 0.5, (1920, 1080), Some((1920, 1080)), None, false).unwrap();
    assert_eq!((f.xf.a, f.xf.d, f.xf.tx, f.xf.ty), (0.5, 0.5, 960.0, 270.0));
    // Zoom de 0 à 1, depuis (0, 540) vers (10, 10).
    let f = frame(&mut p.items[2], 0.5, (1920, 1080), None, Some((50, 50)), false).unwrap();
    assert!(f.use_b);
    assert_eq!((f.xf.a, f.xf.tx, f.xf.ty), (0.5, 5.0, 275.0));
    // Accélération cubique : à 25 %, 6,25 % du chemin.
    let f = frame(&mut p.items[1], 0.25, (1920, 1080), Some((100, 100)), Some((100, 100)), false).unwrap();
    assert!(close(f.xf.tx, 100.0 + 200.0 * 0.0625));
}

/// Rognage : texture intermédiaire de la taille rognée, source décalée.
#[test]
fn rognage_par_texture() {
    let mut l = collection("");
    let b = l.scenes.iter_mut().find(|(s, _)| s.name == "B").unwrap();
    b.1.items[1].crop = Crop { left: 10, top: 0, right: 30, bottom: 0 };
    let mut p = plan_of(&l);
    let f = frame(&mut p.items[1], 0.5, (1920, 1080), Some((100, 100)), Some((100, 100)), false).unwrap();
    // Rognage mêlé : 5 à gauche, 15 à droite.
    assert_eq!(f.texture, Some(((80, 100), (5.0, 0.0))));
}
