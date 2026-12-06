use super::super::value_fmt::*;
use super::*;

const SRC: &str = "00000000-0000-4000-8000-0000000000c0";
const MV: &str = "00000000-0000-4000-8000-0000000000a1";
const CC: &str = "00000000-0000-4000-8000-0000000000a2";

fn source(json: &str) -> Source {
    Source::from_data(&Data::from_json(json).unwrap())
}

/// Une source (couleur ou texte) avec ses filtres ; les cibles sont lues
/// comme dans l'application (`move_filter_app::value_target`).
struct Fake {
    src: Source,
}

impl Fake {
    fn new(id: &str, versioned: &str, settings: &str) -> Self {
        Self {
            src: source(&format!(
                r#"{{"name": "Cible", "uuid": "{SRC}", "id": "{id}", "versioned_id": "{versioned}",
                "volume": 1.0, "balance": 0.5, "settings": {settings}}}"#
            )),
        }
    }

    fn add(&mut self, uuid: &str, name: &str, id: &str, versioned: &str, enabled: bool, settings: &str) {
        self.src.filters.push(source(&format!(
            r#"{{"name": "{name}", "uuid": "{uuid}", "id": "{id}", "versioned_id": "{versioned}",
            "enabled": {enabled}, "settings": {settings}}}"#
        )));
    }

    fn add_value(&mut self, settings: &str) {
        self.add(MV, "Valeur", VALUE_ID, VALUE_ID, false, settings);
    }

    fn list(&self) -> Vec<(String, Source)> {
        self.src.filters.iter().map(|f| (SRC.to_owned(), f.clone())).collect()
    }

    fn filter(&self, uuid: &str) -> &Source {
        self.src.filters.iter().find(|f| f.uuid == uuid).unwrap()
    }
}

impl World for Fake {
    fn transition_duration(&self) -> u64 {
        300
    }
    fn filter_enabled(&self, _: &str, filter: &str) -> bool {
        self.src.filters.iter().any(|f| f.uuid == filter && f.enabled)
    }
    fn set_filter_enabled(&mut self, _: &str, filter: &str, on: bool) {
        for f in self.src.filters.iter_mut().filter(|f| f.uuid == filter) {
            f.enabled = on;
        }
    }
    fn set_filter_settings(&mut self, _: &str, filter: &str, settings: &Data) {
        for f in self.src.filters.iter_mut().filter(|f| f.uuid == filter) {
            f.settings = settings.clone();
        }
    }
    fn filters(&self, source: &str) -> Vec<(String, String, String)> {
        if source != SRC {
            return Vec::new();
        }
        self.src.filters.iter().map(|f| (f.uuid.clone(), f.name.clone(), f.id.clone())).collect()
    }
    fn scene(&self, _: &str) -> Option<(Canvas, Vec<(SceneItem, Source)>)> {
        None
    }
    fn edit_item(&mut self, _: &str, _: i64, _: &mut dyn FnMut(&mut SceneItem)) {}
    fn set_visible(&mut self, _: &str, _: i64, _: bool) {}
    fn set_order(&mut self, _: &str, _: i64, _: Order) {}
    fn source(&self, uuid: &str) -> Option<Source> {
        (uuid == SRC).then(|| self.src.clone())
    }
    fn source_named(&self, name: &str) -> Option<Source> {
        (name == self.src.name).then(|| self.src.clone())
    }
    fn set_muted(&mut self, _: &str, muted: bool) {
        self.src.muted = muted;
    }
    fn set_volume(&mut self, _: &str, volume: f32) {
        self.src.volume = volume;
    }
    fn media_state(&self, _: &str) -> MediaState {
        MediaState::default()
    }
    fn media_duration(&self, _: &str) -> i64 {
        0
    }
    fn media(&mut self, _: &str, _: MediaCmd) {}
    fn value_target(&self, parent: &str, filter: Option<&str>, props: bool) -> Option<ValueTarget> {
        if parent != SRC {
            return None;
        }
        let f = match filter {
            Some(u) => Some(self.src.filters.iter().find(|x| x.uuid == u)?),
            None => None,
        };
        Some(crate::move_filter_app::value_target(&self.src, f, (1920, 1080), props))
    }
    fn edit_value_target(&mut self, _: &str, filter: Option<&str>, f: &mut dyn FnMut(&mut Data)) {
        match filter {
            Some(u) => {
                for x in self.src.filters.iter_mut().filter(|x| x.uuid == u) {
                    f(&mut x.settings);
                }
            }
            None => f(&mut self.src.settings),
        }
    }
    fn set_balance(&mut self, _: &str, balance: f32) {
        self.src.balance = balance;
    }
    fn mixers(&self, _: &str) -> u32 {
        0
    }
    fn set_mixers(&mut self, _: &str, _: u32) {}
}

/// Filtres suivis, puis « Démarrer » cliqué.
fn started(w: &mut Fake) -> MoveFilters {
    let mut m = MoveFilters::default();
    let l = w.list();
    m.sync(w, &l);
    m.click(w, MV, "move_filter_start");
    m
}

/// Réglages communs : une seconde, sans accélération.
const LINEAR: &str = r#""duration": 1000, "easing_match": 0"#;

#[test]
fn printf_comme_la_crt() {
    assert_eq!(printf_double("%f", 1.5), "1.500000");
    assert_eq!(printf_double("%.2f", 1.23456), "1.23");
    assert_eq!(printf_double("%08.3f", -3.5), "-003.500");
    assert_eq!(printf_double("%-6.1f|", 2.25), "2.2   |");
    assert_eq!(printf_double("%+.0f", 2.5), "+2");
    assert_eq!(printf_double("%e", 12345.678), "1.234568e+04");
    assert_eq!(printf_double("%E", 0.0), "0.000000E+00");
    assert_eq!(printf_double("%g", 0.0001), "0.0001");
    assert_eq!(printf_double("%g", 0.00001), "1e-05");
    assert_eq!(printf_double("%#g", 1.0), "1.00000");
    assert_eq!(printf_double("%a", 1.0), "0x1.0000000000000p+0");
    assert_eq!(printf_double("%.1a", 1.0), "0x1.0p+0");
    assert_eq!(printf_double("Score : %5.1f pts, 100%%", 42.25), "Score :  42.2 pts, 100%");
    assert_eq!(printf_double("%f", f64::INFINITY), "inf");
    // NaN « indéterminé » de la division 0/0 sur x86 : signe posé.
    assert_eq!(printf_double("%f", f64::from_bits(0xFFF8_0000_0000_0000)), "-nan(ind)");
    assert_eq!(printf_double("%F", f64::NAN), "NAN");
    // Sous Windows x64, l'entier lit les bits du réel.
    assert_eq!(printf_double("%d", 1.0), "0");
    assert_eq!(printf_double("%lld", 1.0), "4607182418800017408");
    assert_eq!(printf_double("%llx", 2.0), "4000000000000000");
    assert_eq!(printf_double("%.2f %.2f", 1.0), "1.00 0.00");
    assert_eq!(printf_double(&"x".repeat(300), 0.0).len(), 255);
}

#[test]
fn sscanf_et_lecture_du_texte() {
    assert_eq!(sscanf_double("  3.5", "%lf"), 3.5);
    assert_eq!(sscanf_double("Valeur 7", "Valeur %lf"), 7.0);
    assert_eq!(sscanf_double("Autre 7", "Valeur %lf"), 0.0);
    // `%f` n'écrit qu'un `float` dans le `double` : ses bits restent bas.
    assert_eq!(sscanf_double("5", "%f").to_bits(), u64::from(5.0f32.to_bits()));
    assert_eq!(sscanf_double("12", "%d").to_bits(), 12);
    assert_eq!(sscanf_double("x", "%lf"), 0.0);

    assert_eq!(parse_text(FORMAT_FLOAT, "%.2f", "12.50"), 12.5);
    assert_eq!(parse_text(FORMAT_FLOAT, "Score : %.1f", "Score : 8.5"), 8.5);
    assert_eq!(parse_text(FORMAT_FLOAT, "%f", "5").to_bits(), u64::from(5.0f32.to_bits()));
    assert_eq!(parse_text(FORMAT_TIME, "%X", "01:02:03"), 3723.0);
    assert_eq!(parse_text(FORMAT_TIME, "Fin %H:%M", "Fin 02:30"), 9000.0);
    assert_eq!(parse_text(FORMAT_TIME, "%M:%S", "02:05"), 125.0);
    assert_eq!(parse_text(FORMAT_TIME, "%S s", "42 s"), 42.0);
    assert_eq!(parse_text(FORMAT_DECIMALS, "", "42.5abc"), 42.5);
}

#[test]
fn texte_selon_le_format() {
    assert_eq!(format_text(FORMAT_TIME, "%X", 0, 3723.0), "01:02:03");
    assert_eq!(format_text(FORMAT_TIME, "%H:%M", 0, 9000.9), "02:30");
    assert_eq!(format_text(FORMAT_DECIMALS, "", 2, 1.23456), "1.23");
    assert_eq!(format_text(FORMAT_DECIMALS, "", -1, 47.0), "40");
    assert_eq!(format_text(FORMAT_FLOAT, "%.1f pts", 0, 9.25), "9.2 pts");

    let t = 86_400 + 3661;
    assert_eq!(strftime_gm("%Y-%m-%d %H:%M:%S", t), "1970-01-02 01:01:01");
    assert_eq!(strftime_gm("%a %A %b %B %j %p %I", t), "Fri Friday Jan January 002 AM 01");
    assert_eq!(strftime_gm("%c|%x|%D|%T|%R|%e|%#d", t), "01/02/70 01:01:01|01/02/70|01/02/70|01:01:01|01:01| 2|2");
    assert_eq!(strftime_gm("%U %W %V %G %u %w", t), "00 00 01 1970 5 5");
    assert_eq!(strftime_gm("100%%", t), "100%");
    assert_eq!(strftime_gm("%Q", t), "");
    assert_eq!(strftime_gm("%X", -1), "");
    assert_eq!(strftime_gm(&"a".repeat(256), 0), "");
}

#[test]
fn hasard_et_couleurs_de_la_crt() {
    // Graine 1 : la suite de `rand` de Microsoft.
    let (s, a) = rand_step(1);
    let (s, b) = rand_step(s);
    let (_, c) = rand_step(s);
    assert_eq!((a, b, c), (41, 18467, 6334));
    for _ in 0..50 {
        let v = rand_between(10, 20);
        assert!((10..20).contains(&v));
        let f = rand_between_double(-1.0, 1.0);
        assert!((-1.0..=1.0).contains(&f));
    }
    assert_eq!(rand_between(5, 5), 5);

    assert_eq!(vec4_to_rgba(vec4_from_rgba(0xFF33_6699)), 0xFF33_6699);
    // Mi-chemin linéaire entre noir et blanc : 0xBC en sRGB.
    let mid = mix(to_linear(vec4_from_rgba(0xFF00_0000)), to_linear(vec4_from_rgba(0xFFFF_FFFF)), 0.5);
    assert_eq!(vec4_to_rgba(to_nonlinear(mid)), 0xFFBC_BCBC);
    // Hors de 0..1 : les 8 bits de poids faible de l'entier.
    assert_eq!(vec4_to_rgba([2.0, -0.01, 0.0, 1.0]), 0xFF00_FEFE);
}

#[test]
fn un_entier_glisse_puis_le_filtre_s_arrete() {
    let mut w = Fake::new("color_source", "color_source_v3", r#"{"width": 100}"#);
    w.add_value(&format!(r#"{{"setting_name": "width", "value_type": 1, "setting_int": 500, {LINEAR}}}"#));
    let mut m = started(&mut w);
    assert!(w.filter(MV).enabled, "le filtre s'active pendant le mouvement");
    m.tick(&mut w, 0.5);
    assert_eq!(w.src.settings.get_int("width"), 300);
    m.tick(&mut w, 0.5);
    assert_eq!(w.src.settings.get_int("width"), 500);
    assert!(!w.filter(MV).enabled, "désactivé à la fin");
    // « Ajouter » : 500 + 50.
    let mut s = w.filter(MV).settings.clone();
    s.set_int("move_value_type", TYPE_ADD);
    s.set_int("setting_int", 50);
    w.set_filter_settings(SRC, MV, &s);
    let l = w.list();
    m.sync(&mut w, &l);
    m.click(&mut w, MV, "move_filter_start");
    m.tick(&mut w, 1.0);
    assert_eq!(w.src.settings.get_int("width"), 550);
    // « Aléatoire » : entre les bornes.
    s.set_int("move_value_type", TYPE_RANDOM);
    s.set_int("setting_int_min", 10);
    s.set_int("setting_int_max", 20);
    w.set_filter_settings(SRC, MV, &s);
    let l = w.list();
    m.sync(&mut w, &l);
    m.click(&mut w, MV, "move_filter_start");
    m.tick(&mut w, 1.0);
    assert!((10..20).contains(&w.src.settings.get_int("width")));
}

#[test]
fn couleur_texte_saisie_et_volume() {
    // Couleur : mélange linéaire, alpha compris.
    let mut w = Fake::new("color_source", "color_source_v3", r#"{"color": 4278190080}"#);
    w.add_value(&format!(
        r#"{{"setting_name": "color", "value_type": 5, "setting_color_alpha": 4294967295, {LINEAR}}}"#
    ));
    let mut m = started(&mut w);
    m.tick(&mut w, 0.5);
    assert_eq!(w.src.settings.get_int("color"), 0xFFBC_BCBC);
    m.tick(&mut w, 0.5);
    assert_eq!(w.src.settings.get_int("color"), 0xFFFF_FFFF);

    // Texte : nombre écrit avec ses décimales.
    let mut w = Fake::new("text_gdiplus", "text_gdiplus_v3", r#"{"text": "0"}"#);
    w.add_value(&format!(
        r#"{{"setting_name": "text", "value_type": 4, "setting_float": 100.0, "setting_decimals": 1, {LINEAR}}}"#
    ));
    let mut m = started(&mut w);
    m.tick(&mut w, 0.25);
    assert_eq!(w.src.settings.get_string("text"), "25.0");
    m.tick(&mut w, 0.75);
    assert_eq!(w.src.settings.get_string("text"), "100.0");

    // Saisie : « Bonjour » s'efface jusqu'à « Bon », puis « Bonsoir » s'écrit.
    let mut w = Fake::new("text_gdiplus", "text_gdiplus_v3", r#"{"text": "Bonjour"}"#);
    w.add_value(&format!(
        r#"{{"setting_name": "text", "value_type": 4, "move_value_type": 4, "setting_text": "Bonsoir", {LINEAR}}}"#
    ));
    let mut m = started(&mut w);
    let mut seen = Vec::new();
    for _ in 0..4 {
        m.tick(&mut w, 0.25);
        seen.push(w.src.settings.get_string("text").to_owned());
    }
    assert_eq!(seen, ["Bonjo", "Bon", "Bonso", "Bonsoir"]);

    // Volume de la source : de 100 % à 50 %, sans toucher aux réglages.
    let mut w = Fake::new("wasapi_input_capture", "wasapi_input_capture", "{}");
    w.add_value(&format!(r#"{{"setting_name": "source_volume", "value_type": 2, "setting_float": 50.0, {LINEAR}}}"#));
    let before = w.src.settings.clone();
    let mut m = started(&mut w);
    m.tick(&mut w, 0.5);
    assert!((w.src.volume - 0.75).abs() < 1e-6);
    m.tick(&mut w, 0.5);
    assert!((w.src.volume - 0.5).abs() < 1e-6);
    assert_eq!(w.src.settings, before);
}

#[test]
fn plusieurs_reglages_d_un_autre_filtre() {
    let mut w = Fake::new("color_source", "color_source_v3", "{}");
    w.add(CC, "Couleurs", "color_filter", "color_filter_v2", true, r#"{"brightness": 0.0}"#);
    w.add_value(&format!(
        r#"{{"filter": "Couleurs", "move_value_type": 1, "brightness": 0.5, "contrast": 0.2, {LINEAR}}}"#
    ));
    let mut m = started(&mut w);
    let Some(Kind::Value(v)) = m.get(MV).map(|f| &f.kind) else { panic!() };
    let names: Vec<&str> = v.settings.as_ref().unwrap().iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"brightness") && names.contains(&"contrast") && names.contains(&"gamma"));
    assert_eq!(v.filter.as_deref(), Some(CC));
    m.tick(&mut w, 0.5);
    let cc = w.filter(CC).settings.clone();
    assert!((cc.get_double("brightness") - 0.25).abs() < 1e-9);
    assert!((cc.get_double("contrast") - 0.1).abs() < 1e-9);
    // Un réglage laissé à sa valeur par défaut ne bouge pas.
    assert_eq!(cc.get_double("saturation"), 0.0);
    // « Lire les valeurs » : les réglages du filtre reprennent ceux de la cible.
    m.tick(&mut w, 0.5);
    let mut s = w.filter(MV).settings.clone();
    s.set_double("brightness", 0.9);
    w.set_filter_settings(SRC, MV, &s);
    let l = w.list();
    m.sync(&mut w, &l);
    m.click(&mut w, MV, "values_get");
    assert!((w.filter(MV).settings.get_double("brightness") - 0.5).abs() < 1e-9);
}

#[test]
fn boutons_et_anciens_reglages() {
    let mut w = Fake::new("color_source", "color_source_v3", r#"{"width": 321}"#);
    w.add_value(r#"{"setting_name": "width", "single_setting": false, "setting_format_type": 1}"#);
    let mut m = MoveFilters::default();
    let l = w.list();
    m.sync(&mut w, &l);
    let s = w.filter(MV).settings.clone();
    // `single_setting` devient `move_value_type` ; le format vide prend
    // « %f ».
    assert!(!s.has_user_value("single_setting"));
    assert_eq!(s.get_int("move_value_type"), TYPE_SETTINGS);
    assert_eq!(s.get_string("setting_format"), "%f");
    // « Lire la valeur » : valeur, minimum et maximum.
    let mut s = s;
    s.set_int("move_value_type", TYPE_SINGLE);
    w.set_filter_settings(SRC, MV, &s);
    let l = w.list();
    m.sync(&mut w, &l);
    m.click(&mut w, MV, "value_get");
    let s = w.filter(MV).settings.clone();
    assert_eq!([s.get_int("setting_int"), s.get_int("setting_int_min"), s.get_int("setting_int_max")], [321; 3]);
    // Réglage choisi : sa valeur seulement (aléatoire : les deux bornes).
    w.src.settings.set_int("width", 64);
    let mut s = s;
    s.set_int("move_value_type", TYPE_RANDOM);
    w.set_filter_settings(SRC, MV, &s);
    let l = w.list();
    m.sync(&mut w, &l);
    m.click(&mut w, MV, "setting_refresh");
    let s = w.filter(MV).settings.clone();
    assert_eq!([s.get_int("setting_int"), s.get_int("setting_int_min"), s.get_int("setting_int_max")], [321, 64, 64]);
}

#[test]
fn proprietes_selon_la_cible() {
    let mut w = Fake::new("color_source", "color_source_v3", r#"{"width": 100}"#);
    w.add(CC, "Couleurs", "color_filter", "color_filter_v2", true, "{}");
    w.add_value(r#"{"setting_name": "width"}"#);
    let f = w.filter(MV).clone();
    let ctx = crate::move_filter_app::value_ctx(&w.src, &f, (1920, 1080));
    assert_eq!(ctx.filters, ["Couleurs", "Valeur"]);
    let mut props = value_properties(&["Valeur".to_owned()], Some(Arc::new(ctx)));
    let mut s = f.settings.clone();
    value_defaults(&mut s);
    props.apply_settings(&mut s);
    // Réglages de la source dans la liste, entier visible avec ses bornes.
    let list = props.get("setting_name").and_then(|p| p.list()).unwrap();
    let names: Vec<String> = list
        .items
        .iter()
        .filter_map(|i| match &i.value {
            obs_properties::ListValue::String(Some(v)) => Some(v.to_string()),
            _ => None,
        })
        .collect();
    assert!(names.iter().any(|n| n == "width") && names.iter().any(|n| n == "color"));
    let int = props.get("setting_int").unwrap();
    assert!(int.visible() && !props.get("setting_float").unwrap().visible());
    assert_eq!(int.int().map(|d| (d.min, d.max)), Some((1, 4096)));
    assert_eq!(s.get_int("value_type"), VALUE_INT);
    // Copie des propriétés de la cible dans « Réglages ».
    assert!(props.get("settings").and_then(|g| g.group_content()).is_some_and(|g| g.get("width").is_some()));
    assert!(!props.get("settings").unwrap().visible());
    // Plusieurs réglages : le groupe s'affiche, l'autre se cache.
    s.set_int("move_value_type", TYPE_SETTINGS);
    props.property_modified("move_value_type", &mut s);
    assert!(props.get("settings").unwrap().visible() && !props.get("setting_value").unwrap().visible());
    // Volume et balance seulement pour une entrée avec du son ; bloc commun
    // sans déclencheur de source.
    assert!(!names.iter().any(|n| n == "source_volume"));
    let trig = props.get("start_trigger").and_then(|p| p.list()).unwrap();
    assert!(!trig.items.iter().any(|i| i.value == obs_properties::ListValue::Int(i64::from(TRIGGER_SOURCE_SHOW))));
    assert!(props.get("move_filter_start").is_some());
}
