use super::*;
use obs_scene::item::ItemKind;

const SCENE: &str = "00000000-0000-4000-8000-00000000005c";
const GROUP: &str = "00000000-0000-4000-8000-000000000060";
const IMG: &str = "00000000-0000-4000-8000-0000000001a6";
const MIC: &str = "00000000-0000-4000-8000-0000000001b0";
const NESTED: &str = "00000000-0000-4000-8000-0000000001c0";
const MA: &str = "00000000-0000-4000-8000-0000000000a1";
const CC: &str = "00000000-0000-4000-8000-0000000000c1";

/// Scène « S » : « Img » (élément 1), le groupe « G » (élément 2, qui
/// contient « Dedans ») ; « Micro » hors scène. Le filtre « Action » est
/// posé sur la scène, « Couleurs » sur « Img ».
struct Fake {
    canvas: Canvas,
    sources: Vec<Source>,
    items: Vec<(String, SceneItem)>,
}

fn source(json: &str) -> Source {
    Source::from_data(&Data::from_json(json).unwrap())
}

impl Fake {
    fn new(settings: &str) -> Self {
        let canvas = Canvas::new(1920, 1080);
        let item = |json: &str| SceneItem::from_data(&Data::from_json(json).unwrap(), canvas, ItemKind::default());
        let mut img = source(&format!(
            r#"{{"name": "Img", "uuid": "{IMG}", "id": "image_source", "versioned_id": "image_source",
            "settings": {{"file": "a.png", "unload": false}}}}"#
        ));
        img.filters.push(source(&format!(
            r#"{{"name": "Couleurs", "uuid": "{CC}", "id": "color_filter", "versioned_id": "color_filter_v2",
            "enabled": true, "settings": {{"opacity": 1.0}}}}"#
        )));
        let mut scene =
            source(&format!(r#"{{"name": "S", "uuid": "{SCENE}", "id": "scene", "versioned_id": "scene"}}"#));
        scene.filters.push(source(&format!(
            r#"{{"name": "Action", "uuid": "{MA}", "id": "{ACTION_ID}", "versioned_id": "{ACTION_ID}",
            "enabled": false, "settings": {settings}}}"#
        )));
        Self {
            canvas,
            sources: vec![
                scene,
                img,
                source(&format!(r#"{{"name": "G", "uuid": "{GROUP}", "id": "group", "versioned_id": "group"}}"#)),
                source(&format!(
                    r#"{{"name": "Dedans", "uuid": "{NESTED}", "id": "color_source", "versioned_id": "color_source_v3"}}"#
                )),
                source(&format!(
                    r#"{{"name": "Micro", "uuid": "{MIC}", "id": "wasapi_input_capture",
                    "versioned_id": "wasapi_input_capture", "mixers": 1, "muted": false}}"#
                )),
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
        self.src(SCENE).filters.iter().map(|f| (SCENE.to_owned(), f.clone())).collect()
    }

    fn visible(&self, scene: &str, id: i64) -> bool {
        self.items.iter().find(|(s, it)| s == scene && it.id == id).unwrap().1.visible
    }

    fn me(&self) -> &Source {
        &self.src(SCENE).filters[0]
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
    fn scene(&self, scene: &str) -> Option<(Canvas, Vec<(SceneItem, Source)>)> {
        let s = self.sources.iter().find(|s| s.uuid == scene && (s.id == "scene" || s.id == "group"))?;
        let items = self
            .items
            .iter()
            .filter(|(sc, _)| *sc == s.uuid)
            .map(|(_, it)| (it.clone(), self.src(&it.source_uuid).clone()))
            .collect();
        Some((self.canvas, items))
    }
    fn edit_item(&mut self, scene: &str, id: i64, f: &mut dyn FnMut(&mut SceneItem)) {
        for (_, it) in self.items.iter_mut().filter(|(s, it)| s == scene && it.id == id) {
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
    fn set_muted(&mut self, uuid: &str, muted: bool) {
        if let Some(s) = self.src_mut(uuid) {
            s.muted = muted;
        }
    }
    fn set_volume(&mut self, _: &str, _: f32) {}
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
        Some(ValueTarget { id: t.id.clone(), settings: t.settings.clone(), ..Default::default() })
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
    fn mixers(&self, uuid: &str) -> u32 {
        self.src(uuid).mixers
    }
    fn set_mixers(&mut self, uuid: &str, mixers: u32) {
        if let Some(s) = self.src_mut(uuid) {
            s.mixers = mixers;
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

fn ma(m: &MoveFilters) -> &MoveAction {
    match &m.get(MA).unwrap().kind {
        Kind::Action(a) => a,
        _ => panic!("pas une action"),
    }
}

/// Joue les actions en file comme l'application : celles de la
/// collection ici, les autres rendues.
fn run(w: &mut Fake, m: &mut MoveFilters) -> Vec<External> {
    let mut out = Vec::new();
    for q in m.take_actions() {
        let ext = match q {
            Queued::Execute { filter, action } => {
                let r = m.reverse_of(&filter);
                execute(w, &action, r)
            }
            Queued::HotkeyEnd { filter, action } => hotkey_end(&action, m.reverse_of(&filter)),
        };
        out.extend(ext);
    }
    out
}

/// Anciens réglages repris (`frontend_action`, `hotkey` sans action),
/// « custom_duration » suit le type de durée, chaque action ne garde que
/// les noms qui la concernent.
#[test]
fn reglages_repris_et_migration() {
    let (w, m) = with(r#"{"frontend_action": 3, "end_hotkey": "touche", "end_source": "Img", "source": "Img"}"#);
    let s = &w.me().settings;
    assert_eq!((s.get_int("action"), s.get_int("end_action")), (ACTION_FRONTEND, ACTION_SOURCE_HOTKEY));
    assert!(s.has_user_value("custom_duration") && s.get_bool("custom_duration"));
    let a = ma(&m);
    assert_eq!((a.start_action.action, a.start_action.frontend_action), (ACTION_FRONTEND, 3));
    assert_eq!(a.start_action.source_name, None);
    assert_eq!(a.end_action.source_name.as_deref(), Some("Img"));
    assert_eq!(a.end_action.hotkey_name.as_deref(), Some("touche"));
    // Durée de la transition : plus de durée personnalisée.
    let (w, m) = with(r#"{"duration_type": 1}"#);
    assert!(!w.me().settings.get_bool("custom_duration"));
    assert!(!m.get(MA).unwrap().base.custom_duration);
    // Réglage : couleur lue dans « value_color », texte gardé seulement
    // pour un texte ou un chemin.
    let (_, m) = with(
        r#"{"action": 8, "source": "Img", "setting": "c", "setting_type": 7, "value_color": 4278190335,
        "value_int": 5, "value_string": "x", "end_action": 8, "end_setting_type": 4, "end_value_string": "y"}"#,
    );
    let a = ma(&m);
    assert_eq!((a.start_action.value_int, a.start_action.value_string.clone()), (4_278_190_335, None));
    assert_eq!(a.end_action.value_string.as_deref(), Some("y"));
    // Données WebSocket : JSON illisible, rien pour une requête, objet
    // vide pour un événement.
    let (_, m) = with(r#"{"action": 10, "request": "GetVersion", "data": "{oups", "end_action": 11, "end_data": ""}"#);
    let a = ma(&m);
    assert_eq!((a.start_action.request_name.as_deref(), a.start_action.data.clone()), (Some("GetVersion"), None));
    assert_eq!(a.end_action.data, Some(Data::new()));
}

/// Le mouvement cache « Img » au départ et la montre à la fin ; le
/// filtre se désactive ensuite (actif seulement pendant le mouvement).
#[test]
fn visibilite_au_depart_et_a_la_fin() {
    let (mut w, mut m) = with(
        r#"{"duration": 1000, "action": 3, "scene": "S", "sceneitem": "Img", "enable": 1,
        "end_action": 3, "end_scene": "S", "end_sceneitem": "Dedans", "end_enable": 2}"#,
    );
    m.start_hotkey(&mut w, MA);
    assert!(w.filter_enabled(SCENE, MA));
    assert!(m.take_actions().is_empty(), "rien avant le premier passage");
    m.tick(&mut w, 0.1);
    assert!(run(&mut w, &mut m).is_empty());
    assert!(!w.visible(SCENE, 1));
    assert!(w.visible(GROUP, 1));
    m.tick(&mut w, 0.5);
    assert!(m.take_actions().is_empty(), "rien pendant le mouvement");
    m.tick(&mut w, 0.5);
    run(&mut w, &mut m);
    // Fin : l'élément du groupe est basculé (recherche dans les groupes).
    assert!(!w.visible(GROUP, 1));
    assert!(!w.visible(SCENE, 1));
    assert!(!w.filter_enabled(SCENE, MA));
    assert!(!m.get(MA).unwrap().base.moving);
}

/// Activation d'un filtre, sourdine et pistes audio : activer,
/// désactiver ou basculer, rien si l'état est déjà le bon.
#[test]
fn filtre_sourdine_et_pistes() {
    let (mut w, _) = with("{}");
    let act = |action: i64, source: &str, enable: i64| Action {
        action,
        source_name: Some(source.into()),
        filter_name: Some("Couleurs".into()),
        enable,
        ..Default::default()
    };
    assert_eq!(execute(&mut w, &act(ACTION_FILTER_ENABLE, "Img", TOGGLE), false), None);
    assert!(!w.filter_enabled(IMG, CC));
    execute(&mut w, &act(ACTION_FILTER_ENABLE, "Img", DISABLE), false);
    assert!(!w.filter_enabled(IMG, CC));
    execute(&mut w, &act(ACTION_FILTER_ENABLE, "Img", ENABLE), false);
    assert!(w.filter_enabled(IMG, CC));
    execute(&mut w, &act(ACTION_SOURCE_MUTE, "Micro", ENABLE), false);
    assert!(w.src(MIC).muted);
    execute(&mut w, &act(ACTION_SOURCE_MUTE, "Micro", TOGGLE), false);
    assert!(!w.src(MIC).muted);
    let track = |t: i64, enable: i64| Action { audio_track: t, ..act(ACTION_SOURCE_AUDIO_TRACK, "Micro", enable) };
    execute(&mut w, &track(2, TOGGLE), false);
    assert_eq!(w.src(MIC).mixers, 0b11);
    execute(&mut w, &track(1, DISABLE), false);
    assert_eq!(w.src(MIC).mixers, 0b10);
    execute(&mut w, &track(-1, ENABLE), false);
    assert_eq!(w.src(MIC).mixers, 0x3f);
    execute(&mut w, &track(-1, TOGGLE), false);
    assert_eq!(w.src(MIC).mixers, 0);
    execute(&mut w, &track(0, ENABLE), false);
    assert_eq!(w.src(MIC).mixers, 0, "piste « Aucune » : rien");
    // Source introuvable : rien.
    assert_eq!(execute(&mut w, &act(ACTION_SOURCE_MUTE, "Absente", ENABLE), false), None);
}

/// Réglage de la source ou du filtre nommé (la source si le filtre
/// n'existe pas) ; un bouton est rendu à l'application.
#[test]
fn reglage_de_la_source_ou_du_filtre() {
    let (mut w, _) = with("{}");
    let set = |filter: &str, name: &str, ty: i64| Action {
        action: ACTION_SETTING,
        source_name: Some("Img".into()),
        filter_name: Some(filter.into()),
        setting_name: Some(name.into()),
        setting_type: ty,
        value_int: 7,
        value_float: 0.25,
        value_string: Some("b.png".into()),
        enable: TOGGLE,
        ..Default::default()
    };
    execute(&mut w, &set("Couleurs", "opacity", PROP_FLOAT), false);
    assert_eq!(w.src(IMG).filters[0].settings.get_double("opacity"), 0.25);
    execute(&mut w, &set("", "file", PROP_TEXT), false);
    assert_eq!(w.src(IMG).settings.get_string("file"), "b.png");
    execute(&mut w, &set("Inconnu", "unload", PROP_BOOL), false);
    assert!(w.src(IMG).settings.get_bool("unload"), "filtre absent : la source");
    execute(&mut w, &set("", "unload", PROP_BOOL), false);
    assert!(!w.src(IMG).settings.get_bool("unload"));
    execute(&mut w, &set("", "n", PROP_COLOR_ALPHA), false);
    assert_eq!(w.src(IMG).settings.get_int("n"), 7);
    assert_eq!(
        execute(&mut w, &set("Couleurs", "reset", PROP_BUTTON), false),
        Some(External::Button { source: IMG.into(), filter: Some(CC.into()), name: "reset".into() })
    );
}

/// Raccourcis, actions de l'interface et obs-websocket sont rendus à
/// l'application ; le raccourci de départ est relâché à la fin, avant
/// l'action de fin.
#[test]
fn actions_rendues_a_l_application() {
    let (mut w, mut m) = with(
        r#"{"duration": 100, "action": 2, "source": "Img", "hotkey": "Glisser",
        "end_action": 1, "end_frontend_action": 14}"#,
    );
    m.start_hotkey(&mut w, MA);
    m.tick(&mut w, 0.05);
    let hk = |pressed| External::Hotkey { source: Some("Img".into()), name: "Glisser".into(), pressed };
    assert_eq!(run(&mut w, &mut m), [hk(true)]);
    m.tick(&mut w, 0.1);
    assert_eq!(run(&mut w, &mut m), [hk(false), External::Frontend(14)]);
    let a = |action: i64| Action { action, ..Default::default() };
    assert_eq!(execute(&mut w, &Action { frontend_action: 15, ..a(ACTION_FRONTEND) }, false), None);
    assert_eq!(execute(&mut w, &Action { hotkey_name: Some(String::new()), ..a(ACTION_FRONTEND_HOTKEY) }, false), None);
    assert_eq!(
        execute(&mut w, &Action { hotkey_name: Some("OBSBasic.Screenshot".into()), ..a(ACTION_FRONTEND_HOTKEY) }, true),
        Some(External::Hotkey { source: None, name: "OBSBasic.Screenshot".into(), pressed: false })
    );
    let data = Data::from_json(r#"{"x": 1}"#).ok();
    assert_eq!(
        execute(
            &mut w,
            &Action { event_name: Some("Fin".into()), data: data.clone(), ..a(ACTION_WEBSOCKET_EVENT) },
            false
        ),
        Some(External::Event { name: "Fin".into(), data })
    );
}

/// Durée infinie : le mouvement dure tant que le filtre est activé ;
/// le désactiver lance l'action de fin.
#[test]
fn duree_infinie() {
    let (mut w, mut m) = with(
        r#"{"duration_type": 2, "action": 6, "source": "Micro", "enable": 0,
        "end_action": 6, "end_source": "Micro", "end_enable": 1}"#,
    );
    w.set_filter_enabled(SCENE, MA, true);
    m.tick(&mut w, 0.02);
    run(&mut w, &mut m);
    assert!(w.src(MIC).muted);
    for _ in 0..50 {
        m.tick(&mut w, 1.0);
    }
    assert!(run(&mut w, &mut m).is_empty());
    assert!(m.get(MA).unwrap().base.moving, "toujours en mouvement");
    w.set_filter_enabled(SCENE, MA, false);
    m.tick(&mut w, 0.02);
    run(&mut w, &mut m);
    assert!(!w.src(MIC).muted);
    assert!(!m.get(MA).unwrap().base.moving);
}

/// Paquet UDP : hôte, port et texte, ou « move-action » par défaut.
#[test]
fn paquet_udp() {
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
    let port = sock.local_addr().unwrap().port();
    let (mut w, _) = with("{}");
    let udp = |packet: &str| Action {
        action: ACTION_UDP_PACKET,
        udp_host: Some("localhost".into()),
        udp_port: i32::from(port),
        udp_packet: Some(packet.into()),
        ..Default::default()
    };
    let mut buf = [0u8; 64];
    assert_eq!(execute(&mut w, &udp("bonjour"), false), None);
    let n = sock.recv(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"bonjour");
    execute(&mut w, &udp(""), false);
    let n = sock.recv(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"move-action");
}

/// Un renommage suit les noms qu'utilise chaque action, pas les autres.
#[test]
fn renommage() {
    let mut s = Data::from_json(
        r#"{"action": 3, "scene": "S", "sceneitem": "Img", "source": "Img",
        "end_action": 6, "end_source": "Img", "end_scene": "Img"}"#,
    )
    .unwrap();
    assert!(rename_in_settings(&mut s, "Img", "Photo"));
    assert_eq!(s.get_string("sceneitem"), "Photo");
    assert_eq!(s.get_string("source"), "Img", "pas utilisée par la visibilité");
    assert_eq!(s.get_string("end_source"), "Photo");
    assert_eq!(s.get_string("end_scene"), "Img", "pas utilisée par la sourdine");
    assert!(!rename_in_settings(&mut s, "Autre", "X"));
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

/// Les listes suivent l'action choisie et ce que désignent ses réglages.
#[test]
fn proprietes_selon_l_action() {
    let mut target = Properties::new();
    if let Some(p) = target.add_list("mode", "Mode", ComboType::List, ComboFormat::Int) {
        p.list_add_int("a", 4);
        p.list_add_int("b", -2);
    }
    target.add_text("info", "Info", TextType::Info);
    let mut g = Properties::new();
    g.add_float("x", "X", 0.0, 2.0, 0.5);
    target.add_group("grp", "Groupe", GroupType::Checkable, g);
    let side = ActionSide {
        canvas_scenes: Some(vec!["S".into(), "S2".into()]),
        items: vec!["Img".into(), String::new()],
        source: true,
        filters: vec!["Couleurs".into()],
        props: Some(target),
        hotkeys: vec![("Lecture".into(), "play".into())],
    };
    let ctx = ActionCtx {
        canvases: vec!["Main".into()],
        scenes: vec!["G".into(), "S".into()],
        sources: vec!["Img".into(), "Micro".into(), "S".into()],
        global_hotkeys: vec![("Capture".into(), "OBSBasic.Screenshot".into())],
        start: side.clone(),
        end: side,
    };
    let mut props = action_properties(&["Action".into()], Some(Arc::new(ctx)));
    let mut s =
        Data::from_json(r#"{"action": 3, "canvas": "Main", "end_action": 8, "end_source": "Img", "end_setting": "x"}"#)
            .unwrap();
    action_defaults(&mut s);
    props.apply_settings(&mut s);
    assert_eq!(strings(&props, "canvas"), ["Main"]);
    // Rappels du dernier au premier : le canevas remplit les scènes, puis
    // l'action les remplace par les scènes et groupes rangés.
    assert_eq!(strings(&props, "scene"), ["G", "S"]);
    props.property_modified("canvas", &mut s);
    assert_eq!(strings(&props, "scene"), ["S", "S2"], "canevas choisi ensuite");
    assert_eq!(strings(&props, "sceneitem"), ["Img"]);
    assert!(props.get("sceneitem").unwrap().visible() && !props.get("source").unwrap().visible());
    assert!(props.get("enable").unwrap().visible());
    // Fin : réglage d'un filtre ; liste du premier niveau seulement.
    assert_eq!(strings(&props, "end_filter"), ["", "Couleurs"]);
    assert_eq!(strings(&props, "end_setting"), ["mode", "info", "grp"]);
    assert_eq!(strings(&props, "end_source"), ["Img", "Micro", "S"]);
    // « x » est dans un groupe : trouvé (`obs_properties_get`), flottant.
    assert_eq!(s.get_int("end_setting_type"), PROP_FLOAT);
    let vd = props.get("end_value_double").unwrap();
    assert!(vd.visible() && !props.get("end_value_int").unwrap().visible());
    assert_eq!(vd.float().map(|f| (f.min, f.max, f.step)), Some((0.0, 2.0, 0.5)));
    // Départ : réglage d'une liste d'entiers, bornée par ses éléments ;
    // liste des réglages dans les groupes, sans texte d'information.
    s.set_int("action", ACTION_SETTING);
    s.set_string("source", "Img");
    s.set_string("setting", "mode");
    props.apply_settings(&mut s);
    assert_eq!(strings(&props, "setting"), ["mode", "grp", "x"]);
    assert_eq!(s.get_int("setting_type"), PROP_INT);
    let vi = props.get("value_int").unwrap();
    assert!(vi.visible());
    assert_eq!(vi.int().map(|d| (d.min, d.max, d.step)), Some((-2, 4, 1)));
    // Raccourcis : de la source, ou de l'interface.
    s.set_int("action", ACTION_SOURCE_HOTKEY);
    props.apply_settings(&mut s);
    assert_eq!(strings(&props, "hotkey"), ["", "play"]);
    s.set_int("action", ACTION_FRONTEND_HOTKEY);
    props.apply_settings(&mut s);
    assert_eq!(strings(&props, "hotkey"), ["", "OBSBasic.Screenshot"]);
    assert!(props.get("hotkey").unwrap().visible() && !props.get("source").unwrap().visible());
    // Durée : grisée hors durée personnalisée.
    assert!(props.get("duration").unwrap().enabled());
    s.set_int("duration_type", i64::from(DURATION_INFINITE));
    props.apply_settings(&mut s);
    assert!(!props.get("duration").unwrap().enabled());
    // Déclencheurs sans ceux de la source ; bouton « Démarrer ».
    let trig = props.get("start_trigger").and_then(|p| p.list()).unwrap();
    assert!(!trig.items.iter().any(|i| i.value == ListValue::Int(i64::from(TRIGGER_SOURCE_SHOW))));
    assert!(props.get("move_filter_start").is_some() && props.get("start_delay").is_none());
}
