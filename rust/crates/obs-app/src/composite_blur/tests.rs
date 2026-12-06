use super::*;

/// Effets d'un dessin, comptés par fichier en descendant dans les textures
/// rendues d'abord.
fn count(nodes: &[Node], out: &mut std::collections::BTreeMap<String, usize>) {
    for n in nodes {
        if let Node::Effect(e) = n {
            *out.entry(e.effect.file.clone()).or_default() += 1;
            for (_, t, _) in &e.textures {
                if let FxTex::Nodes { nodes, .. } = t {
                    count(nodes, out);
                }
            }
        }
    }
}

fn plan(s: &Data, io: &Io) -> (std::collections::BTreeMap<String, usize>, usize) {
    let mut st = State::default();
    let r = render(&mut st, s, (1920, 1080), io).expect("rendu");
    let mut out = Default::default();
    count(&r.nodes, &mut out);
    for c in &r.captures {
        count(&c.2, &mut out);
    }
    (out, r.captures.len())
}

fn io() -> Io {
    Io { input: 7, background: None, mask: None, vector: None, temporal: None, scratch: Some(8) }
}

fn data(json: &str) -> Data {
    Data::from_json(json).unwrap()
}

/// Les 25 `.effect` du module (chemin Direct3D) compilent, les trois
/// variantes de `gradient_map.effect` et le Voronoï avec son `#include`.
#[test]
fn effets_du_module_compiles() {
    let mut all = vec![
        Fx::Box1d,
        Fx::BoxRadial,
        Fx::BoxTiltShift,
        Fx::Composite,
        Fx::KawaseDown,
        Fx::KawaseUp,
        Fx::MaskCircle,
        Fx::MaskCrop,
        Fx::MaskSource,
        Fx::Gaussian1d,
        Fx::GaussianMotion,
        Fx::GaussianRadial,
        Fx::GaussianVector,
        Fx::Mix,
        Fx::Output,
        Fx::Temporal,
    ];
    all.extend((0..3).map(Fx::Gradient));
    all.extend((0..7).map(Fx::Pixelate));
    let mut keys = std::collections::HashSet::new();
    for fx in all {
        let (text, file) = fx.source();
        if let Err(e) = obs_video::effect::create(&text, file, &|p: &str| {
            p.ends_with("noise_fns.effect")
                .then(|| include_str!("../../data/composite-blur/noise_fns.effect").to_owned())
        }) {
            panic!("{file} : {e}");
        }
        assert!(fx.effect().is_some(), "{fx:?}");
        assert!(keys.insert(fx.key()), "clé en double : {fx:?}");
    }
    // Le marqueur du canal est remplacé ; Sobel comme Direct3D le calcule.
    let g = Fx::Gradient(1).source().0;
    assert!(!g.contains("<SAMPLE_FUNCTION>") && !g.contains("float3x3") && g.contains("float Gx = (tl - bl)"));
    assert!(Fx::Gradient(2).source().0.contains("#define SAMPLE_FN saturation"));
}

/// `sample_kernel` : rayon nul, toute la table dans un seul poids (≈ 1) ;
/// rayon 10, poids et décalages regroupés par deux comme le module.
#[test]
fn noyau_gaussien_du_module() {
    let k = sample_kernel(0.0);
    assert_eq!(k.size, 1);
    assert!((k.weights[0] - 1.0).abs() < 1.0e-3, "{}", k.weights[0]);
    assert_eq!((k.weights.len(), k.offsets.len()), (128, 128));
    // Rayon 10 : 31 poids discrets (0 à 30), 1 + 15 regroupés.
    let k = sample_kernel(10.0);
    assert_eq!(k.size, 16);
    assert_eq!(k.offsets[0], 0.0);
    for i in 1..16 {
        // Décalage pondéré entre ses deux pixels.
        assert!(k.offsets[i] > (2 * i - 1) as f32 && k.offsets[i] < (2 * i) as f32, "{i} : {}", k.offsets[i]);
    }
    assert!(k.weights[16..].iter().all(|&w| w == 0.0));
    let total = k.weights[0] + 2.0 * k.weights[1..16].iter().sum::<f32>();
    assert!((total - 1.0).abs() < 0.01, "{total}");
    // Poids décroissants depuis le centre (pixel du centre compté à moitié).
    assert!(k.weights[1] > k.weights[15]);
    // Au-delà de 250 / 3 : rayon plafonné.
    assert_eq!(sample_kernel(100.0), sample_kernel(250.0 / 3.0 + 1.0));
    // Le noyau suit le dernier réglage changé (`update_gaussian`).
    let mut st = State::default();
    let mut c = Settings::of(&data(r#"{"radius": 10.0}"#));
    st.update_gaussian(&c);
    assert_eq!(st.kernel.as_ref().unwrap().size, 16);
    c.vector_amount = -4.0;
    st.update_gaussian(&c);
    assert_eq!(st.kernel, Some(sample_kernel(4.0)));
}

/// `composite_blur_update` : valeurs par défaut et conversions.
#[test]
fn reglages_lus_comme_le_module() {
    let mut s = Data::new();
    defaults(&mut s);
    let c = Settings::of(&s);
    assert_eq!((c.algo, c.kind, c.mask_type), (ALGO_NONE, TYPE_NONE, MASK_NONE));
    assert_eq!(c.radius, 10.0);
    assert_eq!(c.temporal_current_weight, 1.0 - 0.95 * 0.94);
    assert_eq!(c.temporal_clear_threshold, 0.05);
    assert_eq!(c.pixelate_animation_speed, 0.5);
    assert!(c.origin_unset());
    assert_eq!((c.background.as_str(), c.mask_source.as_str()), ("None", "None"));
    assert_eq!(c.mask_weights, [0.0, 0.0, 0.0, 1.0]);
    let w = |list: i64| {
        let mut s =
            data(&format!(r#"{{"effect_mask_source_filter_list": {list}, "effect_mask_source_filter_red": 2.5}}"#));
        defaults(&mut s);
        Settings::of(&s).mask_weights
    };
    assert_eq!(w(1), [0.33334, 0.33333, 0.33333, 0.0]);
    assert_eq!(w(2), [0.299, 0.587, 0.114, 0.0]);
    assert_eq!(w(3), [2.5, 0.0, 0.0, 0.0]);
    // Rotation de la pixellisation : cos et sin de θ et de −θ.
    let c = Settings::of(&data(r#"{"pixelate_rotation": 90.0}"#));
    assert!(c.pixelate_trig[0].abs() < 1.0e-6);
    assert_eq!((c.pixelate_trig[1], c.pixelate_trig[3]), (1.0, -1.0));
    // Animation du Voronoï : vitesse en pourcentage, sinon le temps réglé.
    let mut st = State::default();
    st.tick(&Settings::of(&data(r#"{"pixelate_animate": true, "pixelate_animation_speed": 200.0}"#)), 0.5);
    assert_eq!(st.time, 1.0);
    st.tick(&Settings::of(&data(r#"{"pixelate_time": 3.0}"#)), 0.5);
    assert_eq!(st.time, 3.0);
}

/// Passes de chaque algorithme, comme `composite_blur_video_render`.
#[test]
fn passes_de_chaque_algorithme() {
    let n = |m: &std::collections::BTreeMap<String, usize>, f: &str| m.get(f).copied().unwrap_or(0);
    // Sans algorithme : rien.
    let mut st = State::default();
    let r = render(&mut st, &Data::new(), (1920, 1080), &io()).unwrap();
    assert!(r.nodes.is_empty() && r.captures.is_empty());
    // Gaussien de zone : entrée gardée (`DrawAlphaDivide`), deux passes,
    // la sortie.
    let (m, captures) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 1}"#), &io());
    assert_eq!(captures, 1);
    assert_eq!(n(&m, "gaussian_1d.effect"), 2);
    assert_eq!(n(&m, "render_output.effect"), 1);
    // Rayon sous 0,01 : l'entrée telle quelle.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 1, "radius": 0.0}"#), &io());
    assert_eq!(n(&m, "gaussian_1d.effect"), 0);
    // Type absent de l'algorithme (mouvement en boîte) : sortie vide.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 2, "blur_type": 4}"#), &io());
    assert_eq!((n(&m, "box_1d.effect"), n(&m, "render_output.effect")), (0, 1));
    // Boîte de zone en 3 passes : 6 dessins ; tilt-shift en 2 : 4.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 2, "blur_type": 1, "passes": 3}"#), &io());
    assert_eq!(n(&m, "box_1d.effect"), 6);
    let (m, _) = plan(&data(r#"{"blur_algorithm": 2, "blur_type": 5, "passes": 2}"#), &io());
    assert_eq!(n(&m, "box_tiltshift.effect"), 4);
    // Dual Kawase de 10 : paliers 2, 4, 8 puis 16 pour le reste, remontée
    // à 8 mêlée au palier 8 (2 / 8), puis 4, 2, 1.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 3}"#), &io());
    assert_eq!(n(&m, "dual_kawase_down_sample.effect"), 4);
    assert_eq!(n(&m, "dual_kawase_up_sample.effect"), 4);
    assert_eq!(n(&m, "mix.effect"), 1);
    // Kawase de 8 tout rond : pas de mélange.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 3, "kawase_passes": 8.0}"#), &io());
    assert_eq!((n(&m, "dual_kawase_down_sample.effect"), n(&m, "mix.effect")), (3, 0));
    // Kawase de 1,5 : aucun palier, mélange avec l'entrée.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 3, "kawase_passes": 1.5}"#), &io());
    assert_eq!((n(&m, "dual_kawase_down_sample.effect"), n(&m, "mix.effect")), (1, 1));
    // Pixellisation hexagonale lissée à 50 % d'une taille de 8 (Kawase 4).
    let (m, _) = plan(
        &data(r#"{"blur_algorithm": 4, "pixelate_type": 1, "radius": 8.0, "pixelate_smoothing_pct": 50.0}"#),
        &io(),
    );
    assert_eq!(n(&m, "pixelate_hexagonal.effect"), 1);
    assert_eq!(n(&m, "dual_kawase_down_sample.effect"), 2);
    // Vectoriel : gradient de Sobel, lissage, flou.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 6, "vector_blur_amount": 20.0}"#), &io());
    assert_eq!((n(&m, "gradient_map.effect"), n(&m, "gaussian_vector.effect")), (1, 1));
    assert!(n(&m, "dual_kawase_down_sample.effect") >= 1);
    // Temporel : sortie gardée pour l'image suivante.
    let io_t = Io { temporal: Some((None, 9)), ..io() };
    let (m, captures) = plan(&data(r#"{"blur_algorithm": 5}"#), &io_t);
    assert_eq!((n(&m, "temporal_blur.effect"), captures), (1, 2));
    // Fond : la cible composée avant chaque flou.
    let io_b = Io { background: Some(FxTex::Tex(11)), ..io() };
    let (m, _) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 1}"#), &io_b);
    assert_eq!(n(&m, "composite.effect"), 1);
    // Masques : rognage, cercle ; source introuvable, rien.
    let (m, _) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 1, "effect_mask": 1}"#), &io());
    assert_eq!(n(&m, "effect_mask_crop.effect"), 1);
    let (m, _) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 1, "effect_mask": 3}"#), &io());
    assert_eq!(n(&m, "effect_mask_circle.effect"), 1);
    let (m, _) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 1, "effect_mask": 4}"#), &io());
    assert_eq!(n(&m, "effect_mask_source.effect"), 0);
    let (m, _) = plan(&data(r#"{"blur_algorithm": 1, "blur_type": 1, "effect_mask": 5}"#), &io());
    assert_eq!(n(&m, "effect_mask_source.effect"), 1);
}

/// `composite_blur_properties` et ses rappels de visibilité.
#[test]
fn proprietes_du_module() {
    let sources = vec![
        ("Webcam".to_owned(), false),
        ("Arrière".to_owned(), false),
        ("Scène 1".to_owned(), false),
        ("Arrière".to_owned(), false),
    ];
    let mut p = properties(&sources);
    let names: Vec<String> = p
        .get("background")
        .unwrap()
        .list()
        .unwrap()
        .items
        .iter()
        .map(|i| i.name.clone().unwrap_or_default().to_string())
        .collect();
    assert_eq!(names, ["Aucune", "Arrière", "Arrière", "Scène 1", "Webcam"]);
    let apply = |p: &mut Properties, json: &str| {
        let mut s = data(json);
        p.apply_settings(&mut s);
        s
    };
    // Pixellisation : taille des pixels, type « Zone » posé.
    let s = apply(&mut p, r#"{"blur_algorithm": 4, "pixelate_type": 5, "pixelate_animate": true}"#);
    assert_eq!(s.get_int("blur_type"), TYPE_AREA);
    assert_eq!(p.get("radius").unwrap().description(), Some("Taille des pixels"));
    assert!(p.get("pixelate_animation_speed").unwrap().visible());
    assert!(!p.get("pixelate_time").unwrap().visible());
    assert!(!p.get("passes").unwrap().visible());
    // Boîte : types sans mouvement ni vectoriel, passes visibles.
    let mut p = properties(&sources);
    apply(&mut p, r#"{"blur_algorithm": 2, "blur_type": 5}"#);
    let types: Vec<String> = p
        .get("blur_type")
        .unwrap()
        .list()
        .unwrap()
        .items
        .iter()
        .map(|i| i.name.clone().unwrap_or_default().to_string())
        .collect();
    assert_eq!(types, ["Zone", "Directionnel", "Zoom", "Tilt-shift"]);
    assert!(p.get("passes").unwrap().visible());
    assert!(p.get("tilt_shift_bounds").unwrap().visible());
    assert!(!p.get("angle").unwrap().visible());
    // Masque d'image : groupe renommé, fichier au lieu de la source.
    let mut p = properties(&sources);
    apply(&mut p, r#"{"blur_algorithm": 1, "effect_mask": 5, "effect_mask_source_filter_list": 3}"#);
    let g = p.get("effect_mask_source").unwrap();
    assert!(g.visible());
    assert_eq!(g.description(), Some("Paramètres du masque image"));
    assert!(p.get("effect_mask_source_file").unwrap().visible());
    assert!(!p.get("effect_mask_source_source").unwrap().visible());
    assert!(p.get("effect_mask_source_filter_red").unwrap().visible());
    assert!(!p.get("effect_mask_crop").unwrap().visible());
}
