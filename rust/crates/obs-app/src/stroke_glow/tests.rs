use super::*;

fn data(json: &str) -> Data {
    Data::from_json(json).unwrap()
}

/// Rendu d'un filtre ou d'une source de 200 × 100 : (fichier, technique,
/// texture, taille, format) de chaque passe, puis la taille de sortie.
type Plan = (Vec<(String, String, TexId, (u32, u32), Depth)>, (u32, u32), usize);

fn plan(kind: Kind, filter: bool, json: &str, fill: bool) -> Plan {
    let mut ids = Vec::new();
    let mut next = 50;
    let input = Input { filter, image: FxTex::Tex(7), size: (200, 100), fill: fill.then_some(FxTex::Tex(9)) };
    let r = render(kind, &data(json), &input, Kept { ids: &mut ids, next: &mut next });
    let passes = r
        .captures
        .iter()
        .map(|(id, size, nodes, depth)| {
            let [Node::Effect(e)] = nodes.as_slice() else { panic!("une passe par texture") };
            (e.effect.file.clone(), e.effect.techniques[e.technique].name.clone(), *id, *size, *depth)
        })
        .collect();
    assert_eq!(next as usize, 50 + ids.len());
    (passes, r.size, r.nodes.len())
}

fn techniques(p: &Plan) -> Vec<&str> {
    p.0.iter().map(|x| x.1.as_str()).collect()
}

/// Les `.effect` du module compilent, clés toutes différentes.
#[test]
fn effets_du_module_compiles() {
    let all = [Fx::Sdf, Fx::SdfSource, Fx::Glow, Fx::GlowSource, Fx::AlphaBlur, Fx::KawaseDown, Fx::KawaseUp, Fx::Mix];
    let mut keys = std::collections::BTreeSet::new();
    for fx in all {
        let (text, file) = fx.source();
        if let Err(e) = obs_video::effect::create(text, file, &|_| None) {
            panic!("{file} : {e}");
        }
        assert!(keys.insert(fx.key()), "{file}");
    }
}

/// `stroke_filter_update`, `glow_filter_update`.
#[test]
fn reglages_lus_comme_le_module() {
    let stroke = |json: &str| {
        let mut s = data(json);
        defaults(Kind::Stroke, &mut s);
        Stroke::of(&s)
    };
    let c = stroke("{}");
    assert_eq!((c.size, c.offset, c.pad, c.color), (4.0, 0.0, 0, [1.0; 4]));
    assert!((c.threshold - 0.9999).abs() < 1e-6, "{}", c.threshold);
    // Marge automatique : seulement pour le trait extérieur.
    let auto = r#"{"stroke_padding": 1, "stroke_size": 5.9, "stroke_offset": 2.9, "stroke_position": 1}"#;
    assert_eq!(stroke(auto).pad, 7);
    assert_eq!(stroke(&auto.replace(r#""stroke_position": 1"#, r#""stroke_position": 3"#)).pad, 0);
    assert_eq!(stroke(r#"{"stroke_padding": 2, "padding_amount": 12, "stroke_position": 3}"#).pad, 12);
    // Intérieur : seuil à part, un pixel de marge sans « ignorer le bord ».
    let c = stroke(r#"{"stroke_position": 2, "ignore_source_border": false}"#);
    assert_eq!(c.pad, 1);
    assert!((c.threshold - 0.0001).abs() < 1e-7);
    let glow = |kind: Kind, json: &str| {
        let mut s = data(json);
        defaults(kind, &mut s);
        Glow::of(kind, &s)
    };
    let c = glow(Kind::Glow, r#"{"glow_padding": 1, "glow_offset_distance": 30.0}"#);
    assert_eq!((c.pad, c.offset, c.triangular, c.intensity), (14, [0.0; 2], false, 1.0));
    let c = glow(Kind::Shadow, r#"{"glow_padding": 1}"#);
    assert_eq!((c.pad, c.triangular, c.ignore_border), (24, true, true));
    assert!((c.offset[0] - 7.071_068).abs() < 1e-4 && (c.offset[1] - 7.071_068).abs() < 1e-4, "{:?}", c.offset);
    assert!((c.color[0] - 17.0 / 255.0).abs() < 1e-6);
    let c = glow(Kind::Shadow, r#"{"glow_padding": 1, "glow_position": 2}"#);
    assert_eq!((c.pad, c.threshold), (0, 0.0));
}

/// Contour : seuil, sauts de la plus petite puissance de 2 qui couvre le
/// trait jusqu'à 1 dans deux textures échangées, puis le dessin.
#[test]
fn passes_du_contour() {
    let p = plan(Kind::Stroke, true, r#"{"stroke_size": 4.0, "stroke_offset": 1.0}"#, false);
    assert_eq!(
        techniques(&p),
        [
            "DrawCropPad",
            "DrawThreshold",
            "DrawJumpFloodStep",
            "DrawJumpFloodStep",
            "DrawJumpFloodStep",
            "DrawJumpFloodStep",
            "DrawStrokeColor"
        ]
    );
    assert_eq!(p.1, (200, 100));
    let jf: Vec<_> = p.0[1..6].iter().map(|x| (x.2, x.4)).collect();
    let (a, b) = (jf[0].0, jf[1].0);
    assert_ne!(a, b);
    assert_eq!(jf, [a, b, a, b, a].map(|t| (t, Depth::F32)));
    assert!(p.0.iter().all(|x| x.0 == "jump-flood-sdf.effect"));
    // Lignes : la plus grande dimension (200 + marges).
    let json = r#"{"stroke_position": 3, "stroke_padding": 2, "padding_amount": 10}"#;
    let p = plan(Kind::Stroke, true, json, false);
    assert_eq!(p.1, (220, 120));
    assert_eq!(techniques(&p).iter().filter(|t| **t == "DrawJumpFloodStep").count(), 9, "256 à 1");
    assert_eq!(techniques(&p).last(), Some(&"DrawContourColor"));
    // Intérieur sans « ignorer le bord » : un pixel de marge, rogné.
    let p = plan(Kind::Stroke, true, r#"{"stroke_position": 2, "ignore_source_border": false}"#, false);
    assert_eq!((p.0[0].3, p.1), ((202, 102), (200, 100)));
    assert_eq!(p.0[1].1, "DrawThresholdInner");
    assert_eq!(techniques(&p).last(), Some(&"DrawStrokeInnerColor"));
    // Remplissage « Source », trouvée ou non : technique « Source ».
    for found in [true, false] {
        let p = plan(Kind::Stroke, false, r#"{"stroke_fill_type": 2}"#, found);
        assert_eq!(techniques(&p).last(), Some(&"DrawStrokeSource"));
        assert!(p.0.iter().all(|x| x.0 == "jump-flood-sdf-source.effect"));
    }
    // Épaisseur nulle : le filtre laisse passer sa cible, la source rien.
    assert_eq!(plan(Kind::Stroke, true, r#"{"stroke_size": 0.0}"#, false), (Vec::new(), (200, 100), 1));
    assert_eq!(plan(Kind::Stroke, false, r#"{"stroke_size": 0.0}"#, false), (Vec::new(), (200, 100), 0));
}

/// Lueur et ombre : masque, flou, dessin.
#[test]
fn passes_de_la_lueur() {
    let p = plan(Kind::Shadow, true, r#"{"glow_padding": 1}"#, false);
    assert_eq!(
        techniques(&p),
        ["DrawCropPad", "ThresholdMask", "IgnoreBorder", "IgnoreBorder", "FilterOuterGlowColor"]
    );
    assert_eq!(p.1, (248, 148));
    assert!(p.0[1..].iter().all(|x| x.4 == Depth::F16));
    // Dual Kawase de rayon 10 : paliers 2, 4, 8, un de plus mêlé, retour.
    let p = plan(Kind::Glow, true, r#"{"glow_size": 10.0}"#, false);
    let files: Vec<_> = p.0[2..].iter().map(|x| (x.0.trim_end_matches(".effect"), x.3)).collect();
    let (d, u) = ("dual_kawase_down_sample", "dual_kawase_up_sample");
    assert_eq!(
        files,
        [
            (d, (100, 50)),
            (d, (50, 25)),
            (d, (25, 12)),
            (d, (12, 6)),
            (u, (25, 12)),
            ("mix", (25, 12)),
            (u, (50, 25)),
            (u, (100, 50)),
            (u, (200, 100)),
            ("glow", (200, 100)),
        ]
    );
    // Rayon 1 : le masque tel quel.
    assert_eq!(plan(Kind::Glow, true, r#"{"glow_size": 1.0}"#, false).0.len(), 3);
    // Taille nulle : la lueur ne fait rien, l'ombre si.
    assert_eq!(plan(Kind::Glow, true, r#"{"glow_size": 0.0}"#, false), (Vec::new(), (200, 100), 1));
    assert!(!plan(Kind::Shadow, true, r#"{"glow_size": 0.0}"#, false).0.is_empty());
    // Source introuvable : couleur transparente.
    let last =
        |found| plan(Kind::Glow, false, r#"{"glow_fill_type": 2, "glow_position": 2}"#, found).0.pop().unwrap().1;
    assert_eq!(last(true), "FilterInnerGlowSource");
    assert_eq!(last(false), "FilterInnerGlowColor");
}

/// Propriétés : listes, visibilités.
#[test]
fn proprietes_du_module() {
    let sources = [("Zoé".to_owned(), true), ("Alice".to_owned(), true)];
    let shown = |kind: Kind, is_source: bool, json: &str| {
        let mut p = properties(kind, is_source, &sources);
        let mut s = data(json);
        defaults(kind, &mut s);
        p.apply_settings(&mut s);
        p.iter().filter(|p| p.visible()).map(|p| p.name().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(
        shown(Kind::Stroke, false, "{}"),
        [
            "stroke_position",
            "stroke_padding",
            "jump_flood_threshold_outer",
            "stroke_size",
            "stroke_offset",
            "stroke_fill_type",
            "stroke_fill_color",
            "plugin_info"
        ]
    );
    let s = shown(Kind::Stroke, true, r#"{"stroke_padding": 2, "stroke_fill_type": 2}"#);
    for k in ["stroke_source", "fill", "padding_amount", "stroke_fill_source"] {
        assert!(s.iter().any(|x| x == k), "{k} : {s:?}");
    }
    let s = shown(Kind::Stroke, false, r#"{"stroke_position": 4}"#);
    assert!(s.iter().any(|x| x == "contour_spacing") && !s.iter().any(|x| x == "stroke_offset"), "{s:?}");
    let s = shown(Kind::Shadow, false, r#"{"glow_position": 2}"#);
    assert_eq!(
        s,
        [
            "glow_position",
            "ignore_source_border",
            "blur_type",
            "threshold_inner",
            "glow_size",
            "glow_intensity",
            "glow_offset_angle",
            "glow_offset_distance",
            "glow_fill_type",
            "glow_fill_color",
            "plugin_info"
        ]
    );
    assert!(shown(Kind::Glow, true, "{}").iter().any(|x| x == "fill"));
}
