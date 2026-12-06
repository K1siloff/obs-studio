use super::*;
use obs_properties::ListValue;
use obs_scene::item::ItemKind;

const SCENE: &str = "00000000-0000-4000-8000-0000000a005c";
const GROUP: &str = "00000000-0000-4000-8000-0000000a0060";
const IMG: &str = "00000000-0000-4000-8000-0000000a01a6";
const NESTED: &str = "00000000-0000-4000-8000-0000000a01c0";
const CC: &str = "00000000-0000-4000-8000-0000000a00c1";
const AM: &str = "00000000-0000-4000-8000-0000000a00a1";

/// Scène « S » : « Img » (élément 1, filtre « Couleurs »), le groupe
/// « G » (élément 2, qui contient « Dedans ») ; le micro, dont l'uuid
/// change à chaque test (le registre des rappels est commun), porte le
/// filtre « Audio Move ».
struct Fake {
    canvas: Canvas,
    sources: Vec<Source>,
    items: Vec<(String, SceneItem)>,
    mic: String,
}

fn source(json: &str) -> Source {
    Source::from_data(&Data::from_json(json).unwrap())
}

impl Fake {
    fn new(mic: &str, settings: &str) -> Self {
        let canvas = Canvas::new(1920, 1080);
        let item = |json: &str| SceneItem::from_data(&Data::from_json(json).unwrap(), canvas, ItemKind::default());
        let mut img = source(&format!(
            r#"{{"name": "Img", "uuid": "{IMG}", "id": "color_source", "versioned_id": "color_source_v3",
            "settings": {{"width": 100, "opacity_x": 0.5}}}}"#
        ));
        img.filters.push(source(&format!(
            r#"{{"name": "Couleurs", "uuid": "{CC}", "id": "color_filter", "versioned_id": "color_filter_v2",
            "enabled": true, "settings": {{"opacity": 1.0}}}}"#
        )));
        let mut micro = source(&format!(
            r#"{{"name": "Micro", "uuid": "{mic}", "id": "wasapi_input_capture",
            "versioned_id": "wasapi_input_capture", "volume": 1.0}}"#
        ));
        micro.filters.push(source(&format!(
            r#"{{"name": "Niveau", "uuid": "{AM}", "id": "{AUDIO_MOVE_ID}", "versioned_id": "{AUDIO_MOVE_ID}",
            "enabled": true, "settings": {settings}}}"#
        )));
        Self {
            canvas,
            sources: vec![
                source(&format!(r#"{{"name": "S", "uuid": "{SCENE}", "id": "scene", "versioned_id": "scene"}}"#)),
                img,
                source(&format!(r#"{{"name": "G", "uuid": "{GROUP}", "id": "group", "versioned_id": "group"}}"#)),
                source(&format!(
                    r#"{{"name": "Dedans", "uuid": "{NESTED}", "id": "color_source", "versioned_id": "color_source_v3"}}"#
                )),
                micro,
            ],
            items: vec![
                (
                    SCENE.into(),
                    item(&format!(r#"{{"id": 1, "name": "Img", "source_uuid": "{IMG}", "visible": true}}"#)),
                ),
                (
                    SCENE.into(),
                    item(&format!(r#"{{"id": 2, "name": "G", "source_uuid": "{GROUP}", "visible": true}}"#)),
                ),
                (
                    GROUP.into(),
                    item(&format!(r#"{{"id": 1, "name": "Dedans", "source_uuid": "{NESTED}", "visible": true}}"#)),
                ),
            ],
            mic: mic.to_owned(),
        }
    }

    fn src(&self, uuid: &str) -> &Source {
        self.sources.iter().find(|s| s.uuid == uuid).unwrap()
    }

    fn src_mut(&mut self, uuid: &str) -> Option<&mut Source> {
        self.sources.iter_mut().find(|s| s.uuid == uuid)
    }

    fn filter_mut(&mut self, parent: &str, filter: &str) -> Option<&mut Source> {
        self.src_mut(parent)?.filters.iter_mut().find(|f| f.uuid == filter)
    }

    fn list(&self) -> Vec<(String, Source)> {
        self.src(&self.mic).filters.iter().map(|f| (self.mic.clone(), f.clone())).collect()
    }

    fn item(&self, scene: &str, id: i64) -> &SceneItem {
        &self.items.iter().find(|(s, it)| s == scene && it.id == id).unwrap().1
    }

    /// Un paquet du micro : `frames` échantillons de valeur `v` sur deux
    /// canaux (`source_signal_audio_data`).
    fn packet(&self, v: f32, muted: bool) {
        let a = [v; 480];
        obs_audio::filters::capture_audio(&self.mic, &[&a, &a], 480, muted);
    }
}

impl World for Fake {
    fn transition_duration(&self) -> u64 {
        500
    }
    fn filter_enabled(&self, parent: &str, filter: &str) -> bool {
        self.src(parent).filters.iter().any(|f| f.uuid == filter && f.enabled)
    }
    fn set_filter_enabled(&mut self, parent: &str, filter: &str, on: bool) {
        if let Some(f) = self.filter_mut(parent, filter) {
            f.enabled = on;
        }
    }
    fn set_filter_settings(&mut self, parent: &str, filter: &str, settings: &Data) {
        if let Some(f) = self.filter_mut(parent, filter) {
            f.settings = settings.clone();
        }
    }
    fn filters(&self, source: &str) -> Vec<(String, String, String)> {
        self.sources
            .iter()
            .find(|s| s.uuid == source)
            .map(|s| s.filters.iter().map(|f| (f.uuid.clone(), f.name.clone(), f.id.clone())).collect())
            .unwrap_or_default()
    }
    /// Par nom ou par uuid, comme l'application.
    fn scene(&self, scene: &str) -> Option<(Canvas, Vec<(SceneItem, Source)>)> {
        let s = self
            .sources
            .iter()
            .find(|s| (s.uuid == scene || s.name == scene) && (s.id == "scene" || s.id == "group"))?;
        let items = self
            .items
            .iter()
            .filter(|(sc, _)| *sc == s.uuid)
            .map(|(_, it)| (it.clone(), self.src(&it.source_uuid).clone()))
            .collect();
        Some((self.canvas, items))
    }
    fn edit_item(&mut self, scene: &str, id: i64, f: &mut dyn FnMut(&mut SceneItem)) {
        let uuid = self.sources.iter().find(|s| s.uuid == scene || s.name == scene).map(|s| s.uuid.clone());
        for (_, it) in self.items.iter_mut().filter(|(s, it)| Some(s) == uuid.as_ref() && it.id == id) {
            f(it);
        }
    }
    fn set_visible(&mut self, scene: &str, id: i64, visible: bool) {
        self.edit_item(scene, id, &mut |it| it.visible = visible);
    }
    fn set_order(&mut self, _: &str, _: i64, _: Order) {}
    fn source(&self, uuid: &str) -> Option<Source> {
        self.sources.iter().find(|s| s.uuid == uuid).cloned()
    }
    fn source_named(&self, name: &str) -> Option<Source> {
        self.sources.iter().find(|s| s.name == name).cloned()
    }
    fn set_muted(&mut self, _: &str, _: bool) {}
    fn set_volume(&mut self, uuid: &str, volume: f32) {
        if let Some(s) = self.src_mut(uuid) {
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
    fn value_target(&self, parent: &str, filter: Option<&str>, _: bool) -> Option<ValueTarget> {
        let s = self.src(parent);
        let t = match filter {
            Some(f) => s.filters.iter().find(|x| x.uuid == f)?,
            None => s,
        };
        let mut settings = t.settings.clone();
        // Valeur par défaut entière de la source couleur.
        settings.set_default_int("height", 7);
        Some(ValueTarget { id: t.id.clone(), settings, ..Default::default() })
    }
    fn edit_value_target(&mut self, parent: &str, filter: Option<&str>, f: &mut dyn FnMut(&mut Data)) {
        let t = match filter {
            Some(u) => self.filter_mut(parent, u),
            None => self.src_mut(parent),
        };
        if let Some(t) = t {
            f(&mut t.settings);
        }
    }
    fn set_balance(&mut self, _: &str, _: f32) {}
    fn mixers(&self, _: &str) -> u32 {
        0
    }
    fn set_mixers(&mut self, _: &str, _: u32) {}
}

fn with(mic: &str, settings: &str) -> (Fake, MoveFilters) {
    let mut w = Fake::new(mic, settings);
    let mut m = MoveFilters::default();
    let l = w.list();
    m.sync(&mut w, &l);
    (w, m)
}

fn level(m: &MoveFilters) -> f64 {
    lock(&m.audio[0].tap).value
}

/// Niveau du premier canal remis en multiplicateur, lissé à chaque paquet
/// (`easing × ancien + (1 − easing) × nouveau`) ; crête après le volume ou
/// à l'entrée ; sourdine : zéro.
#[test]
fn niveau_lisse_a_chaque_paquet() {
    let mic = "00000000-0000-4000-8000-0000000a0b01";
    let (mut w, mut m) = with(mic, r#"{"meter_type": 0, "easing": 50.0}"#);
    assert_eq!(m.audio.len(), 1);
    w.packet(0.5, false);
    let mag = f64::from(obs_audio::db_to_mul(obs_audio::mul_to_db(0.5)));
    assert_eq!(level(&m), 0.5 * mag);
    w.packet(0.5, false);
    assert_eq!(level(&m), 0.5 * (0.5 * mag) + 0.5 * mag);
    // Crête après le volume (moitié), sans lissage.
    w.set_volume(mic, 0.5);
    let mut s = w.src(mic).filters[0].settings.clone();
    s.set_int("meter_type", METER_PEAK_SAMPLE);
    s.set_double("easing", 0.0);
    w.filter_mut(mic, AM).unwrap().settings = s.clone();
    let l = w.list();
    m.sync(&mut w, &l);
    w.packet(-0.8, false);
    let peak = f64::from(obs_audio::db_to_mul(obs_audio::mul_to_db(0.8 * 0.5)));
    assert!((level(&m) - peak).abs() < 1e-6, "{} {peak}", level(&m));
    // Crête d'entrée : sans le volume.
    s.set_int("meter_type", METER_INPUT_PEAK_TRUE);
    w.filter_mut(mic, AM).unwrap().settings = s;
    let l = w.list();
    m.sync(&mut w, &l);
    // Deux paquets : le premier part des échantillons négatifs d'avant.
    w.packet(0.8, false);
    w.packet(0.8, false);
    assert!((level(&m) - 0.8).abs() < 1e-6, "{}", level(&m));
    w.packet(0.8, true);
    assert!((level(&m) - 0.8).abs() < 1e-6, "la crête d'entrée ignore la sourdine");
    // Le filtre retiré n'écoute plus (rappel libéré).
    let weak = Arc::downgrade(m.audio[0].listener());
    m.sync(&mut w, &[]);
    assert!(m.audio.is_empty() && weak.upgrade().is_none());
}

/// Transformation : facteur × niveau + base, le niveau pris au seuil
/// quand il est plus bas ; rognage jamais négatif ; élément d'un groupe.
#[test]
fn transformation_suivant_le_niveau() {
    let mic = "00000000-0000-4000-8000-0000000a0b02";
    let (mut w, mut m) =
        with(mic, r#"{"value_action": 0, "scene": "S", "sceneitem": "Img", "transform": 1, "base_value": 10.0}"#);
    w.packet(0.5, false);
    let v = level(&m);
    m.tick(&mut w, 0.016);
    let x = w.item(SCENE, 1).absolute_pos(w.canvas).x;
    assert!((f64::from(x) - (1000.0 * v + 10.0)).abs() < 1e-3, "{x}");
    // Sous le seuil (60 %) : le seuil compte.
    let edit = |w: &mut Fake, m: &mut MoveFilters, f: &dyn Fn(&mut Data)| {
        let mut s = w.src(&w.mic.clone()).filters[0].settings.clone();
        f(&mut s);
        let mic = w.mic.clone();
        w.filter_mut(&mic, AM).unwrap().settings = s;
        let l = w.list();
        m.sync(w, &l);
    };
    edit(&mut w, &mut m, &|s| {
        s.set_int("transform", TRANSFORM_ROT);
        s.set_double("threshold", 60.0);
    });
    m.tick(&mut w, 0.016);
    assert_eq!(w.item(SCENE, 1).rot, (1000.0 * 0.6 + 10.0) as f32);
    edit(&mut w, &mut m, &|s| {
        s.set_int("transform", TRANSFORM_CROP_HORIZONTAL);
        s.set_double("base_value", -2000.0);
    });
    m.tick(&mut w, 0.016);
    let c = w.item(SCENE, 1).crop;
    assert_eq!((c.left, c.right, c.top), (0, 0, 0));
    edit(&mut w, &mut m, &|s| {
        s.set_int("transform", TRANSFORM_CROP_TOP);
        s.set_double("base_value", 5.0);
        s.set_double("factor", 10.0);
    });
    m.tick(&mut w, 0.016);
    assert_eq!(w.item(SCENE, 1).crop.top, 11, "(int)(10 × 0,6 + 5)");
    // Échelle : les deux axes, en coordonnées du canevas.
    edit(&mut w, &mut m, &|s| {
        s.set_int("transform", TRANSFORM_SCALE);
        s.set_double("base_value", 0.0);
        s.set_double("factor", 2.0);
        s.set_double("threshold", 0.0);
    });
    w.packet(0.5, false);
    let v = level(&m);
    m.tick(&mut w, 0.016);
    let sc = w.item(SCENE, 1).canvas_scale(w.canvas);
    assert!((f64::from(sc.x) - 2.0 * v).abs() < 1e-5 && sc.x == sc.y, "{sc:?}");
    // Dans le groupe ; filtre désactivé : rien ne bouge.
    edit(&mut w, &mut m, &|s| {
        s.set_string("sceneitem", "Dedans");
        s.set_int("transform", TRANSFORM_POS_Y);
    });
    m.tick(&mut w, 0.016);
    assert!((f64::from(w.item(GROUP, 1).absolute_pos(w.canvas).y) - 2.0 * v).abs() < 1e-3);
    m.audio[0].enabled = false;
    w.packet(0.0, false);
    m.tick(&mut w, 0.016);
    assert!((f64::from(w.item(GROUP, 1).absolute_pos(w.canvas).y) - 2.0 * v).abs() < 1e-3, "désactivé");
}

/// Visibilité et activation d'un filtre selon le seuil.
#[test]
fn visibilite_et_filtre_au_seuil() {
    let mic = "00000000-0000-4000-8000-0000000a0b03";
    let (mut w, mut m) =
        with(mic, r#"{"value_action": 2, "scene": "S", "sceneitem": "Img", "threshold_action": 5, "threshold": 30.0}"#);
    w.edit_item(SCENE, 1, &mut |it| it.visible = false);
    w.packet(0.5, false);
    m.tick(&mut w, 0.016);
    assert!(w.item(SCENE, 1).visible, "au-dessus : montré");
    w.packet(0.0, false);
    m.tick(&mut w, 0.016);
    assert!(!w.item(SCENE, 1).visible, "en dessous : caché");
    // Filtre « Couleurs » de « Img » : désactivé au-dessus, activé en dessous.
    let mut s = w.src(mic).filters[0].settings.clone();
    s.set_int("value_action", AUDIO_ACTION_FILTER_ENABLE);
    s.set_string("source", "Img");
    s.set_string("filter", "Couleurs");
    s.set_int("threshold_action", THRESHOLD_ENABLE_UNDER_DISABLE_OVER);
    w.filter_mut(mic, AM).unwrap().settings = s;
    let l = w.list();
    m.sync(&mut w, &l);
    w.packet(0.5, false);
    m.tick(&mut w, 0.016);
    assert!(!w.filter_enabled(IMG, CC));
    w.packet(0.0, false);
    m.tick(&mut w, 0.016);
    assert!(w.filter_enabled(IMG, CC));
    // Aucune action au seuil : rien.
    let mut s = w.src(mic).filters[0].settings.clone();
    s.set_int("threshold_action", THRESHOLD_NONE);
    w.filter_mut(mic, AM).unwrap().settings = s;
    let l = w.list();
    m.sync(&mut w, &l);
    w.packet(0.5, false);
    m.tick(&mut w, 0.016);
    assert!(w.filter_enabled(IMG, CC));
}

/// Réglage : un entier reste entier (tronqué), un réel reste réel, un
/// réglage absent est écrit en réel ; celui d'un filtre aussi.
#[test]
fn reglage_entier_ou_reel() {
    let mic = "00000000-0000-4000-8000-0000000a0b04";
    let (mut w, mut m) =
        with(mic, r#"{"value_action": 1, "source": "Img", "setting": "width", "factor": 100.0, "base_value": 0.5}"#);
    w.packet(0.5, false);
    let v = level(&m);
    m.tick(&mut w, 0.016);
    let s = &w.src(IMG).settings;
    assert_eq!(s.number_type("width"), obs_data::NumberType::Int);
    assert_eq!(s.get_int("width"), (100.0 * v + 0.5) as i64);
    let edit = |w: &mut Fake, m: &mut MoveFilters, f: &dyn Fn(&mut Data)| {
        let mic = w.mic.clone();
        let mut s = w.src(&mic).filters[0].settings.clone();
        f(&mut s);
        w.filter_mut(&mic, AM).unwrap().settings = s;
        let l = w.list();
        m.sync(w, &l);
    };
    // Valeur par défaut entière : écrite en entier.
    edit(&mut w, &mut m, &|s| s.set_string("setting", "height"));
    m.tick(&mut w, 0.016);
    assert_eq!(w.src(IMG).settings.number_type("height"), obs_data::NumberType::Int);
    // Réel, puis absent : réel.
    edit(&mut w, &mut m, &|s| s.set_string("setting", "opacity_x"));
    m.tick(&mut w, 0.016);
    assert_eq!(w.src(IMG).settings.get_double("opacity_x"), 100.0 * v + 0.5);
    edit(&mut w, &mut m, &|s| s.set_string("setting", "nouveau"));
    m.tick(&mut w, 0.016);
    assert_eq!(w.src(IMG).settings.number_type("nouveau"), obs_data::NumberType::Double);
    // Filtre « Couleurs ».
    edit(&mut w, &mut m, &|s| {
        s.set_string("filter", "Couleurs");
        s.set_string("setting", "opacity");
    });
    m.tick(&mut w, 0.016);
    let f = &w.src(IMG).filters[0].settings;
    assert_eq!(f.get_double("opacity"), 100.0 * v + 0.5);
}

fn values(props: &Properties, name: &str) -> Vec<String> {
    props
        .get(name)
        .and_then(|p| p.list())
        .map(|l| {
            l.items
                .iter()
                .map(|i| match &i.value {
                    ListValue::String(Some(s)) => s.to_string(),
                    _ => String::new(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Les listes suivent l'action ; les réglages proposés sont les nombres
/// visibles, groupes ouverts.
#[test]
fn proprietes_selon_l_action() {
    let mut target = Properties::new();
    target.add_int("w", "Largeur", 0, 10, 1);
    target.add_text("t", "Texte", TextType::Default);
    if let Some(p) = target.add_float("cache", "Caché", 0.0, 1.0, 0.1) {
        p.set_visible(false);
    }
    let mut g = Properties::new();
    g.add_float("x", "X", 0.0, 2.0, 0.5);
    target.add_group("grp", "Groupe", GroupType::Normal, g);
    let ctx = AudioMoveCtx {
        canvases: vec!["Main".into()],
        scenes: vec!["G".into(), "S".into()],
        sources: vec!["Img".into(), "Micro".into(), "S".into()],
        canvas_scenes: Some(vec!["S".into()]),
        items: vec!["Img".into(), "G".into()],
        filters: vec!["Couleurs".into()],
        props: Some(target),
    };
    let mut props = audio_move_properties(Some(Arc::new(ctx)));
    let mut s = Data::from_json(r#"{"value_action": 0, "scene": "S"}"#).unwrap();
    audio_move_defaults(&mut s);
    assert_eq!(s.get_double("factor"), 1000.0);
    props.apply_settings(&mut s);
    // Rappels du dernier au premier : l'action remplit les scènes en dernier.
    assert_eq!(values(&props, "scene"), ["G", "S"]);
    assert_eq!(values(&props, "sceneitem"), ["Img", "G"]);
    let shown = |p: &Properties, n: &str| p.get(n).unwrap().visible();
    assert!(shown(&props, "transform") && shown(&props, "base_value") && !shown(&props, "threshold_action"));
    assert!(!shown(&props, "source") && !shown(&props, "setting"));
    props.property_modified("canvas", &mut s);
    assert_eq!(values(&props, "scene"), ["S"]);
    s.set_int("value_action", AUDIO_ACTION_SETTING);
    props.apply_settings(&mut s);
    assert!(shown(&props, "source") && shown(&props, "filter") && shown(&props, "setting"));
    assert!(!shown(&props, "scene") && !shown(&props, "threshold_action"));
    assert_eq!(values(&props, "source"), ["Img", "Micro", "S"]);
    assert_eq!(values(&props, "filter"), ["Couleurs"]);
    assert_eq!(values(&props, "setting"), ["w", "x"]);
    s.set_int("value_action", AUDIO_ACTION_FILTER_ENABLE);
    props.apply_settings(&mut s);
    assert!(shown(&props, "threshold_action") && !shown(&props, "base_value") && !shown(&props, "setting"));
}
