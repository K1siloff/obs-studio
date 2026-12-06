use super::*;
use obs_scene::item::ItemKind;

const SCENE: &str = "00000000-0000-4000-8000-00000000005c";
const IMG: &str = "00000000-0000-4000-8000-0000000001a6";
const F1: &str = "00000000-0000-4000-8000-0000000000f1";
const F2: &str = "00000000-0000-4000-8000-0000000000f2";

/// Une scène « S » avec l'élément 1 (« Img », un média) à (100, 100),
/// l'élément 2 (« Autre ») et ses filtres.
struct Fake {
    canvas: Canvas,
    scene: Source,
    items: Vec<(SceneItem, Source)>,
    td: u64,
    state: MediaState,
    duration: i64,
    media: Vec<MediaCmd>,
}

fn source(json: &str) -> Source {
    Source::from_data(&Data::from_json(json).unwrap())
}

impl Fake {
    fn new() -> Self {
        let canvas = Canvas::new(1920, 1080);
        let item = |json: &str| SceneItem::from_data(&Data::from_json(json).unwrap(), canvas, ItemKind::default());
        Self {
            canvas,
            scene: source(&format!(r#"{{"name": "S", "uuid": "{SCENE}", "id": "scene", "versioned_id": "scene"}}"#)),
            items: vec![
                (
                    item(&format!(
                        r#"{{"id": 1, "name": "Img", "source_uuid": "{IMG}", "visible": true,
                        "pos": {{"x": 100.0, "y": 100.0}}, "scale": {{"x": 1.0, "y": 1.0}}}}"#
                    )),
                    source(&format!(
                        r#"{{"name": "Img", "uuid": "{IMG}", "id": "ffmpeg_source",
                        "versioned_id": "ffmpeg_source", "volume": 1.0}}"#
                    )),
                ),
                (
                    item(r#"{"id": 2, "name": "Autre", "source_uuid": "autre", "visible": true}"#),
                    source(r#"{"name": "Autre", "uuid": "autre", "id": "color_source_v3"}"#),
                ),
            ],
            td: 300,
            state: MediaState::Stopped,
            duration: 10_000,
            media: Vec::new(),
        }
    }

    fn add_filter(&mut self, uuid: &str, name: &str, enabled: bool, settings: &str) {
        self.scene.filters.push(source(&format!(
            r#"{{"name": "{name}", "uuid": "{uuid}", "id": "{SOURCE_ID}", "versioned_id": "{SOURCE_ID}",
            "enabled": {enabled}, "settings": {settings}}}"#
        )));
    }

    fn list(&self) -> Vec<(String, Source)> {
        self.scene.filters.iter().map(|f| (SCENE.to_owned(), f.clone())).collect()
    }

    fn pos(&self) -> Vec2 {
        let it = &self.items.iter().find(|(it, _)| it.id == 1).unwrap().0;
        it.absolute_pos(self.canvas)
    }

    fn img(&self) -> &Source {
        &self.items.iter().find(|(it, _)| it.id == 1).unwrap().1
    }

    fn enabled(&self, f: &str) -> bool {
        self.scene.filters.iter().any(|x| x.uuid == f && x.enabled)
    }

    fn settings(&self, f: &str) -> Data {
        self.scene.filters.iter().find(|x| x.uuid == f).unwrap().settings.clone()
    }
}

impl World for Fake {
    fn transition_duration(&self) -> u64 {
        self.td
    }
    fn filter_enabled(&self, _: &str, filter: &str) -> bool {
        self.enabled(filter)
    }
    fn set_filter_enabled(&mut self, _: &str, filter: &str, on: bool) {
        for f in self.scene.filters.iter_mut().filter(|f| f.uuid == filter) {
            f.enabled = on;
        }
    }
    fn set_filter_settings(&mut self, _: &str, filter: &str, settings: &Data) {
        for f in self.scene.filters.iter_mut().filter(|f| f.uuid == filter) {
            f.settings = settings.clone();
        }
    }
    fn filters(&self, source: &str) -> Vec<(String, String, String)> {
        if source != SCENE {
            return Vec::new();
        }
        self.scene.filters.iter().map(|f| (f.uuid.clone(), f.name.clone(), f.id.clone())).collect()
    }
    fn scene(&self, scene: &str) -> Option<(Canvas, Vec<(SceneItem, Source)>)> {
        (scene == SCENE).then(|| (self.canvas, self.items.clone()))
    }
    fn edit_item(&mut self, _: &str, id: i64, f: &mut dyn FnMut(&mut SceneItem)) {
        for (it, _) in self.items.iter_mut().filter(|(it, _)| it.id == id) {
            f(it);
        }
    }
    fn set_visible(&mut self, scene: &str, id: i64, visible: bool) {
        self.edit_item(scene, id, &mut |it| it.visible = visible);
    }
    fn set_order(&mut self, _: &str, id: i64, order: Order) {
        let i = self.items.iter().position(|(it, _)| it.id == id).unwrap();
        let x = self.items.remove(i);
        let j = match order {
            Order::Up => (i + 1).min(self.items.len()),
            Order::Down => i.saturating_sub(1),
            Order::Position(p) => (p.max(0) as usize).min(self.items.len()),
        };
        self.items.insert(j, x);
    }
    fn source(&self, uuid: &str) -> Option<Source> {
        self.items.iter().map(|(_, s)| s).chain([&self.scene]).find(|s| s.uuid == uuid).cloned()
    }
    fn source_named(&self, name: &str) -> Option<Source> {
        self.items.iter().map(|(_, s)| s).chain([&self.scene]).find(|s| s.name == name).cloned()
    }
    fn set_muted(&mut self, uuid: &str, muted: bool) {
        for (_, s) in self.items.iter_mut().filter(|(_, s)| s.uuid == uuid) {
            s.muted = muted;
        }
    }
    fn set_volume(&mut self, uuid: &str, volume: f32) {
        for (_, s) in self.items.iter_mut().filter(|(_, s)| s.uuid == uuid) {
            s.volume = volume;
        }
    }
    fn media_state(&self, _: &str) -> MediaState {
        self.state
    }
    fn media_duration(&self, _: &str) -> i64 {
        self.duration
    }
    fn value_target(&self, _: &str, _: Option<&str>, _: bool) -> Option<ValueTarget> {
        None
    }
    fn edit_value_target(&mut self, _: &str, _: Option<&str>, _: &mut dyn FnMut(&mut Data)) {}
    fn set_balance(&mut self, _: &str, _: f32) {}
    fn mixers(&self, uuid: &str) -> u32 {
        self.source(uuid).map_or(0, |s| s.mixers)
    }
    fn set_mixers(&mut self, uuid: &str, mixers: u32) {
        for (_, s) in self.items.iter_mut().filter(|(_, s)| s.uuid == uuid) {
            s.mixers = mixers;
        }
    }
    fn media(&mut self, _: &str, cmd: MediaCmd) {
        self.media.push(cmd);
    }
}

/// Réglages : vers (300, 200) en 1 s, sans accélération ni délai.
const SLIDE: &str = r#"{"source": "Img", "duration": 1000, "easing_match": 0,
    "pos": {"x": 300.0, "x_sign": " ", "y": 200.0, "y_sign": " "},
    "scale": {"x": 1.0, "x_sign": " ", "y": 1.0, "y_sign": " "}}"#;

fn with(settings: &str) -> (Fake, MoveFilters) {
    let mut w = Fake::new();
    w.add_filter(F1, "Glisser", false, settings);
    let mut m = MoveFilters::default();
    let list = w.list();
    m.sync(&mut w, &list);
    (w, m)
}

fn near(a: Vec2, x: f32, y: f32) -> bool {
    (a.x - x).abs() < 0.01 && (a.y - y).abs() < 0.01
}

fn moving(m: &MoveFilters, f: &str) -> bool {
    m.get(f).unwrap().base.moving
}

/// `calc_sign` : +, -, *, / (division par zéro sans effet), sinon la
/// valeur elle-même.
#[test]
fn signes_des_valeurs() {
    assert_eq!(calc_sign('+', 10.0, 5.0), 15.0);
    assert_eq!(calc_sign('-', 10.0, 5.0), 5.0);
    assert_eq!(calc_sign('*', 10.0, 5.0), 50.0);
    assert_eq!(calc_sign('/', 10.0, 5.0), 2.0);
    assert_eq!(calc_sign('/', 10.0, 0.0), 10.0);
    assert_eq!(calc_sign(' ', 10.0, 5.0), 5.0);
}

/// Le texte de la transformation s'écrit comme `update_transform_text`
/// (`%.1f`, `%.3f`, `%d`), se relit (`sscanf`) et, illisible, est rendu.
#[test]
fn texte_de_la_transformation() {
    let mut s = Data::from_json(SLIDE).unwrap();
    s.set_double("rot", 45.0);
    s.set_string("rot_sign", "+");
    assert_eq!(
        transform_text(&s, Some(false)),
        "pos: x 300.0 y 200.0 rot:+45.0 scale: x 1.000 y 1.000 crop: l 0 t 0 r 0 b 0"
    );
    assert_eq!(
        transform_text(&s, None),
        "pos: x 300.0 y 200.0 rot:+45.0 scale: x 1.000 y 1.000 bounds: x 0.000 y 0.000 crop: l 0 t 0 r 0 b 0"
    );
    s.set_string("transform_text", "pos: x+10.5 y-4 rot:*2 scale: x*1.5 y/2 crop: l+1 t 2 r-3 b 4");
    assert!(!transform_text_changed(&mut s, Some(false)));
    let pos = s.get_obj("pos").unwrap();
    assert_eq!((pos.get_double("x"), pos.get_string("x_sign")), (10.5, "+"));
    assert_eq!((pos.get_double("y"), pos.get_string("y_sign")), (4.0, "-"));
    assert_eq!((s.get_double("rot"), s.get_string("rot_sign")), (2.0, "*"));
    let scale = s.get_obj("scale").unwrap();
    assert_eq!((scale.get_double("x"), scale.get_string("x_sign")), (1.5, "*"));
    assert_eq!((scale.get_double("y"), scale.get_string("y_sign")), (2.0, "/"));
    let crop = s.get_obj("crop").unwrap();
    assert_eq!((crop.get_int("left"), crop.get_string("left_sign")), (1, "+"));
    assert_eq!((crop.get_int("top"), crop.get_string("top_sign")), (2, " "));
    assert_eq!((crop.get_int("right"), crop.get_string("right_sign")), (3, "-"));
    s.set_string("transform_text", "n'importe quoi");
    assert!(transform_text_changed(&mut s, Some(false)));
    assert_eq!(s.get_string("transform_text"), transform_text(&s, Some(false)));
}

/// L'élément glisse de (100, 100) à (300, 200) en une seconde ; le filtre
/// s'active au départ et se désactive à la fin (« activé seulement
/// pendant le mouvement »).
#[test]
fn glissement_d_un_element() {
    let (mut w, mut m) = with(SLIDE);
    assert!(near(w.pos(), 100.0, 100.0));
    assert!(!w.enabled(F1));
    m.click(&mut w, F1, "move_source_start");
    assert!(w.enabled(F1));
    m.tick(&mut w, 0.5);
    assert!(near(w.pos(), 200.0, 150.0), "{:?}", w.pos());
    m.tick(&mut w, 0.5);
    assert!(near(w.pos(), 300.0, 200.0), "{:?}", w.pos());
    assert!(!w.enabled(F1));
    assert!(!moving(&m, F1));
    // Le texte de la transformation est écrit au chargement.
    assert!(w.settings(F1).get_string("transform_text").starts_with("pos: x 300.0 y 200.0"));
}

/// Délais de départ et de fin, durée de la transition du programme sans
/// durée personnalisée, et valeurs relatives (+100 en x).
#[test]
fn delais_duree_et_relatif() {
    let (mut w, mut m) = with(
        r#"{"source": "Img", "custom_duration": false, "start_delay": 250, "end_delay": 250, "easing_match": 0,
        "pos": {"x": 100.0, "x_sign": "+", "y": 0.0, "y_sign": "+"},
        "scale": {"x": 1.0, "x_sign": "*", "y": 1.0, "y_sign": "*"}}"#,
    );
    w.td = 500;
    m.click(&mut w, F1, "move_source_start");
    m.tick(&mut w, 0.125);
    assert!(near(w.pos(), 100.0, 100.0));
    m.tick(&mut w, 0.375);
    assert!(near(w.pos(), 150.0, 100.0), "{:?}", w.pos());
    m.tick(&mut w, 0.25);
    assert!(near(w.pos(), 200.0, 100.0), "{:?}", w.pos());
    assert!(moving(&m, F1), "le délai de fin court encore");
    m.tick(&mut w, 0.25);
    assert!(!moving(&m, F1));
}

/// Visibilité : affiché pendant le mouvement (au début, caché à la fin) ;
/// ordre : monté d'un cran au début.
#[test]
fn visibilite_et_ordre() {
    let (mut w, mut m) =
        with(r#"{"source": "Img", "duration": 100, "change_visibility": 8, "change_order": 5, "order_position": 1}"#);
    w.items[0].0.visible = false;
    m.click(&mut w, F1, "move_source_start");
    assert_eq!(w.items[1].0.id, 1, "monté d'un cran");
    assert!(w.items[1].0.visible, "affiché au début");
    m.tick(&mut w, 0.25);
    assert!(!w.items[1].0.visible, "caché à la fin");
}

/// « Mouvement suivant : Inverser » à la fin : l'élément revient.
#[test]
fn inversion_a_la_fin() {
    let (mut w, mut m) = with(
        r#"{"source": "Img", "duration": 1000, "easing_match": 0, "next_move": "Reverse",
        "pos": {"x": 300.0, "x_sign": " ", "y": 100.0, "y_sign": " "},
        "scale": {"x": 1.0, "x_sign": " ", "y": 1.0, "y_sign": " "}}"#,
    );
    m.click(&mut w, F1, "move_source_start");
    m.tick(&mut w, 1.0);
    assert!(near(w.pos(), 300.0, 100.0));
    assert!(m.get(F1).unwrap().base.reverse);
    assert!(moving(&m, F1), "reparti en arrière");
    m.tick(&mut w, 0.25);
    assert!(near(w.pos(), 250.0, 100.0), "{:?}", w.pos());
    m.tick(&mut w, 0.75);
    assert!(near(w.pos(), 100.0, 100.0), "{:?}", w.pos());
    assert!(!m.get(F1).unwrap().base.reverse);
    assert!(!moving(&m, F1));
}

/// Raccourci « Démarrer » avec mouvement suivant au raccourci : chaque
/// appui lance le filtre suivant de la chaîne, puis on reprend au début.
#[test]
fn chaine_au_raccourci() {
    let mut w = Fake::new();
    w.add_filter(
        F1,
        "Aller",
        false,
        r#"{"source": "Img", "duration": 1000, "easing_match": 0, "next_move": "Retour", "next_move_on": 1,
        "pos": {"x": 300.0, "x_sign": " ", "y": 100.0, "y_sign": " "},
        "scale": {"x": 1.0, "x_sign": " ", "y": 1.0, "y_sign": " "}}"#,
    );
    w.add_filter(
        F2,
        "Retour",
        false,
        r#"{"source": "Img", "duration": 1000, "easing_match": 0,
        "pos": {"x": 100.0, "x_sign": " ", "y": 100.0, "y_sign": " "},
        "scale": {"x": 1.0, "x_sign": " ", "y": 1.0, "y_sign": " "}}"#,
    );
    let mut m = MoveFilters::default();
    let list = w.list();
    m.sync(&mut w, &list);
    m.start_hotkey(&mut w, F1);
    m.tick(&mut w, 1.0);
    assert!(near(w.pos(), 300.0, 100.0));
    m.start_hotkey(&mut w, F1);
    assert!(moving(&m, F2), "second appui : « Retour »");
    m.tick(&mut w, 1.0);
    assert!(near(w.pos(), 100.0, 100.0));
    m.start_hotkey(&mut w, F1);
    assert!(moving(&m, F1), "troisième appui : on reprend « Aller »");
    assert_eq!(m.get(F1).unwrap().base.filters_done, vec![Some(F1.to_owned())]);
}

/// « Maintenir » : l'élément reste au bout tant que la touche est tenue,
/// puis le mouvement se termine.
#[test]
fn maintien() {
    let (mut w, mut m) = with(SLIDE);
    m.hold_hotkey(&mut w, F1, true);
    m.tick(&mut w, 0.25);
    assert!(near(w.pos(), 300.0, 200.0), "tenu : au bout aussitôt");
    m.tick(&mut w, 5.0);
    assert!(moving(&m, F1));
    assert!(near(w.pos(), 300.0, 200.0));
    m.hold_hotkey(&mut w, F1, false);
    m.tick(&mut w, 0.125);
    assert!(!moving(&m, F1));
}

/// Média : lire 2 s avant la fin au départ, pause à la fin ; son coupé
/// pendant le mouvement ; fondu du volume à 25 %.
#[test]
fn media_sourdine_et_fondu() {
    let (mut w, mut m) = with(
        r#"{"source": "Img", "duration": 1000, "easing_match": 0, "media_action_start": 7,
        "media_action_start_time": -2000, "media_action_end": 2, "mute_action": 5,
        "audio_fade": true, "audio_fade_percent": 25.0, "transform": false}"#,
    );
    m.click(&mut w, F1, "move_source_start");
    assert_eq!(w.media, vec![MediaCmd::Restart, MediaCmd::SetTime(8000)]);
    assert!(w.img().muted);
    m.tick(&mut w, 0.5);
    assert!((w.img().volume - 0.625).abs() < 1e-4, "{}", w.img().volume);
    assert!(near(w.pos(), 100.0, 100.0), "transformation décochée");
    m.tick(&mut w, 0.5);
    assert!((w.img().volume - 0.25).abs() < 1e-4);
    assert_eq!(w.media.last(), Some(&MediaCmd::PlayPause(true)));
    assert!(!w.img().muted, "son rétabli à la fin");
}

/// Déclencheurs : « Affichage de la source » démarre, « Masquage » (de la
/// scène) arrête ; « Move apparié » sur la scène ; un filtre nommé par
/// une surcharge.
#[test]
fn declencheurs() {
    let (mut w, mut m) = with(r#"{"source": "Img", "duration": 1000, "start_trigger": 8, "stop_trigger": 4}"#);
    m.event(&mut w, &Event::Show(SCENE.to_owned()));
    assert!(!moving(&m, F1));
    m.event(&mut w, &Event::SourceShow(IMG.to_owned()));
    assert!(moving(&m, F1));
    m.event(&mut w, &Event::Hide(SCENE.to_owned()));
    assert!(!moving(&m, F1));
    assert!(!w.enabled(F1));

    let (mut w, mut m) = with(r#"{"source": "Img", "duration": 1000, "start_trigger": 14}"#);
    m.event(&mut w, &Event::MoveMatch(IMG.to_owned()));
    assert!(!moving(&m, F1), "la source n'est pas celle du filtre");
    m.event(&mut w, &Event::MoveMatch(SCENE.to_owned()));
    assert!(moving(&m, F1));

    let (mut w, mut m) = with(r#"{"source": "Img", "duration": 1000}"#);
    let start = |name: &str| Event::Start { scene: Some(SCENE.to_owned()), source: IMG.to_owned(), name: name.into() };
    m.event(&mut w, &start("Autre"));
    assert!(!moving(&m, F1));
    m.event(&mut w, &start("Glisser"));
    assert!(moving(&m, F1));
}

/// Un filtre activé au chargement (« activé seulement pendant le
/// mouvement ») part tout de suite ; « Chargement » aussi.
#[test]
fn depart_au_chargement() {
    let mut w = Fake::new();
    w.add_filter(F1, "Glisser", true, SLIDE);
    let mut m = MoveFilters::default();
    let list = w.list();
    m.sync(&mut w, &list);
    assert!(moving(&m, F1));
    let (_, m) = with(r#"{"source": "Img", "start_trigger": 13, "enabled_match_moving": false}"#);
    assert!(moving(&m, F1));
}

/// « Lire la transformation » et « Transformation relative » réécrivent les
/// réglages ; d'anciens réglages (rognage à plat, transformation relative)
/// sont convertis au chargement.
#[test]
fn boutons_et_anciens_reglages() {
    let (mut w, mut m) = with(r#"{"source": "Img"}"#);
    w.items[0].0.rot = 30.0;
    m.click(&mut w, F1, "transform_get");
    let s = w.settings(F1);
    assert_eq!(s.get_double("rot"), 30.0);
    let pos = s.get_obj("pos").unwrap();
    assert_eq!((pos.get_double("x"), pos.get_double("y")), (100.0, 100.0));
    assert!(s.get_string("transform_text").starts_with("pos: x 100.0 y 100.0 rot: 30.0 scale: x 1.000"));
    m.click(&mut w, F1, "switch_to_relative");
    let s = w.settings(F1);
    assert_eq!(s.get_string("rot_sign"), "+");
    assert_eq!(s.get_obj("scale").unwrap().get_string("x_sign"), "*");
    assert_eq!(
        s.get_string("transform_text"),
        "pos: x+0.0 y+0.0 rot:+0.0 scale: x*1.000 y*1.000 crop: l+0 t+0 r+0 b+0"
    );

    let (w, _) = with(
        r#"{"source": "Img", "crop_left": 5, "transform_relative": true,
        "pos": {"x": 1.0, "x_sign": " ", "y": 2.0, "y_sign": " "}}"#,
    );
    let s = w.settings(F1);
    assert!(!s.has_user_value("crop_left") && !s.has_user_value("transform_relative"));
    assert_eq!(s.get_obj("crop").unwrap().get_int("left"), 5);
    assert_eq!(s.get_obj("pos").unwrap().get_string("x_sign"), "+");
}

/// Un paquet UDP sur le port choisi démarre le filtre ; un autre paquet
/// que celui attendu est ignoré.
#[test]
fn declencheur_udp() {
    let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (mut w, mut m) = with(&format!(
        r#"{{"source": "Img", "duration": 1000, "start_trigger": 17, "start_trigger_udp_port": {port},
        "start_trigger_udp_packet": "go"}}"#
    ));
    let tx = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let wait = |m: &mut MoveFilters, w: &mut Fake| {
        for _ in 0..25 {
            m.tick(w, 0.0);
            if moving(m, F1) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    };
    tx.send_to(b"autre", ("127.0.0.1", port)).unwrap();
    assert!(!wait(&mut m, &mut w));
    tx.send_to(b"go", ("127.0.0.1", port)).unwrap();
    assert!(wait(&mut m, &mut w));
}

/// Propriétés : avertissement hors scène ; sinon les groupes du plugin, le
/// média et le son selon l'élément visé, les ports UDP au premier niveau.
#[test]
fn proprietes() {
    let p = source_properties(&PropsCtx::default());
    assert!(p.get("warning").is_some() && p.get("general").is_none());
    let ctx = PropsCtx {
        scene: true,
        items: vec!["Img".into()],
        move_filters: vec!["Glisser".into()],
        target: Some((false, true, false)),
    };
    let p = source_properties(&ctx);
    let names: Vec<&str> = p.iter().map(|x| x.name()).collect();
    assert_eq!(
        names,
        [
            "general",
            "transform",
            "visibility_order",
            "media_action",
            "audio_action",
            "start_trigger_udp_port",
            "start_trigger_udp_packet",
            "stop_trigger_udp_port",
            "stop_trigger_udp_packet",
            "actions",
            "plugin_info"
        ]
    );
    assert!(p.get("media_action").unwrap().visible());
    assert!(!p.get("audio_action").unwrap().visible());
}
