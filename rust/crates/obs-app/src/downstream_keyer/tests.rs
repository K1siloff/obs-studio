use super::*;
use std::sync::Mutex;

/// Application vue par le keyer : scènes (nom, uuid), transitions, table,
/// horloge.
struct T {
    scenes: Vec<(String, String)>,
    transitions: Vec<(String, String)>,
    table: Vec<((String, String), (String, i32))>,
    program: String,
    now: Instant,
    stingers: Vec<String>,
}

impl T {
    fn new() -> Self {
        Self {
            scenes: ["A", "B", "C", "Logo", "Bandeau"].iter().map(|n| (n.to_string(), format!("u-{n}"))).collect(),
            transitions: vec![
                ("Coupure".into(), "cut_transition".into()),
                ("Fondu".into(), "fade_transition".into()),
                ("Glissement".into(), "slide_transition".into()),
                ("Stinger".into(), crate::video::STINGER.into()),
            ],
            table: Vec::new(),
            program: "A".into(),
            now: Instant::now(),
            stingers: Vec::new(),
        }
    }
}

impl Env for T {
    fn scene_uuid(&self, _: &str, name: &str) -> Option<String> {
        self.scenes.iter().find(|(n, _)| n == name).map(|(_, u)| u.clone())
    }
    fn source_name(&self, uuid: &str) -> Option<String> {
        self.scenes.iter().find(|(_, u)| u == uuid).map(|(n, _)| n.clone())
    }
    fn transition(&self, name: &str) -> Option<(String, Data)> {
        self.transitions.iter().find(|(n, _)| n == name).map(|(_, id)| (id.clone(), Data::new()))
    }
    fn table(&self, from: &str, to: &str) -> (String, i32) {
        self.table.iter().find(|((f, t), _)| f == from && t == to).map(|(_, v)| v.clone()).unwrap_or_default()
    }
    fn stinger_start(&mut self, key: &str, _: &str, _: &Data) -> u32 {
        self.stingers.push(format!("+{key}"));
        1500
    }
    fn stinger_stop(&mut self, key: &str) {
        self.stingers.push(format!("-{key}"));
    }
    fn current_scene(&self, _: &str) -> Option<String> {
        Some(self.program.clone())
    }
    fn add_scene(&self, _: &str) -> Option<String> {
        Some(self.program.clone())
    }
    fn scene_ctx(&self, _: &str) -> Option<ContextId> {
        None
    }
    fn now(&self) -> Instant {
        self.now
    }
}

fn dsk() -> Dsk {
    Dsk::new(Arc::new(Hotkeys::new(None)), Arc::new(Mutex::new(Vec::new())))
}

fn data(json: &str) -> Data {
    Data::from_json(json).unwrap()
}

fn shown(d: &Dsk, ch: i64) -> Option<String> {
    d.channels.get(&(MAIN.to_owned(), ch)).and_then(|s| s.active().map(str::to_owned))
}

#[test]
fn chargement_et_enregistrement() {
    let mut t = T::new();
    let mut d = dsk();
    // Rien dans la collection : un keyer par défaut sur le canal 7, et
    // rien d'écrit.
    d.load(None, &[], &mut t);
    assert_eq!(d.views.len(), 1);
    assert_eq!((d.views[0].channel, d.views[0].keyers[0].tab.as_str(), d.views[0].keyers[0].channel), (7, "DSK 1", 7));
    assert!(d.take_changes().is_none());
    let m = data(
        r#"{"downstream_keyers_channel": 3, "downstream_keyers": [
            {"name": "Habillage", "transition": "Fondu", "transition_duration": 500,
             "show_transition": "Inconnue", "show_transition_duration": 700,
             "hide_transition": "Glissement", "hide_transition_duration": 900, "hide_after": 4000, "tie": true,
             "scenes": [{"name": "Logo"}, {"name": "Bandeau"}, {"name": "Absente"}], "scene": "Bandeau",
             "exclude_scenes": [{"name": "C"}]},
            {"name": "Second", "scenes": []}],
          "Vertical_downstream_keyers_channel": 0}"#,
    );
    d.load(Some(&m), &["Vertical".into()], &mut t);
    // Canal hors limites : 7 ; canevas : 1.
    assert_eq!(d.views[0].channel, 7);
    assert_eq!((d.views[1].name.as_str(), d.views[1].channel), ("Vertical", 1));
    let k = &d.views[0].keyers[0];
    assert_eq!((k.channel, d.views[0].keyers[1].channel), (7, 8));
    assert_eq!(k.tr[0], Tr { name: "Fondu".into(), ms: 500 });
    // Transition inconnue : aucune.
    assert_eq!(k.tr[1], Tr { name: String::new(), ms: 700 });
    assert_eq!((k.hide_after, k.tie, k.selected, k.current), (4000, true, Some(1), Some(1)));
    assert_eq!(k.scenes.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Logo", "Bandeau", "Absente"]);
    assert!(k.exclude.contains("C"));
    // La scène enregistrée est montrée tout de suite, sans transition.
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Bandeau"));
    assert!(d.channels[&(MAIN.to_owned(), 7)].next.is_none());
    // `Save` : mêmes clés que le module.
    let out = d.to_data();
    assert_eq!(out.get_int("downstream_keyers_channel"), 7);
    assert_eq!(out.get_int("Vertical_downstream_keyers_channel"), 1);
    let k0 = &out.get_array("downstream_keyers").unwrap().iter().next().unwrap().clone();
    assert_eq!(k0.get_string("name"), "Habillage");
    assert_eq!(k0.get_string("show_transition"), "");
    assert_eq!(k0.get_string("scene"), "Bandeau");
    assert_eq!(k0.get_array("scenes").unwrap().len(), 3);
    assert_eq!(k0.get_array("exclude_scenes").unwrap().len(), 1);
    assert!(k0.get_array("null_hotkey").is_some() && k0.get_array("enable_tie_hotkey").is_some());
    // Un changement seulement est écrit.
    assert!(d.take_changes().is_none());
    d.set_tie(0, 0, false);
    assert!(d.take_changes().is_some());
    assert!(d.take_changes().is_none());
}

#[test]
fn choix_de_la_transition() {
    let mut t = T::new();
    let mut d = dsk();
    d.load(None, &[], &mut t);
    for n in ["Logo", "Bandeau"] {
        t.program = n.into();
        d.add_current(0, 0, &mut t);
    }
    // Ajout avant la ligne courante (aucune : au bout).
    assert_eq!(d.views[0].keyers[0].scenes.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Logo", "Bandeau"]);
    // Déjà là, sans tenir compte de la casse.
    t.program = "logo".into();
    t.scenes.push(("logo".into(), "u-logo".into()));
    d.add_current(0, 0, &mut t);
    assert_eq!(d.views[0].keyers[0].scenes.len(), 2);
    // Sans transition : le canal change d'un coup.
    d.click(0, 0, 0, &mut t);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Logo"));
    assert!(d.channels[&(MAIN.to_owned(), 7)].next.is_none());
    let ev = d.events.pop().unwrap();
    assert_eq!((ev.get_string("dsk_name"), ev.get_int("dsk_channel")), ("DSK 1", 7));
    assert_eq!((ev.get_string("new_scene"), ev.get_string("old_scene")), ("Logo", ""));
    // Générale, d'affichage, de masquage.
    d.set_transition(0, 0, Kind::Match, "Fondu", &mut t);
    d.set_transition(0, 0, Kind::Show, "Glissement", &mut t);
    d.set_transition(0, 0, Kind::Hide, "Stinger", &mut t);
    d.set_duration(0, 0, Kind::Match, 800);
    d.click(0, 0, 1, &mut t);
    let s = &d.channels[&(MAIN.to_owned(), 7)];
    let n = s.next.as_ref().unwrap();
    assert_eq!(
        (s.a.as_deref(), n.b.as_deref(), n.id.as_str(), n.ms),
        (Some("u-Logo"), Some("u-Bandeau"), "fade_transition", 800)
    );
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Bandeau"));
    // Fin de la transition.
    t.now += Duration::from_millis(900);
    d.tick(Some("A"), &mut t);
    let s = &d.channels[&(MAIN.to_owned(), 7)];
    assert!(s.next.is_none() && s.a.as_deref() == Some("u-Bandeau"));
    // Masquage : le stinger, sa durée fixe.
    d.null(0, 0, &mut t);
    let n = d.channels[&(MAIN.to_owned(), 7)].next.clone().unwrap();
    assert_eq!((n.id.as_str(), n.ms, n.b.as_deref()), (crate::video::STINGER, 1500, None));
    assert_eq!(t.stingers, [format!("+{}", stinger_key(d.views[0].keyers[0].id, Kind::Hide))]);
    t.now += Duration::from_millis(1600);
    d.tick(Some("A"), &mut t);
    assert_eq!(t.stingers.len(), 2);
    assert!(shown(&d, 7).is_none());
    // Le canal tient toujours la transition.
    assert!(d.channels[&(MAIN.to_owned(), 7)].occupied());
    // Affichage depuis rien : celle d'affichage.
    d.click(0, 0, 0, &mut t);
    assert_eq!(d.channels[&(MAIN.to_owned(), 7)].next.as_ref().unwrap().id, "slide_transition");
    t.now += Duration::from_millis(400);
    d.tick(Some("A"), &mut t);
    // Transition Table d'abord entre deux scènes.
    t.table.push((("Logo".into(), "Bandeau".into()), ("Coupure".into(), 0)));
    d.click(0, 0, 1, &mut t);
    let s = &d.channels[&(MAIN.to_owned(), 7)];
    assert!(s.next.is_none() && s.a.as_deref() == Some("u-Bandeau"), "coupure de la table");
    // Transition retirée : le canal montre la scène courante.
    d.set_transition(0, 0, Kind::Match, "", &mut t);
    assert!(!d.channels[&(MAIN.to_owned(), 7)].held);
}

#[test]
fn lien_exclusion_et_masquage() {
    let mut t = T::new();
    let mut d = dsk();
    let m = data(
        r#"{"downstream_keyers": [{"name": "K", "scenes": [{"name": "Logo"}, {"name": "Bandeau"}],
            "scene": "", "tie": true, "exclude_scenes": [{"name": "C"}], "hide_after": 2000}]}"#,
    );
    d.load(Some(&m), &[], &mut t);
    d.tick(Some("A"), &mut t);
    // Lié : choisir ne montre rien avant le changement de scène… sauf si le
    // canal est vide au changement de scène.
    d.click(0, 0, 0, &mut t);
    assert!(shown(&d, 7).is_none());
    t.program = "B".into();
    d.tick(Some("B"), &mut t);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Logo"));
    d.click(0, 0, 1, &mut t);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Logo"));
    // Scène exclue : canal vidé, choix gardé.
    t.program = "C".into();
    d.tick(Some("C"), &mut t);
    assert!(shown(&d, 7).is_none());
    assert_eq!(d.views[0].keyers[0].selected, Some(1));
    // Retour : le canal vide reprend le choix.
    t.program = "A".into();
    d.tick(Some("A"), &mut t);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Bandeau"));
    // Masquer après 2 s : choix retiré (lié : le canal attend la scène
    // suivante).
    t.now += Duration::from_millis(2100);
    d.tick(Some("A"), &mut t);
    assert_eq!(d.views[0].keyers[0].selected, None);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Bandeau"));
    t.program = "B".into();
    d.tick(Some("B"), &mut t);
    assert!(shown(&d, 7).is_none());
    // Raccourcis : afficher, lien, masquer.
    let id = d.views[0].keyers[0].id;
    let key = d.views[0].keyers[0].scenes[0].key;
    d.hotkey(id, Op::Tie(false), &mut t);
    d.hotkey(id, Op::Show(key), &mut t);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Logo"));
    d.hotkey(id, Op::Hide(key), &mut t);
    assert!(shown(&d, 7).is_none());
    // Exclusion ajoutée sur la scène au programme : appliquée tout de suite.
    d.hotkey(id, Op::Show(key), &mut t);
    d.set_excluded(0, 0, "B", true, &mut t);
    assert!(shown(&d, 7).is_none());
    d.set_excluded(0, 0, "B", false, &mut t);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Logo"));
    // Scène renommée puis supprimée.
    t.scenes[3].0 = "Logo 2".into();
    d.tick(Some("B"), &mut t);
    assert_eq!(d.views[0].keyers[0].scenes[0].name, "Logo 2");
    t.scenes.remove(3);
    d.tick(Some("B"), &mut t);
    assert_eq!(d.views[0].keyers[0].scenes.len(), 1);
    assert!(shown(&d, 7).is_none());
}

#[test]
fn onglets_et_lignes() {
    let mut t = T::new();
    let mut d = dsk();
    d.load(None, &[], &mut t);
    d.add_keyer(0, "Second");
    assert_eq!((d.views[0].keyers[1].channel, d.views[0].tab), (8, 1));
    for n in ["Logo", "Bandeau", "C"] {
        t.program = n.into();
        d.add_current(0, 1, &mut t);
    }
    d.click(0, 1, 0, &mut t);
    assert_eq!(shown(&d, 8).as_deref(), Some("u-Logo"));
    // Monter / descendre : la ligne courante, choisie sans être appliquée.
    d.move_scene(0, 1, 1);
    let k = &d.views[0].keyers[1];
    assert_eq!((k.scenes[1].name.as_str(), k.current, k.selected), ("Logo", Some(1), Some(1)));
    d.move_scene(0, 1, -5);
    assert_eq!(d.views[0].keyers[1].current, Some(1));
    // Onglets échangés : canaux et contenus suivent.
    d.move_keyer(0, 1, 0);
    assert_eq!(d.views[0].keyers[0].object, "Second");
    assert_eq!(d.views[0].keyers[0].channel, 7);
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Logo"));
    assert!(shown(&d, 8).is_none());
    // Supprimer : canal vidé ; le dernier retiré laisse un keyer par défaut.
    d.remove_keyer(0, 0, &mut t);
    assert!(!d.channels.contains_key(&(MAIN.to_owned(), 7)));
    d.remove_keyer(0, 0, &mut t);
    assert_eq!(d.views[0].keyers.len(), 1);
    assert_eq!(d.views[0].keyers[0].tab, "DSK 1");
    // Ligne courante supprimée.
    t.program = "Logo".into();
    d.add_current(0, 0, &mut t);
    d.click(0, 0, 0, &mut t);
    d.remove_current(0, 0, &mut t);
    assert!(d.views[0].keyers[0].scenes.is_empty());
    assert!(shown(&d, 7).is_none());
}

#[test]
fn requetes_du_vendeur() {
    let mut t = T::new();
    let mut d = dsk();
    d.load(None, &["Vertical".into()], &mut t);
    let call = |d: &mut Dsk, t: &mut T, kind: &str, json: &str| d.vendor(kind, &data(json), t).unwrap();
    assert!(d.vendor("inconnue", &Data::new(), &mut t).is_none());
    let r = call(&mut d, &mut t, "dsk_get_scene", r#"{"view_name": "Autre", "dsk_name": "DSK 1"}"#);
    assert_eq!(r.get_string("error"), "'view_name' not found");
    let r = call(&mut d, &mut t, "dsk_add_scene", r#"{"dsk_name": "DSK 1"}"#);
    assert_eq!(r.get_string("error"), "'scene' not set");
    let r = call(&mut d, &mut t, "dsk_add_scene", r#"{"scene": "Logo"}"#);
    assert_eq!(r.get_string("error"), "'dsk_name' not set");
    let r = call(&mut d, &mut t, "dsk_add_scene", r#"{"dsk_name": "DSK 1", "scene": "Logo"}"#);
    assert!(r.get_bool("success"));
    let r = call(&mut d, &mut t, "dsk_add_scene", r#"{"dsk_name": "DSK 1", "scene": "Inconnue"}"#);
    assert!(!r.get_bool("success"));
    call(&mut d, &mut t, "dsk_add_scene", r#"{"dsk_name": "DSK 1", "scene": "Bandeau", "insertBeforeRow": 0}"#);
    assert_eq!(d.views[0].keyers[0].scenes[0].name, "Bandeau");
    let r = call(&mut d, &mut t, "dsk_select_scene", r#"{"dsk_name": "DSK 1", "scene": "Logo"}"#);
    assert!(r.get_bool("success"));
    assert_eq!(shown(&d, 7).as_deref(), Some("u-Logo"));
    let r = call(&mut d, &mut t, "dsk_get_scene", r#"{"dsk_name": "DSK 1"}"#);
    assert_eq!(r.get_string("scene"), "Logo");
    let r = call(&mut d, &mut t, "dsk_set_tie", r#"{"dsk_name": "DSK 1"}"#);
    assert_eq!(r.get_string("error"), "'tie' not set");
    call(&mut d, &mut t, "dsk_set_tie", r#"{"dsk_name": "DSK 1", "tie": true}"#);
    assert!(d.views[0].keyers[0].tie);
    call(
        &mut d,
        &mut t,
        "dsk_set_transition",
        r#"{"dsk_name": "DSK 1", "transition": "Fondu", "transition_type": "Hide", "transition_duration": 650}"#,
    );
    assert_eq!(d.views[0].keyers[0].tr[Kind::Hide as usize], Tr { name: "Fondu".into(), ms: 650 });
    let r = call(&mut d, &mut t, "add_downstream_keyer", r#"{"dsk_name": "DSK 1"}"#);
    assert_eq!(r.get_string("error"), "'dsk_name' exists");
    call(&mut d, &mut t, "add_downstream_keyer", r#"{"dsk_name": "Bas"}"#);
    let r = call(&mut d, &mut t, "get_downstream_keyer", r#"{"dsk_name": "Bas"}"#);
    assert!(r.get_bool("success") && r.get_string("name") == "Bas");
    let r = call(&mut d, &mut t, "get_downstream_keyers", "{}");
    assert_eq!(r.get_array("downstream_keyers").unwrap().len(), 2);
    let r = call(&mut d, &mut t, "get_downstream_keyers", r#"{"view_name": "Vertical"}"#);
    assert_eq!(r.get_int("Vertical_downstream_keyers_channel"), 1);
    let r = call(&mut d, &mut t, "remove_downstream_keyer", r#"{"dsk_name": "Nul"}"#);
    assert!(!r.has_user_value("success"));
    call(&mut d, &mut t, "remove_downstream_keyer", r#"{"dsk_name": "Bas"}"#);
    assert_eq!(d.views[0].keyers.len(), 1);
    call(&mut d, &mut t, "dsk_add_exclude_scene", r#"{"dsk_name": "DSK 1", "scene": "C"}"#);
    assert!(d.views[0].keyers[0].exclude.contains("C"));
    call(&mut d, &mut t, "dsk_remove_scene", r#"{"dsk_name": "DSK 1", "scene": "Logo"}"#);
    assert_eq!(d.views[0].keyers[0].scenes.len(), 1);
}

#[test]
fn proprietes_de_la_source_de_sortie() {
    let labels = channel_labels(MAIN, |i| (i == 7).then(|| "Logo".to_owned()));
    assert_eq!(labels[0], "Programme");
    assert_eq!(labels[3], "Mic/Aux");
    assert_eq!(labels[7], "7 - Logo");
    assert_eq!(labels.len(), 64);
    let v = channel_labels("Vertical", |_| None);
    assert_eq!((v[0].as_str(), v[1].as_str()), ("Programme", "1"));
    // Une seule vue : pas de liste « Vue ».
    let p = output_properties(&[(MAIN.into(), labels.clone())]);
    assert!(p.get("view").is_none() && p.get("channel").is_some() && p.get("color").is_some());
    // Plusieurs : la liste des canaux suit la vue choisie.
    let mut p = output_properties(&[(MAIN.into(), labels), ("Vertical".into(), v)]);
    let mut s = data(r#"{"view": "Vertical"}"#);
    p.apply_settings(&mut s);
    let names: Vec<String> = p
        .get("channel")
        .unwrap()
        .list()
        .unwrap()
        .items
        .iter()
        .take(2)
        .map(|i| i.name.as_deref().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(names, ["Programme", "1"]);
}
