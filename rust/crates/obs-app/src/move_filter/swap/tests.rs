use super::*;
use obs_properties::ListValue;
use obs_scene::item::ItemKind;

const SCENE: &str = "00000000-0000-4000-8000-0000000b005c";
const A: &str = "00000000-0000-4000-8000-0000000b00a1";
const B: &str = "00000000-0000-4000-8000-0000000b00b1";
const C: &str = "00000000-0000-4000-8000-0000000b00c1";
const SW: &str = "00000000-0000-4000-8000-0000000b05a1";
const OTHER: &str = "00000000-0000-4000-8000-0000000b05a2";

/// Scène « S » : « A » (élément 1, 100 × 100, en 100,100), « C »
/// (élément 2), « B » (élément 3, 200 × 100, en 1000,500, tourné de 90°,
/// rogné à gauche de 20) ; « A » et « B » ont du son.
struct Fake {
    canvas: Canvas,
    scene: Source,
    items: Vec<(SceneItem, Source)>,
}

fn source(json: &str) -> Source {
    Source::from_data(&Data::from_json(json).unwrap())
}

impl Fake {
    fn new(settings: &str) -> Self {
        let canvas = Canvas::new(1920, 1080);
        let item = |json: &str| SceneItem::from_data(&Data::from_json(json).unwrap(), canvas, ItemKind::default());
        let mut scene =
            source(&format!(r#"{{"name": "S", "uuid": "{SCENE}", "id": "scene", "versioned_id": "scene"}}"#));
        scene.filters.push(source(&format!(
            r#"{{"name": "Échange", "uuid": "{SW}", "id": "{SWAP_ID}", "versioned_id": "{SWAP_ID}",
            "enabled": false, "settings": {settings}}}"#
        )));
        Self {
            canvas,
            scene,
            items: vec![
                (
                    item(&format!(
                        r#"{{"id": 1, "name": "A", "source_uuid": "{A}", "visible": true,
                        "pos": {{"x": 100.0, "y": 100.0}}, "scale": {{"x": 1.0, "y": 1.0}}}}"#
                    )),
                    source(&format!(
                        r#"{{"name": "A", "uuid": "{A}", "id": "ffmpeg_source", "versioned_id": "ffmpeg_source",
                        "volume": 1.0}}"#
                    )),
                ),
                (
                    item(&format!(r#"{{"id": 2, "name": "C", "source_uuid": "{C}", "visible": true}}"#)),
                    source(&format!(
                        r#"{{"name": "C", "uuid": "{C}", "id": "color_source", "versioned_id": "color_source_v3"}}"#
                    )),
                ),
                (
                    item(&format!(
                        r#"{{"id": 3, "name": "B", "source_uuid": "{B}", "visible": false, "rot": 90.0,
                        "pos": {{"x": 1000.0, "y": 500.0}}, "scale": {{"x": 1.0, "y": 1.0}}, "crop_left": 20}}"#
                    )),
                    source(&format!(
                        r#"{{"name": "B", "uuid": "{B}", "id": "ffmpeg_source", "versioned_id": "ffmpeg_source",
                        "volume": 0.5, "muted": true}}"#
                    )),
                ),
            ],
        }
    }

    fn list(&self) -> Vec<(String, Source)> {
        self.scene.filters.iter().map(|f| (SCENE.to_owned(), f.clone())).collect()
    }

    fn it(&self, id: i64) -> &SceneItem {
        &self.items.iter().find(|(it, _)| it.id == id).unwrap().0
    }

    fn pos(&self, id: i64) -> Vec2 {
        self.it(id).absolute_pos(self.canvas)
    }

    fn src(&self, uuid: &str) -> &Source {
        &self.items.iter().find(|(_, s)| s.uuid == uuid).unwrap().1
    }

    fn order(&self) -> Vec<i64> {
        self.items.iter().map(|(it, _)| it.id).collect()
    }

    fn enabled(&self) -> bool {
        self.scene.filters.iter().any(|f| f.uuid == SW && f.enabled)
    }
}

impl World for Fake {
    fn transition_duration(&self) -> u64 {
        300
    }
    fn filter_enabled(&self, _: &str, filter: &str) -> bool {
        self.scene.filters.iter().any(|f| f.uuid == filter && f.enabled)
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
        let s = if source == SCENE {
            Some(&self.scene)
        } else {
            self.items.iter().map(|(_, s)| s).find(|s| s.uuid == source)
        };
        s.map(|s| s.filters.iter().map(|f| (f.uuid.clone(), f.name.clone(), f.id.clone())).collect())
            .unwrap_or_default()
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
        MediaState::default()
    }
    fn media_duration(&self, _: &str) -> i64 {
        0
    }
    fn media(&mut self, _: &str, _: MediaCmd) {}
    fn value_target(&self, _: &str, _: Option<&str>, _: bool) -> Option<ValueTarget> {
        None
    }
    fn edit_value_target(&mut self, _: &str, _: Option<&str>, _: &mut dyn FnMut(&mut Data)) {}
    fn set_balance(&mut self, _: &str, _: f32) {}
    fn mixers(&self, _: &str) -> u32 {
        0
    }
    fn set_mixers(&mut self, _: &str, _: u32) {}
    fn source_size(&self, uuid: &str) -> (u32, u32) {
        match uuid {
            A => (100, 100),
            B => (200, 100),
            _ => (0, 0),
        }
    }
}

fn with(settings: &str) -> (Fake, MoveFilters) {
    let mut w = Fake::new(settings);
    let mut m = MoveFilters::default();
    let l = w.list();
    m.sync(&mut w, &l);
    (w, m)
}

fn near(a: Vec2, x: f32, y: f32) -> bool {
    (a.x - x).abs() < 0.01 && (a.y - y).abs() < 0.01
}

fn items(m: &MoveFilters) -> (Option<i64>, Option<i64>) {
    match &m.get(SW).unwrap().kind {
        Kind::Swap(s) => (s.item1, s.item2),
        _ => unreachable!(),
    }
}

const LINEAR: &str = r#""source1": "A", "source2": "B", "duration": 1000, "easing_match": 0"#;

/// Position, rotation et rognage glissent de l'un vers l'autre (linéaire,
/// une seconde) ; le filtre s'active pendant le mouvement ; sans
/// « Étirer », l'échelle ne bouge pas.
#[test]
fn echange_de_place() {
    let (mut w, mut m) = with(&format!("{{{LINEAR}}}"));
    assert_eq!(items(&m), (Some(1), Some(3)));
    m.click(&mut w, SW, "move_source_start");
    assert!(w.enabled());
    m.tick(&mut w, 0.5);
    assert!(near(w.pos(1), 550.0, 300.0), "{:?}", w.pos(1));
    assert!(near(w.pos(3), 550.0, 300.0));
    assert_eq!((w.it(1).rot, w.it(3).rot), (45.0, 45.0));
    assert_eq!((w.it(1).crop.left, w.it(3).crop.left), (10, 10));
    m.tick(&mut w, 0.25);
    // 0,75 × 20 = 15 ; 0,25 × 20 = 5.
    assert_eq!((w.it(1).crop.left, w.it(3).crop.left), (15, 5));
    m.tick(&mut w, 0.25);
    assert!(near(w.pos(1), 1000.0, 500.0) && near(w.pos(3), 100.0, 100.0));
    assert_eq!((w.it(1).rot, w.it(3).rot), (90.0, 0.0));
    assert_eq!((w.it(1).crop.left, w.it(3).crop.left), (20, 0));
    assert_eq!(w.it(1).scale, Vec2::new(1.0, 1.0));
    assert!(!w.enabled() && !m.get(SW).unwrap().base.moving);
    // Ordre, visibilité et sourdine laissés tels quels.
    assert_eq!(w.order(), [1, 2, 3]);
    assert!(w.it(1).visible && !w.it(3).visible);
}

/// Ordre échangé au début, sourdine à mi-mouvement, visibilité à la fin ;
/// volume en fondu de l'un vers l'autre.
#[test]
fn ordre_sourdine_visibilite_volume() {
    let (mut w, mut m) = with(&format!(
        r#"{{{LINEAR}, "change_order": {SWAP_START}, "mute_action": {SWAP_MIDPOINT},
        "change_visibility": {SWAP_END}, "audio_fade": true}}"#
    ));
    m.click(&mut w, SW, "move_source_start");
    // A (position 0) prend la place de B (2) et inversement.
    assert_eq!(w.order(), [3, 2, 1]);
    m.tick(&mut w, 0.25);
    assert!(!w.src(A).muted && w.src(B).muted);
    assert!((w.src(A).volume - 0.875).abs() < 1e-6 && (w.src(B).volume - 0.625).abs() < 1e-6);
    m.tick(&mut w, 0.25);
    assert!(w.src(A).muted && !w.src(B).muted, "sourdine échangée à mi-mouvement");
    assert!(w.it(1).visible && !w.it(3).visible);
    m.tick(&mut w, 0.5);
    assert!(!w.it(1).visible && w.it(3).visible, "visibilité échangée à la fin");
    assert_eq!((w.src(A).volume, w.src(B).volume), (0.5, 1.0));
    assert_eq!(w.order(), [3, 2, 1]);
}

/// Courbe : chemin de Bézier par un point décalé de la différence × courbe,
/// du côté du centre du canevas ; « Étirer » : la taille à l'écran glisse
/// vers celle de l'autre.
#[test]
fn courbe_et_etirement() {
    let (mut w, mut m) = with(&format!(r#"{{{LINEAR}, "curve_match": 1.0, "stretch": true}}"#));
    m.click(&mut w, SW, "move_source_start");
    m.tick(&mut w, 0.5);
    // Milieu (550, 300) : x < 960 → x − 400 ; y < 540 → y − 900.
    let (cx, cy) = (550.0 - 400.0, 300.0 - 900.0);
    let bz = |a: f32, c: f32, b: f32| 0.5 * (0.5 * a + 0.5 * c) + 0.5 * (0.5 * c + 0.5 * b);
    assert!(near(w.pos(1), bz(100.0, cx, 1000.0), bz(100.0, cy, 500.0)), "{:?}", w.pos(1));
    assert!(near(w.pos(3), bz(1000.0, cx, 100.0), bz(500.0, cy, 100.0)));
    // A (100 de large) vers B (200) : (0,5 × 100 + 0,5 × 200) / 100.
    let s = w.it(1).canvas_scale(w.canvas);
    assert!((s.x - 1.5).abs() < 1e-5 && (s.y - 1.0).abs() < 1e-5, "{s:?}");
    let s = w.it(3).canvas_scale(w.canvas);
    assert!((s.x - 0.75).abs() < 1e-5 && (s.y - 1.0).abs() < 1e-5, "{s:?}");
    m.tick(&mut w, 0.5);
    assert!(near(w.pos(1), 1000.0, 500.0));
    let s = w.it(1).canvas_scale(w.canvas);
    assert!((s.x - 2.0).abs() < 1e-5, "{s:?}");
}

/// Une source absente n'est pas gardée : rien ne bouge, le mouvement
/// s'arrête ; un élément retiré de la scène est oublié ; déclenchement par
/// l'affichage de l'une des deux sources.
#[test]
fn sources_absentes_et_declencheurs() {
    let (mut w, mut m) = with(r#"{"source1": "A", "source2": "Inconnue", "duration": 1000}"#);
    assert_eq!(items(&m), (Some(1), None));
    match &m.get(SW).unwrap().kind {
        Kind::Swap(s) => assert_eq!((s.source_name1.as_deref(), s.source_name2.as_deref()), (Some("A"), None)),
        _ => unreachable!(),
    }
    m.click(&mut w, SW, "move_source_start");
    assert!(!m.get(SW).unwrap().base.moving && !w.enabled());
    assert!(near(w.pos(1), 100.0, 100.0));

    let (mut w, mut m) = with(&format!(r#"{{{LINEAR}, "start_trigger": {TRIGGER_SOURCE_SHOW}}}"#));
    m.event(&mut w, &Event::SourceShow(C.into()));
    assert!(!m.get(SW).unwrap().base.moving);
    m.event(&mut w, &Event::SourceShow(B.into()));
    assert!(m.get(SW).unwrap().base.moving);
    m.event(&mut w, &Event::MediaStarted(B.into()));
    w.items.retain(|(it, _)| it.id != 3);
    m.tick(&mut w, 0.1);
    assert_eq!(items(&m), (Some(1), None));
    assert!(!m.get(SW).unwrap().base.moving);
}

/// Mouvement simultané cherché sur la scène puis sur les deux sources
/// (`get_alternative_filter`).
#[test]
fn mouvement_simultane_sur_une_source() {
    let (mut w, mut m) = with(&format!(r#"{{{LINEAR}, "simultaneous_move": "Autre"}}"#));
    let other =
        source(&format!(r#"{{"name": "Autre", "uuid": "{OTHER}", "id": "{SWAP_ID}", "versioned_id": "{SWAP_ID}"}}"#));
    w.items[2].1.filters.push(other.clone());
    assert_eq!(m.filter_named(&w, 0, SCENE, "Autre"), Some((OTHER.to_owned(), SWAP_ID.to_owned())));
    assert_eq!(m.filter_named(&w, 0, SCENE, "Échange"), Some((SW.to_owned(), SWAP_ID.to_owned())));
    assert_eq!(m.filter_named(&w, 0, SCENE, "Rien"), None);
}

/// Renommage d'une source : « source1 » et « source2 » suivent.
#[test]
fn renommage() {
    let mut s = Data::from_json(r#"{"source1": "A", "source2": "A", "source": "A"}"#).unwrap();
    assert!(swap_rename_in_settings(&mut s, "A", "Z"));
    assert_eq!((s.get_string("source1"), s.get_string("source2"), s.get_string("source")), ("Z", "Z", "A"));
    assert!(!swap_rename_in_settings(&mut s, "Q", "R"));
}

fn strings(props: &Properties, name: &str) -> Vec<String> {
    props
        .get(name)
        .and_then(|p| p.list())
        .map(|l| {
            l.items
                .iter()
                .filter_map(|i| match &i.value {
                    ListValue::String(Some(v)) => Some(v.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Propriétés : avertissement hors d'une scène ; sinon les éléments de la
/// scène, les mouvements de la scène et des deux sources, le bloc du son
/// visible quand les deux sources en ont, refait quand une source change.
#[test]
fn proprietes() {
    let p = swap_properties(None);
    assert!(p.get("warning").is_some() && p.get("general").is_none());
    let ctx = SwapCtx {
        scene: true,
        items: vec!["A".into(), "C".into(), "B".into()],
        parent_moves: vec!["Échange".into()],
        sources: vec![
            ("A".into(), vec!["Glisser A".into()], true),
            ("C".into(), vec![], false),
            ("B".into(), vec!["Glisser B".into()], true),
        ],
        names: ["A".into(), "B".into()],
        audio_sources: vec!["A".into(), "B".into()],
    };
    let mut p = swap_properties(Some(Arc::new(ctx)));
    assert_eq!(strings(&p, "source1"), ["A", "C", "B"]);
    assert_eq!(strings(&p, "simultaneous_move"), ["", "Échange", "Glisser A", "Glisser B"]);
    assert_eq!(strings(&p, "next_move"), ["", NEXT_MOVE_REVERSE, "Échange", "Glisser A", "Glisser B"]);
    assert!(p.get("audio_action").unwrap().visible());
    for k in ["change_visibility", "change_order", "mute_action"] {
        assert_eq!(p.get(k).and_then(|p| p.list()).map(|l| l.items.len()), Some(4), "{k}");
    }
    assert!(p.get("stretch").is_some() && p.get("curve_match").is_some());
    // « C » à la place de « A » : sans son, ses mouvements à lui.
    let mut s = Data::from_json(r#"{"source1": "C", "source2": "B"}"#).unwrap();
    assert!(p.property_modified("source1", &mut s));
    assert!(!p.get("audio_action").unwrap().visible());
    assert_eq!(strings(&p, "simultaneous_move"), ["", "Échange"]);
    assert_eq!(strings(&p, "next_move"), ["", NEXT_MOVE_REVERSE, "Échange", "Glisser B"]);
    // Rien de changé : rien à refaire.
    let mut s = Data::from_json(r#"{"source1": "A", "source2": "B"}"#).unwrap();
    assert!(!p.property_modified("source1", &mut s));
}

/// Valeurs par défaut du module.
#[test]
fn valeurs_par_defaut() {
    let mut s = Data::new();
    swap_defaults(&mut s);
    assert!(s.get_bool("custom_duration"));
    assert_eq!((s.get_int("easing_match"), s.get_int("easing_function_match")), (EASE_IN_OUT, EASING_CUBIC));
    assert_eq!(s.get_double("curve_match"), 0.0);
}
