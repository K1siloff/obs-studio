use super::*;
use obs_properties::ListValue;
use std::collections::HashMap;

const CAM: &str = "00000000-0000-4000-8000-0000000d0ca1";
const F: &str = "00000000-0000-4000-8000-0000000d0f01";
const DEVICE: &str = "Webcam d'essai:\\\\?\\usb#22essai";

/// Caméra d'essai : panoramique (0), zoom (3) ; contraste (1) et gain (9)
/// des propriétés vidéo ; la rotation (2) a une plage mais refuse `Get`.
#[derive(Default)]
struct FakeCam {
    values: Mutex<HashMap<(Iface, i32), i32>>,
    sets: Mutex<Vec<(Iface, i32, i32, i32)>>,
}

impl FakeCam {
    fn new() -> Arc<Self> {
        let c = Self::default();
        let mut v = c.values.lock().unwrap();
        v.insert((Iface::Camera, 0), 0);
        v.insert((Iface::Camera, 3), 100);
        v.insert((Iface::ProcAmp, 1), 30);
        v.insert((Iface::ProcAmp, 9), 4);
        drop(v);
        Arc::new(c)
    }

    fn value(&self, iface: Iface, p: i32) -> i32 {
        self.values.lock().unwrap()[&(iface, p)]
    }

    fn sets(&self) -> Vec<(Iface, i32, i32, i32)> {
        std::mem::take(&mut self.sets.lock().unwrap())
    }
}

impl Camera for FakeCam {
    fn has(&self, _: Iface) -> bool {
        true
    }
    fn get(&self, iface: Iface, prop: i32) -> Option<(i32, i32)> {
        // Drapeau « manuel » (2) rendu à `Set`.
        self.values.lock().unwrap().get(&(iface, prop)).map(|&v| (v, 2))
    }
    fn range(&self, iface: Iface, prop: i32) -> Option<Range> {
        let r = |min, max, delta| Some(Range { min, max, delta, default: 0, caps: 3 });
        match (iface, prop) {
            (Iface::Camera, 0) => r(-180, 180, 1),
            (Iface::Camera, 2) => r(-90, 90, 1),
            (Iface::Camera, 3) => r(100, 500, 10),
            (Iface::ProcAmp, 1) => r(0, 100, 1),
            (Iface::ProcAmp, 9) => r(0, 16, 1),
            _ => None,
        }
    }
    fn set(&self, iface: Iface, prop: i32, value: i32, flags: i32) {
        self.values.lock().unwrap().insert((iface, prop), value);
        self.sets.lock().unwrap().push((iface, prop, value, flags));
    }
}

/// La source « Cam » et son filtre ; `opened` : périphériques ouverts.
struct Fake {
    cam: Source,
    camera: Arc<FakeCam>,
    opened: Vec<String>,
}

fn source(json: &str) -> Source {
    Source::from_data(&Data::from_json(json).unwrap())
}

impl Fake {
    fn new(settings: &str) -> Self {
        let mut cam = source(&format!(
            r#"{{"name": "Cam", "uuid": "{CAM}", "id": "dshow_input", "versioned_id": "dshow_input"}}"#
        ));
        cam.filters.push(source(&format!(
            r#"{{"name": "Zoomer", "uuid": "{F}", "id": "{DIRECTSHOW_ID}", "versioned_id": "{DIRECTSHOW_ID}",
            "enabled": false, "settings": {settings}}}"#
        )));
        Self { cam, camera: FakeCam::new(), opened: Vec::new() }
    }

    fn list(&self) -> Vec<(String, Source)> {
        self.cam.filters.iter().map(|f| (CAM.to_owned(), f.clone())).collect()
    }

    fn settings(&self) -> Data {
        self.cam.filters[0].settings.clone()
    }
}

impl World for Fake {
    fn transition_duration(&self) -> u64 {
        300
    }
    fn filter_enabled(&self, _: &str, filter: &str) -> bool {
        self.cam.filters.iter().any(|f| f.uuid == filter && f.enabled)
    }
    fn set_filter_enabled(&mut self, _: &str, filter: &str, on: bool) {
        for f in self.cam.filters.iter_mut().filter(|f| f.uuid == filter) {
            f.enabled = on;
        }
    }
    fn set_filter_settings(&mut self, _: &str, filter: &str, settings: &Data) {
        for f in self.cam.filters.iter_mut().filter(|f| f.uuid == filter) {
            f.settings = settings.clone();
        }
    }
    fn filters(&self, _: &str) -> Vec<(String, String, String)> {
        self.cam.filters.iter().map(|f| (f.uuid.clone(), f.name.clone(), f.id.clone())).collect()
    }
    fn scene(&self, _: &str) -> Option<(Canvas, Vec<(SceneItem, Source)>)> {
        None
    }
    fn edit_item(&mut self, _: &str, _: i64, _: &mut dyn FnMut(&mut SceneItem)) {}
    fn set_visible(&mut self, _: &str, _: i64, _: bool) {}
    fn set_order(&mut self, _: &str, _: i64, _: Order) {}
    fn source(&self, uuid: &str) -> Option<Source> {
        (uuid == CAM).then(|| self.cam.clone())
    }
    fn source_named(&self, name: &str) -> Option<Source> {
        (name == "Cam").then(|| self.cam.clone())
    }
    fn set_muted(&mut self, _: &str, _: bool) {}
    fn set_volume(&mut self, _: &str, _: f32) {}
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
    fn open_camera(&mut self, device: &str) -> Option<Arc<dyn Camera>> {
        self.opened.push(device.to_owned());
        (device == DEVICE).then(|| self.camera.clone() as Arc<dyn Camera>)
    }
}

fn with(settings: &str) -> (Fake, MoveFilters) {
    let mut w = Fake::new(settings);
    let mut m = MoveFilters::default();
    let l = w.list();
    m.sync(&mut w, &l);
    (w, m)
}

fn json(rest: &str) -> String {
    let device = DEVICE.replace('\\', "\\\\");
    format!(r#"{{"device": "{device}", "custom_duration": true, "duration": 1000, "easing_match": 0, {rest}}}"#)
}

/// Un réglage glisse vers la valeur choisie, chaque image ; les drapeaux lus
/// sont rendus à `Set` ; le périphérique n'est ouvert qu'une fois.
#[test]
fn un_reglage_glisse_vers_la_valeur() {
    let (mut w, mut m) = with(&json(r#""setting_name": "camera_control_3", "setting_int": 200"#));
    assert_eq!(w.opened, [DEVICE]);
    m.click(&mut w, F, "move_filter_start");
    // Départ : valeur de départ, rien à écrire.
    assert_eq!(w.camera.sets(), []);
    m.tick(&mut w, 0.5);
    assert_eq!(w.camera.sets(), [(Iface::Camera, 3, 150, 2)]);
    m.tick(&mut w, 0.25);
    assert_eq!(w.camera.value(Iface::Camera, 3), 175);
    m.tick(&mut w, 0.25);
    assert_eq!(w.camera.value(Iface::Camera, 3), 200);
    assert!(!m.get(F).unwrap().base.moving);
    w.camera.sets();
    m.tick(&mut w, 0.5);
    assert_eq!(w.camera.sets(), [], "plus rien une fois arrivé");
    // Réglages relus sans changer de périphérique : pas de réouverture.
    let l = w.list();
    m.sync(&mut w, &l);
    assert_eq!(w.opened, [DEVICE]);
}

/// « Ajouter » : la valeur ajoutée, bornée par la plage ; « Aléatoire » :
/// une valeur entre les deux bornes ; propriétés vidéo par leur nom.
#[test]
fn ajouter_et_hasard() {
    let (mut w, mut m) =
        with(&json(r#""move_value_type": 3, "setting_name": "camera_control_3", "setting_int": 1000"#));
    m.click(&mut w, F, "move_filter_start");
    m.tick(&mut w, 1.0);
    assert_eq!(w.camera.value(Iface::Camera, 3), 500, "borné au maximum");

    let (mut w, mut m) = with(&json(
        r#""move_value_type": 2, "setting_name": "video_proc_amp_9", "setting_int_min": 10, "setting_int_max": 14"#,
    ));
    m.click(&mut w, F, "move_filter_start");
    m.tick(&mut w, 1.0);
    let v = w.camera.value(Iface::ProcAmp, 9);
    assert!((10..14).contains(&v), "{v}");
}

/// Plusieurs réglages : les cochés que la caméra sait lire, chacun depuis
/// sa valeur au départ.
#[test]
fn plusieurs_reglages() {
    let (mut w, mut m) = with(&json(
        r#""move_value_type": 1, "camera_control_0_enabled": true, "camera_control_0": 50,
        "camera_control_2_enabled": true, "camera_control_2": 10,
        "video_proc_amp_1_enabled": true, "video_proc_amp_1": 10, "video_proc_amp_9": 0"#,
    ));
    match &m.get(F).unwrap().kind {
        Kind::DirectShow(d) => {
            assert_eq!(d.props[0].keys().copied().collect::<Vec<_>>(), [0], "la rotation ne se lit pas");
            assert_eq!(d.props[1].keys().copied().collect::<Vec<_>>(), [1]);
        }
        _ => unreachable!(),
    }
    // La valeur change avant le départ : reprise au départ.
    w.camera.set(Iface::ProcAmp, 1, 40, 2);
    w.camera.sets();
    m.click(&mut w, F, "move_filter_start");
    m.tick(&mut w, 0.5);
    assert_eq!((w.camera.value(Iface::Camera, 0), w.camera.value(Iface::ProcAmp, 1)), (25, 25));
    assert_eq!(w.camera.value(Iface::ProcAmp, 9), 4, "gain non coché");
    m.tick(&mut w, 0.5);
    assert_eq!((w.camera.value(Iface::Camera, 0), w.camera.value(Iface::ProcAmp, 1)), (50, 10));
}

/// Le fil du module part du temps écoulé, délai compris : pendant le délai
/// de départ, la valeur va au-delà du départ (temps négatif) ; arrêté par
/// un déclencheur, la valeur finale est posée.
#[test]
fn delai_et_arret() {
    let (mut w, mut m) = with(&json(r#""setting_name": "camera_control_3", "setting_int": 200, "start_delay": 500"#));
    m.click(&mut w, F, "move_filter_start");
    // t = (0 − 500) / 1000 = −0,5 : 1,5 × 100 − 0,5 × 200.
    assert_eq!(w.camera.value(Iface::Camera, 3), 50);
    m.tick(&mut w, 0.25);
    assert_eq!(w.camera.value(Iface::Camera, 3), 75);
    m.tick(&mut w, 0.75);
    assert_eq!(w.camera.value(Iface::Camera, 3), 150);
    let i = m.idx(F).unwrap();
    m.stop(&mut w, i);
    m.tick(&mut w, 0.01);
    assert_eq!(w.camera.value(Iface::Camera, 3), 200);
}

/// Conversions de la CRT : `sscanf("%i")` et la troncature d'un réel hors
/// des entiers.
#[test]
fn conversions_du_module() {
    assert_eq!(scan_prop("camera_control_3", Iface::Camera), Some(3));
    assert_eq!(scan_prop("camera_control_0x1f", Iface::Camera), Some(31));
    assert_eq!(scan_prop("camera_control_010", Iface::Camera), Some(8));
    assert_eq!(scan_prop("camera_control_-2", Iface::Camera), Some(-2));
    assert_eq!(scan_prop("camera_control_0", Iface::Camera), Some(0));
    assert_eq!(scan_prop("video_proc_amp_3", Iface::Camera), None);
    assert_eq!(scan_prop("camera_control_", Iface::Camera), None);
    assert_eq!(scan_prop("video_proc_amp_7x", Iface::ProcAmp), Some(7));
    assert_eq!((to_long(f32::NAN), to_long(f32::INFINITY), to_long(-1.9)), (0, 0, -1));
    assert_eq!(lerp(100, 200, 0.25), 125);
}

/// « Lire la valeur » : chaque réglage lisible écrit dans les réglages,
/// la valeur et les bornes du réglage choisi pour le hasard.
#[test]
fn lire_la_valeur() {
    let (mut w, mut m) = with(&json(r#""move_value_type": 2, "setting_name": "camera_control_3""#));
    m.click(&mut w, F, "value_get");
    let s = w.settings();
    assert_eq!((s.get_int("setting_int"), s.get_int("setting_int_min"), s.get_int("setting_int_max")), (100, 100, 500));
    assert_eq!(
        (s.get_int("camera_control_0"), s.get_int("video_proc_amp_1"), s.get_int("video_proc_amp_9")),
        (0, 30, 4)
    );
    assert!(!s.has_user_value("camera_control_2"));
}

fn strings(props: &Properties, name: &str) -> Vec<(String, String)> {
    props
        .get(name)
        .and_then(|p| p.list())
        .map(|l| {
            l.items
                .iter()
                .filter_map(|i| match &i.value {
                    ListValue::String(Some(v)) => {
                        Some((i.name.as_deref().unwrap_or_default().to_owned(), v.to_string()))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn limits(p: &obs_properties::Property) -> Option<(i32, i32, i32)> {
    p.int().map(|i| (i.min, i.max, i.step))
}

fn ctx(camera: Arc<FakeCam>, device: Option<&str>, move_value_type: i64) -> Arc<DirectshowCtx> {
    let c = camera.clone();
    Arc::new(DirectshowCtx {
        devices: vec![("Webcam d'essai".into(), DEVICE.into())],
        moves: vec!["Zoomer".into()],
        state: Arc::new(Mutex::new(DsState {
            device: device.map(str::to_owned),
            move_value_type,
            camera: device.map(|_| camera as Arc<dyn Camera>),
        })),
        open: Arc::new(move |d| (d == DEVICE).then(|| c.clone() as Arc<dyn Camera>)),
    })
}

/// Propriétés : les périphériques ; un réglage : la liste des réglages que
/// la caméra annonce, les bornes du réglage choisi ; plusieurs réglages :
/// un groupe à cocher par réglage ; sans périphérique, rien.
#[test]
fn proprietes() {
    let cam = FakeCam::new();
    let mut p = directshow_properties(Some(ctx(cam.clone(), None, 0)));
    assert_eq!(strings(&p, "device"), [("Webcam d'essai".to_owned(), DEVICE.to_owned())]);
    assert!(p.get("move_filter_start").is_some() && p.get("value_get").is_some());
    let mut s = Data::from_json(&json(r#""move_value_type": 3, "setting_name": "camera_control_3""#)).unwrap();
    assert!(p.property_modified("device", &mut s));
    let names = strings(&p, "setting_name");
    assert_eq!(
        names.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        [
            "Contrôle de la caméra Panoramique",
            "Contrôle de la caméra Rotation",
            "Contrôle de la caméra Zoom",
            "Propriétés vidéo Contraste",
            "Propriétés vidéo Gain"
        ]
    );
    assert_eq!(names[2].1, "camera_control_3");
    let int = p.get("setting_int").unwrap();
    assert!(int.visible() && !p.get("setting_int_min").unwrap().visible());
    assert_eq!(limits(int), Some((-400, 400, 10)), "« Ajouter » : ± la plage");
    assert!(!p.get("camcontrol_group").unwrap().visible());
    // Rien de changé : rien à refaire.
    assert!(!p.property_modified("setting_name", &mut s));

    let mut p = directshow_properties(Some(ctx(cam.clone(), Some(DEVICE), 0)));
    s.set_int("move_value_type", 1);
    assert!(p.property_modified("move_value_type", &mut s));
    assert!(!p.get("setting_name").unwrap().visible());
    let g = p.get("camcontrol_group").unwrap();
    assert!(g.visible());
    let inner: Vec<&str> = g.group_content().unwrap().iter().map(|x| x.name()).collect();
    assert_eq!(inner, ["camera_control_0_enabled", "camera_control_2_enabled", "camera_control_3_enabled"]);
    let zoom = p.get("camera_control_3").unwrap();
    assert_eq!((zoom.description(), limits(zoom)), (Some("Zoom"), Some((100, 500, 10))));
    assert!(p.get("video_proc_amp_9_enabled").is_some());

    // Sans périphérique : groupes cachés.
    s.set_string("device", "");
    assert!(p.property_modified("device", &mut s));
    assert!(!p.get("camcontrol_group").unwrap().visible() && !p.get("procamp_group").unwrap().visible());
}

#[test]
fn valeurs_par_defaut() {
    let mut s = Data::new();
    directshow_defaults(&mut s);
    assert!(s.get_bool("enabled_match_moving"));
    assert_eq!(s.get_int("duration"), 300);
}
