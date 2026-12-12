//! Rendu réel sur le GPU de la machine, relu pixel par pixel.

use super::*;

fn engine() -> Option<Engine> {
    let e = Engine::headless();
    if e.is_none() {
        eprintln!("pas de GPU : test sauté");
    }
    e
}

fn px(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2], img[i + 3]]
}

fn translate(x: f32, y: f32) -> Affine2 {
    Affine2 { tx: x, ty: y, ..Affine2::IDENTITY }
}

#[test]
fn couleur_et_fond_transparent() {
    let Some(mut e) = engine() else { return };
    let t = e.create_target(64, 32);
    let red = color_srgb(0xFF0000FF);
    e.render(
        &t,
        &[Node::Solid {
            xf: translate(10.0, 4.0),
            width: 20.0,
            height: 8.0,
            color: red,
            blend: Blend::Straight,
            srgb: true,
        }],
    );
    let img = e.read(&t);
    assert_eq!(px(&img, 64, 0, 0), [0, 0, 0, 0]);
    assert_eq!(px(&img, 64, 10, 4), [255, 0, 0, 255]);
    assert_eq!(px(&img, 64, 29, 11), [255, 0, 0, 255]);
    assert_eq!(px(&img, 64, 30, 11), [0, 0, 0, 0]);
    assert_eq!(px(&img, 64, 29, 12), [0, 0, 0, 0]);
}

#[test]
fn melange_lineaire_comme_obs() {
    let Some(mut e) = engine() else { return };
    let t = e.create_target(4, 4);
    // Blanc à 50 % sur noir opaque : mélange en linéaire, donc 0,5 linéaire
    // → 188 en sRGB (et non 128).
    let black = color_srgb(0xFF000000);
    let white = color_srgb(0x80FFFFFF);
    e.render(
        &t,
        &[
            Node::Solid {
                xf: Affine2::IDENTITY,
                width: 4.0,
                height: 4.0,
                color: black,
                blend: Blend::Straight,
                srgb: true,
            },
            Node::Solid {
                xf: Affine2::IDENTITY,
                width: 4.0,
                height: 4.0,
                color: white,
                blend: Blend::Straight,
                srgb: true,
            },
        ],
    );
    let p = px(&e.read(&t), 4, 1, 1);
    let expect = (((0.5f32 * 128.0 / 255.0 / 0.5).powf(1.0 / 2.4) * 1.055 - 0.055) * 255.0).round();
    assert!((p[0] as f32 - expect).abs() <= 1.0, "{p:?} ≠ {expect}");
    assert_eq!(p[3], 255);
}

#[test]
fn texture_rognee_dans_un_calque() {
    let Some(mut e) = engine() else { return };
    // Source 4 × 2 : moitié gauche rouge, moitié droite verte.
    let mut rgba = Vec::new();
    for _y in 0..2 {
        for x in 0..4 {
            rgba.extend_from_slice(if x < 2 { &[255, 0, 0, 255] } else { &[0, 255, 0, 255] });
        }
    }
    e.upload(7, 4, 2, &rgba);
    let t = e.create_target(8, 8);
    // Rognage de deux pixels à gauche : seul le vert reste, dessiné en
    // 2 × 2 à (3, 3), sans filtre.
    let layer = Layer {
        xf: translate(3.0, 3.0),
        width: 2,
        height: 2,
        children: vec![Node::Texture {
            xf: translate(-2.0, 0.0),
            width: 4.0,
            height: 2.0,
            tex: 7,
            blend: Blend::Premultiplied,
            srgb: true,
            point: false,
        }],
        scale: ScaleFilter::Disable,
        output_scale: (1.0, 1.0),
        blend: BlendType::Normal,
        srgb: true,
    };
    e.render(&t, &[Node::Layer(Box::new(layer))]);
    let img = e.read(&t);
    assert_eq!(px(&img, 8, 3, 3), [0, 255, 0, 255]);
    assert_eq!(px(&img, 8, 4, 4), [0, 255, 0, 255]);
    assert_eq!(px(&img, 8, 2, 3), [0, 0, 0, 0]);
    assert_eq!(px(&img, 8, 5, 3), [0, 0, 0, 0]);
}

#[test]
fn modes_de_melange() {
    let Some(mut e) = engine() else { return };
    let t = e.create_target(2, 2);
    let gray = color_srgb(0xFF808080);
    let layer = |blend| {
        Node::Layer(Box::new(Layer {
            xf: Affine2::IDENTITY,
            width: 2,
            height: 2,
            children: vec![Node::Solid {
                xf: Affine2::IDENTITY,
                width: 2.0,
                height: 2.0,
                color: gray,
                blend: Blend::Straight,
                srgb: true,
            }],
            scale: ScaleFilter::Disable,
            output_scale: (1.0, 1.0),
            blend,
            srgb: true,
        }))
    };
    let base =
        Node::Solid { xf: Affine2::IDENTITY, width: 2.0, height: 2.0, color: gray, blend: Blend::Straight, srgb: true };
    // Additif : 2 × gris linéaire.
    e.render(&t, &[base.clone(), layer(BlendType::Additive)]);
    let add = px(&e.read(&t), 2, 0, 0)[0];
    let g = gray[0] * 2.0;
    let expect = ((g.powf(1.0 / 2.4) * 1.055 - 0.055) * 255.0).round();
    assert!((add as f32 - expect).abs() <= 1.0, "{add} ≠ {expect}");
    // Soustraction : gris − gris = noir (alpha 1 − 1 = 0).
    e.render(&t, &[base.clone(), layer(BlendType::Subtract)]);
    assert_eq!(px(&e.read(&t), 2, 1, 1), [0, 0, 0, 0]);
    // Éclaircir : max, identique.
    e.render(&t, &[base, layer(BlendType::Lighten)]);
    assert_eq!(px(&e.read(&t), 2, 0, 1), [128, 128, 128, 255]);
}

#[test]
fn filtres_de_mise_a_l_echelle() {
    let Some(mut e) = engine() else { return };
    // Damier 8 × 8 blanc / noir réduit et agrandi par chaque filtre : la
    // moyenne doit rester proche du gris attendu, sans erreur de shader.
    let mut rgba = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    e.upload(1, 8, 8, &rgba);
    for (scale, size) in [
        (ScaleFilter::Bicubic, 16u32),
        (ScaleFilter::Lanczos, 16),
        (ScaleFilter::Area, 4),
        (ScaleFilter::Area, 16),
        (ScaleFilter::Bilinear, 3),
        (ScaleFilter::Point, 16),
    ] {
        let t = e.create_target(size, size);
        let f = size as f32 / 8.0;
        let layer = Layer {
            xf: Affine2 { a: f, d: f, ..Affine2::IDENTITY },
            width: 8,
            height: 8,
            children: vec![Node::Texture {
                xf: Affine2::IDENTITY,
                width: 8.0,
                height: 8.0,
                tex: 1,
                blend: Blend::Premultiplied,
                srgb: true,
                point: false,
            }],
            scale,
            output_scale: (f, f),
            blend: BlendType::Normal,
            srgb: true,
        };
        e.render(&t, &[Node::Layer(Box::new(layer))]);
        let img = e.read(&t);
        let alpha_ok = img.as_chunks::<4>().0.iter().all(|p| p[3] >= 250);
        assert!(alpha_ok, "{scale:?} {size} : alpha");
        if scale == ScaleFilter::Point {
            assert_eq!(px(&img, size, 0, 0), [255, 255, 255, 255]);
            assert_eq!(px(&img, size, 2, 0), [0, 0, 0, 255]);
        }
        if scale == ScaleFilter::Area && size == 4 {
            // Chaque pixel couvre 2 × 2 : moitié blanc, moitié noir, en
            // linéaire : 0,5 → 188.
            let p = px(&img, size, 1, 1)[0];
            assert!((p as i32 - 188).abs() <= 1, "aire : {p}");
        }
    }
}

#[test]
fn premultiplication_srgb_de_libobs() {
    let mut p = [255, 128, 0, 128, 10, 20, 30, 255];
    premultiply_srgb(&mut p);
    assert_eq!(&p[4..], &[10, 20, 30, 255]);
    assert_eq!(p[3], 128);
    let lin = 1.0f32 * 128.0 / 255.0;
    let expect = ((lin.powf(1.0 / 2.4) * 1.055 - 0.055) * 255.0 + 0.5) as u8;
    assert_eq!(p[0], expect);
}

/// Transition 8×4 entre A rouge et B bleu.
fn transition(e: &mut Engine, fx: TransitionFx, a: bool, b: bool) -> Vec<u8> {
    let t = e.create_target(8, 4);
    let solid = |c: u32| {
        vec![Node::Solid {
            xf: Affine2::IDENTITY,
            width: 8.0,
            height: 4.0,
            color: color_srgb(c),
            blend: Blend::Straight,
            srgb: true,
        }]
    };
    let tr = Transition {
        xf: Affine2::IDENTITY,
        width: 8,
        height: 4,
        a: a.then(|| solid(0xFF0000FF)),
        b: b.then(|| solid(0xFFFF0000)),
        matte: None,
        fx,
    };
    e.render(&t, &[Node::Transition(Box::new(tr))]);
    e.read(&t)
}

fn near(p: [u8; 4], q: [u8; 4]) -> bool {
    p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 1)
}

#[test]
fn transitions_d_obs() {
    let Some(mut e) = engine() else { return };
    // Fondu : mélange des valeurs sRGB (non linéaire), 128 à mi-course.
    let img = transition(&mut e, TransitionFx::Fade { t: 0.5 }, true, true);
    assert!(near(px(&img, 8, 3, 2), [128, 0, 128, 255]), "{:?}", px(&img, 8, 3, 2));
    // Fondu sans B (FadeSingle) : A × 0,75, prémultiplié.
    let img = transition(&mut e, TransitionFx::Fade { t: 0.25 }, true, false);
    assert!(near(px(&img, 8, 3, 2), [225, 0, 0, 191]), "{:?}", px(&img, 8, 3, 2));
    // Glissement vers la gauche à mi-course : A à gauche, B à droite.
    let img = transition(&mut e, TransitionFx::Slide { dir: (1.0, 0.0), t: 0.5 }, true, true);
    assert_eq!(px(&img, 8, 1, 1), [255, 0, 0, 255]);
    assert_eq!(px(&img, 8, 6, 1), [0, 0, 255, 255]);
    // Glissement vers la droite : B arrive par la gauche.
    let img = transition(&mut e, TransitionFx::Slide { dir: (-1.0, 0.0), t: 0.5 }, true, true);
    assert_eq!(px(&img, 8, 1, 1), [0, 0, 255, 255]);
    assert_eq!(px(&img, 8, 6, 1), [255, 0, 0, 255]);
    // Balayage : A part à gauche ; balayage entrant : B arrive par la droite.
    for swipe_in in [false, true] {
        let img = transition(&mut e, TransitionFx::Swipe { dir: (1.0, 0.0), swipe_in, t: 0.5 }, true, true);
        assert_eq!(px(&img, 8, 1, 1), [255, 0, 0, 255], "{swipe_in}");
        assert_eq!(px(&img, 8, 6, 1), [0, 0, 255, 255], "{swipe_in}");
    }
    // Au début du balayage entrant, tout est encore A.
    let img = transition(&mut e, TransitionFx::Swipe { dir: (1.0, 0.0), swipe_in: true, t: 0.0 }, true, true);
    assert_eq!(px(&img, 8, 6, 1), [255, 0, 0, 255]);
    // Fondu vers le vert : à t = 0,25 (point de bascule 0,5), moitié A,
    // moitié vert, en valeurs sRGB.
    let fx = TransitionFx::FadeToColor { color: 0xFF00FF00, switch_point: 0.5, t: 0.25 };
    let img = transition(&mut e, fx, true, true);
    assert!(near(px(&img, 8, 3, 2), [128, 128, 0, 255]), "{:?}", px(&img, 8, 3, 2));
    // Après la bascule : B.
    let fx = TransitionFx::FadeToColor { color: 0xFF00FF00, switch_point: 0.5, t: 1.0 };
    assert_eq!(px(&transition(&mut e, fx, true, true), 8, 3, 2), [0, 0, 255, 255]);
    // Luma : gauche noire (passe à B), droite blanche (reste A).
    let mut luma = Vec::new();
    for _ in 0..4 {
        for x in 0..8 {
            let v = if x < 4 { 0 } else { 255 };
            luma.extend_from_slice(&[v, v, v, 255]);
        }
    }
    e.upload(99, 8, 4, &luma);
    let fx = TransitionFx::LumaWipe { image: 99, invert: false, softness: 0.0, t: 0.5 };
    let img = transition(&mut e, fx, true, true);
    assert_eq!(px(&img, 8, 1, 1), [0, 0, 255, 255]);
    assert_eq!(px(&img, 8, 6, 1), [255, 0, 0, 255]);
    let fx = TransitionFx::LumaWipe { image: 99, invert: true, softness: 0.0, t: 0.5 };
    let img = transition(&mut e, fx, true, true);
    assert_eq!(px(&img, 8, 1, 1), [255, 0, 0, 255]);
    assert_eq!(px(&img, 8, 6, 1), [0, 0, 255, 255]);
}

/// `stinger_matte_render` : blanc du cache → B, noir → A ; inversé, l'inverse.
#[test]
fn cache_de_piste_du_stinger() {
    let Some(mut e) = engine() else { return };
    let t = e.create_target(8, 4);
    let solid = |x: f32, w: f32, c: u32| Node::Solid {
        xf: Affine2 { tx: x, ..Affine2::IDENTITY },
        width: w,
        height: 4.0,
        color: color_srgb(c),
        blend: Blend::Straight,
        srgb: true,
    };
    for invert in [false, true] {
        let tr = Transition {
            xf: Affine2::IDENTITY,
            width: 8,
            height: 4,
            a: Some(vec![solid(0.0, 8.0, 0xFF0000FF)]),
            b: Some(vec![solid(0.0, 8.0, 0xFFFF0000)]),
            // Moitié gauche blanche, moitié droite noire.
            matte: Some(vec![solid(0.0, 4.0, 0xFFFFFFFF), solid(4.0, 4.0, 0xFF000000)]),
            fx: TransitionFx::StingerMatte { invert },
        };
        e.render(&t, &[Node::Transition(Box::new(tr))]);
        let img = e.read(&t);
        let (left, right) =
            if invert { ([255, 0, 0, 255], [0, 0, 255, 255]) } else { ([0, 0, 255, 255], [255, 0, 0, 255]) };
        assert_eq!(px(&img, 8, 1, 1), left, "inversé : {invert}");
        assert_eq!(px(&img, 8, 6, 1), right, "inversé : {invert}");
    }
}

#[test]
fn courbes_des_transitions() {
    assert_eq!(cubic_ease_in_out(0.0), 0.0);
    assert_eq!(cubic_ease_in_out(0.5), 0.5);
    assert_eq!(cubic_ease_in_out(1.0), 1.0);
    assert!((cubic_ease_in_out(0.25) - 0.0625).abs() < 1e-6);
    assert_eq!(smoothstep(0.0, 0.5, 0.25), 0.5);
}

/// Filtre d'une texture `w × h` dessinée telle quelle à l'origine.
fn filter(tex: TexId, w: u32, h: u32, out: (u32, u32), fx: FilterFx) -> Node {
    Node::Filter(Box::new(Filter {
        xf: Affine2::IDENTITY,
        width: out.0,
        height: out.1,
        in_width: w,
        in_height: h,
        input: vec![Node::Texture {
            xf: Affine2::IDENTITY,
            width: w as f32,
            height: h as f32,
            tex,
            blend: Blend::Straight,
            srgb: true,
            point: false,
        }],
        fx,
        srgb: true,
        premultiplied: true,
        hdr_in: false,
        tonemap: false,
    }))
}

/// Texture 4 × 2 : moitié gauche `a`, moitié droite `b`.
fn halves(e: &mut Engine, id: TexId, a: [u8; 4], b: [u8; 4]) {
    let mut rgba = Vec::new();
    for _y in 0..2 {
        for x in 0..4 {
            rgba.extend_from_slice(if x < 2 { &a } else { &b });
        }
    }
    e.upload(id, 4, 2, &rgba);
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn run(e: &mut Engine, w: u32, h: u32, n: Node) -> Vec<u8> {
    let t = e.create_target(w, h);
    e.render(&t, &[n]);
    e.read(&t)
}

#[test]
fn filtre_rognage_et_defilement() {
    let Some(mut e) = engine() else { return };
    halves(&mut e, 1, RED, GREEN);
    // Moitié droite seule.
    let img =
        run(&mut e, 2, 2, filter(1, 4, 2, (2, 2), FilterFx::Crop { mul: [0.5, 1.0], add: [0.5, 0.0], repeat: false }));
    assert_eq!(px(&img, 2, 0, 0), GREEN);
    assert_eq!(px(&img, 2, 1, 1), GREEN);
    // Hors de l'image : bord transparent (AddressU = Border).
    let img =
        run(&mut e, 2, 2, filter(1, 4, 2, (2, 2), FilterFx::Crop { mul: [0.5, 1.0], add: [0.75, 0.0], repeat: false }));
    assert_eq!(px(&img, 2, 0, 0), GREEN);
    assert_eq!(px(&img, 2, 1, 0), CLEAR);
    // Défilement d'une demi-largeur en boucle (GS_ADDRESS_WRAP).
    let img =
        run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), FilterFx::Crop { mul: [1.0, 1.0], add: [0.5, 0.0], repeat: true }));
    assert_eq!(px(&img, 4, 0, 0), GREEN);
    assert_eq!(px(&img, 4, 1, 0), GREEN);
    assert_eq!(px(&img, 4, 2, 0), RED);
    assert_eq!(px(&img, 4, 3, 1), RED);
}

#[test]
fn filtre_correction_des_couleurs() {
    let Some(mut e) = engine() else { return };
    halves(&mut e, 1, RED, GREEN);
    // Rouge et bleu échangés (lignes de la matrice d'OBS).
    let matrix = [[0.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), FilterFx::ColorMatrix { gamma: 1.0, matrix }));
    assert_eq!(px(&img, 4, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(&img, 4, 3, 1), GREEN);
    // Opacité à 50 % (t.w) : alpha 128, couleur prémultipliée puis
    // remise en alpha droit par la cible.
    let matrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 0.5]];
    let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), FilterFx::ColorMatrix { gamma: 1.0, matrix }));
    let p = px(&img, 4, 0, 0);
    assert!((p[3] as i32 - 128).abs() <= 1, "{p:?}");
}

#[test]
fn filtres_d_incrustation() {
    let Some(mut e) = engine() else { return };
    halves(&mut e, 1, GREEN, RED);
    let key = |v1| FilterFx::ColorKey {
        v1,
        color: [1.0; 4],
        opacity: 1.0,
        contrast: 1.0,
        brightness: 0.0,
        gamma: 1.0,
        key: [0.0, 1.0, 0.0, 1.0],
        similarity: 0.4,
        smoothness: 0.08,
    };
    for v1 in [false, true] {
        let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), key(v1)));
        assert_eq!(px(&img, 4, 0, 0)[3], 0, "v1 = {v1}");
        assert_eq!(px(&img, 4, 3, 0), RED, "v1 = {v1}");
    }
    // Incrustation chromatique : clé verte en (Cb, Cr).
    let chroma = [-0.338572 + 0.501961, -0.398942 + 0.501961];
    let fx = |v1| FilterFx::ChromaKey {
        v1,
        color: [1.0; 4],
        opacity: 1.0,
        contrast: 1.0,
        brightness: 0.0,
        gamma: 1.0,
        chroma,
        pixel_size: [0.25, 0.5],
        similarity: 0.4,
        smoothness: 0.08,
        spill: 0.1,
    };
    for v1 in [false, true] {
        let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), fx(v1)));
        assert_eq!(px(&img, 4, 0, 0)[3], 0, "v1 = {v1}");
        assert_eq!(px(&img, 4, 3, 1), RED, "v1 = {v1}");
    }
    // Incrustation de luminance : le noir disparaît, le blanc reste.
    halves(&mut e, 2, [0, 0, 0, 255], [255, 255, 255, 255]);
    for v1 in [false, true] {
        let fx = FilterFx::LumaKey { v1, max: 1.0, min: 0.1, max_smooth: 0.0, min_smooth: 0.0 };
        let img = run(&mut e, 4, 2, filter(2, 4, 2, (4, 2), fx));
        assert_eq!(px(&img, 4, 0, 0)[3], 0, "v1 = {v1}");
        assert_eq!(px(&img, 4, 3, 0), [255, 255, 255, 255], "v1 = {v1}");
    }
}

#[test]
fn filtre_nettete_sans_bord() {
    let Some(mut e) = engine() else { return };
    halves(&mut e, 1, [128, 128, 128, 255], [128, 128, 128, 255]);
    let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), FilterFx::Sharpen { sharpness: 0.5, width: 4.0, height: 2.0 }));
    assert_eq!(px(&img, 4, 1, 1), [128, 128, 128, 255]);
}

#[test]
fn filtre_masque_et_melange() {
    let Some(mut e) = engine() else { return };
    halves(&mut e, 1, RED, RED);
    // Image : colonne gauche transparente, droite opaque grise.
    halves(&mut e, 9, [0, 0, 0, 0], [128, 128, 128, 255]);
    let mask = |mode| FilterFx::Mask { image: 9, mode, color: [1.0; 4], mul: [1.0, 1.0], add: [0.0, 0.0] };
    let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), mask(0)));
    assert_eq!(px(&img, 4, 0, 0), CLEAR);
    assert_eq!(px(&img, 4, 3, 0), RED);
    // Multiplication : rouge × gris (lu en sRGB) = rouge sombre.
    let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), mask(3)));
    let p = px(&img, 4, 3, 0);
    assert!((p[0] as i32 - 128).abs() <= 1 && p[1] == 0 && p[3] == 255, "{p:?}");
}

#[test]
fn filtre_lut_3d_et_1d() {
    let Some(mut e) = engine() else { return };
    halves(&mut e, 1, RED, GREEN);
    // Cube 2³ qui inverse les couleurs.
    let mut cube = Vec::new();
    for b in 0..2u8 {
        for g in 0..2u8 {
            for r in 0..2u8 {
                cube.extend_from_slice(&[255 - r * 255, 255 - g * 255, 255 - b * 255, 255]);
            }
        }
    }
    e.upload_lut_srgb8(20, 2, &cube);
    for mode in 0..4 {
        let fx = FilterFx::Lut3d {
            lut: 20,
            mode,
            amount: 1.0,
            scale: [0.5; 3],
            offset: [0.25; 3],
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), fx));
        assert_eq!(px(&img, 4, 0, 0), [0, 255, 255, 255], "mode {mode}");
        assert_eq!(px(&img, 4, 3, 0), [255, 0, 255, 255], "mode {mode}");
    }
    // LUT 1D inversée en demi-flottants.
    let one = 0x3C00u16;
    e.upload_lut_f16(21, 2, false, &[one, one, one, one, 0, 0, 0, one]);
    let fx = FilterFx::Lut1d { lut: 21, amount: 1.0, scale: [0.5; 3], offset: [0.25; 3], min: [0.0; 3], max: [1.0; 3] };
    let img = run(&mut e, 4, 2, filter(1, 4, 2, (4, 2), fx));
    assert_eq!(px(&img, 4, 0, 0), [0, 255, 255, 255]);
}

#[test]
fn filtre_mise_a_l_echelle_et_cible_vide() {
    let Some(mut e) = engine() else { return };
    halves(&mut e, 1, RED, GREEN);
    let fx = FilterFx::Scale { kind: ScaleKind::Point, undistort: None };
    let img = run(&mut e, 8, 4, filter(1, 4, 2, (8, 4), fx));
    assert_eq!(px(&img, 8, 0, 0), RED);
    assert_eq!(px(&img, 8, 7, 3), GREEN);
    let fx = FilterFx::Scale { kind: ScaleKind::Bicubic, undistort: Some(1.0) };
    let img = run(&mut e, 8, 4, filter(1, 4, 2, (8, 4), fx));
    assert_eq!(px(&img, 8, 0, 0), RED);
    // Cible sans contenu : rien n'est dessiné.
    let n = Node::Filter(Box::new(Filter {
        xf: Affine2::IDENTITY,
        width: 2,
        height: 2,
        in_width: 2,
        in_height: 2,
        input: Vec::new(),
        fx: FilterFx::Sharpen { sharpness: 0.0, width: 2.0, height: 2.0 },
        srgb: true,
        premultiplied: true,
        hdr_in: false,
        tonemap: false,
    }));
    assert_eq!(px(&run(&mut e, 2, 2, n), 2, 0, 0), CLEAR);
}

#[test]
fn rendu_garde_dans_une_texture() {
    let Some(mut e) = engine() else { return };
    let red = color_srgb(0xFF0000FF);
    e.render_to_texture(
        40,
        2,
        2,
        false,
        &[Node::Solid {
            xf: Affine2::IDENTITY,
            width: 2.0,
            height: 2.0,
            color: red,
            blend: Blend::Straight,
            srgb: true,
        }],
    );
    assert_eq!(e.texture_size(40), Some((2, 2)));
    let img = run(
        &mut e,
        2,
        2,
        Node::Texture {
            xf: Affine2::IDENTITY,
            width: 2.0,
            height: 2.0,
            tex: 40,
            blend: Blend::Premultiplied,
            srgb: true,
            point: false,
        },
    );
    assert_eq!(px(&img, 2, 1, 1), RED);
}

/// Une texture blanche (ou `c`) 2 × 2 passée par « SDR sur HDR » dans une
/// texture étendue, puis par `fx2` (avec ou sans `DrawTonemap`).
fn hdr_chain(e: &mut Engine, c: [u8; 4], sdr: FilterFx, fx2: FilterFx, tonemap: bool) -> [u8; 4] {
    e.upload(30, 2, 2, &[c, c, c, c].concat());
    let first = filter(30, 2, 2, (2, 2), sdr);
    let n = Node::Filter(Box::new(Filter {
        xf: Affine2::IDENTITY,
        width: 2,
        height: 2,
        in_width: 2,
        in_height: 2,
        input: vec![first],
        fx: fx2,
        srgb: true,
        premultiplied: true,
        hdr_in: true,
        tonemap,
    }));
    px(&run(e, 2, 2, n), 2, 1, 1)
}

#[test]
fn espace_etendu_et_mappage_tonal() {
    let Some(mut e) = engine() else { return };
    let white = [255, 255, 255, 255];
    let crop = FilterFx::Crop { mul: [1.0, 1.0], add: [0.0, 0.0], repeat: false };
    let double = FilterFx::SdrOnHdr { multiplier: 2.0, power: 2.4, gamma_power: false };
    // 2,0 gardé dans la texture étendue : rogné tel quel, il sature.
    assert_eq!(hdr_chain(&mut e, white, double.clone(), crop.clone(), false), white);
    // DrawTonemap : Reinhard (2 / 3, puissance 1/2,4, linéarisé) → 215.
    let p = hdr_chain(&mut e, white, double.clone(), crop, true);
    assert!((p[0] as i32 - 215).abs() <= 1 && p[0] == p[1] && p[1] == p[2] && p[3] == 255, "{p:?}");
    // Mappage tonal HDR, Reinhard au blanc SDR (multiplicateur 1) : pareil.
    let tm = FilterFx::HdrTonemap { mode: 0, multiplier: 1.0, input_nits: 4000.0, output_nits: 1000.0 };
    let p = hdr_chain(&mut e, white, double.clone(), tm, false);
    assert!((p[0] as i32 - 215).abs() <= 1, "{p:?}");
    // MaxRGB HDR : 2,0 reste sous la crête de sortie, inchangé (sature).
    let tm = FilterFx::HdrTonemap { mode: 1, multiplier: 300.0 / 10000.0, input_nits: 4000.0, output_nits: 1000.0 };
    assert_eq!(hdr_chain(&mut e, white, double, tm, false)[0], 255);
    // GammaPower 2,4 : gris sRGB 128 → 0,502^2,4 linéaire → 121.
    let gray = [128, 128, 128, 255];
    let power = FilterFx::SdrOnHdr { multiplier: 1.0, power: 2.4, gamma_power: true };
    let crop = FilterFx::Crop { mul: [1.0, 1.0], add: [0.0, 0.0], repeat: false };
    let p = hdr_chain(&mut e, gray, power, crop, false);
    assert!((p[0] as i32 - 121).abs() <= 1, "{p:?}");
}

/// Demi-flottant IEEE (petit-boutiste) en `f32`.
fn half(b: &[u8], i: usize) -> f32 {
    let h = u16::from_le_bytes([b[i * 2], b[i * 2 + 1]]);
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let man = f32::from(h & 0x3ff);
    sign * match exp {
        0 => man / 1024.0 * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

/// Image YUV de test : matrice identité (R = Y, G = Cb, B = Cr) sur [0, 1].
fn yuv_frame<'a>(w: u32, h: u32, luma: &'a [u8], chroma: &'a [u8], cw: u32, ch: u32, wide: bool) -> YuvFrame<'a> {
    let depth = if wide { YuvDepth::P010 } else { YuvDepth::Eight };
    let mut matrix = [0.0; 16];
    for i in 0..4 {
        matrix[i * 5] = 1.0;
    }
    YuvFrame {
        width: w,
        height: h,
        luma,
        chroma,
        chroma_width: cw,
        chroma_height: ch,
        depth,
        kind: YuvKind::Yuv,
        transfer: YuvTransfer::None,
        matrix,
        range_min: [0.0; 3],
        range_max: [1.0; 3],
        flip: false,
        maximum_over_sdr_white_nits: 10000.0 / 300.0,
        hlg_exponent: 0.2,
        hdr_lw: 0.0,
        hdr_lmax: 1000.0,
    }
}

/// Pixels RGBA flottants de la texture `id` après `convert_yuv`.
fn yuv_out(e: &mut Engine, f: &YuvFrame) -> Vec<[f32; 4]> {
    e.convert_yuv(7, f);
    let b = e.read(&e.textures[&7]);
    (0..(f.width * f.height) as usize).map(|p| std::array::from_fn(|c| half(&b, p * 4 + c))).collect()
}

/// `PSP010_*_Reverse` : échantillons 16 bits ramenés à 10, chrominance
/// filtrée (VS420Left_Reverse), retournement ; NV12 8 bits ; Y800.
#[test]
fn conversion_yuv_sur_le_gpu() {
    let Some(mut e) = engine() else { return };
    let le = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    // 4 × 2 en P010 : Y 10 bits décalés de 6 (bits bas parasites ignorés),
    // une ligne de chroma (Cb 400 puis 600, Cr 100 puis 900).
    let luma = le(&[64 << 6, 100 << 6 | 63, 512 << 6, 940 << 6, 1 << 6, 2 << 6, 3 << 6, 4 << 6]);
    let chroma = le(&[400 << 6, 100 << 6, 600 << 6, 900 << 6]);
    let f = yuv_frame(4, 2, &luma, &chroma, 2, 1, true);
    let out = yuv_out(&mut e, &f);
    let near = |a: f32, b: f32| (a - b).abs() <= b.abs() * 1e-3 + 1e-6;
    let code = |c: f32| c / 1023.0;
    // Luminance au texel, 10 bits.
    for (i, c) in [64.0, 100.0, 512.0, 940.0, 1.0, 2.0, 3.0, 4.0].iter().enumerate() {
        assert!(near(out[i][0], code(*c)), "Y {i} : {} / {}", out[i][0], code(*c));
        assert_eq!(out[i][3], 1.0);
    }
    // Chroma : u = (x + 1)/4 sur 2 texels → x = 0 : premier texel, 1 :
    // moitié, 2 : second (puis borné) ; Cb 400 → 500 → 600.
    for (x, cb, cr) in [(0, 400.0, 100.0), (1, 500.0, 500.0), (2, 600.0, 900.0), (3, 600.0, 900.0)] {
        assert!(near(out[x][1], code(cb)) && near(out[x][2], code(cr)), "x {x} : {:?}", out[x]);
    }
    // I010 : 10 bits en bas, chroma filtrée sans retour à 10 bits
    // (Cb 400 et 601 → 500,5).
    let luma = le(&[512, 1023, 0, 64, 1, 2, 3, 4]);
    let chroma = le(&[400, 100, 601, 900]);
    let out = yuv_out(&mut e, &YuvFrame { depth: YuvDepth::I010, ..yuv_frame(4, 2, &luma, &chroma, 2, 1, true) });
    assert!(near(out[0][0], code(512.0)) && near(out[1][0], 1.0), "{:?}", &out[..2]);
    assert!(near(out[1][1], code(500.5)) && near(out[1][2], code(500.0)), "{:?}", out[1]);
    // Retournée : la ligne du bas en haut.
    let out = yuv_out(&mut e, &YuvFrame { flip: true, ..f });
    assert!(near(out[0][0], code(1.0)) && near(out[4][0], code(64.0)), "{:?}", out[0]);

    // Transferts sur un gris 10 bits (512) : la matrice 2020 → 709 garde
    // le gris.
    let gray = le(&[512 << 6; 4]);
    let gc = le(&[512 << 6, 512 << 6]);
    let g = yuv_frame(2, 2, &gray, &gc, 1, 1, true);
    let v = f64::from(512.0f32 / 1023.0);
    let pq = |v: f64| {
        let c = v.powf(1.0 / 78.84375);
        ((c - 0.8359375).max(0.0) / (18.8515625 - 18.6875 * c)).powf(1.0 / 0.1593017578)
    };
    let hlg = |v: f64| {
        let l = if v <= 0.5 { v * v / 3.0 } else { (((v - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.0 };
        l * l.powf(0.2)
    };
    let srgb = |v: f64| ((v + 0.055) / 1.055).powf(2.4);
    for (t, want) in [
        (YuvTransfer::Pq, pq(v) * 10000.0 / 300.0),
        (YuvTransfer::Hlg, hlg(v) * 10000.0 / 300.0),
        (YuvTransfer::Srgb, srgb(v)),
    ] {
        let out = yuv_out(&mut e, &YuvFrame { transfer: t, ..g });
        let got = out[3];
        assert!((f64::from(got[0]) - want).abs() <= want * 2e-3, "{t:?} : {got:?} / {want}");
        assert!(near(got[0], got[1]) && near(got[1], got[2]), "{t:?} : {got:?}");
    }
    // EETF (hdr_lw > hdr_lmax) : le blanc PQ (10 000 nits) ramené à la
    // crête de 1 000 nits.
    let white = le(&[1023 << 6; 4]);
    let wc = le(&[1023 << 6, 1023 << 6]);
    let w = yuv_frame(2, 2, &white, &wc, 1, 1, true);
    let out = yuv_out(&mut e, &YuvFrame { transfer: YuvTransfer::Pq, hdr_lw: 10000.0, ..w });
    let want = 1000.0 / 300.0;
    assert!((out[0][0] - want).abs() <= want * 5e-3, "{:?} / {want}", out[0]);

    // NV12 8 bits : octets / 255, chroma filtrée de même.
    let y8 = [0u8, 51, 102, 255];
    let c8 = [10u8, 20, 30, 40];
    let out = yuv_out(&mut e, &yuv_frame(4, 1, &y8, &c8, 2, 1, false));
    assert!(
        near(out[1][0], 51.0 / 255.0) && near(out[1][1], 20.0 / 255.0) && near(out[1][2], 30.0 / 255.0),
        "{:?}",
        out[1]
    );
    // Y800 partiel en flottant : rien n'est borné (16 → 0, 0 → -16/219).
    let y800 = [16u8, 235, 0, 128];
    let out = yuv_out(&mut e, &YuvFrame { kind: YuvKind::Y800Limited, ..yuv_frame(4, 1, &y800, &[], 1, 1, false) });
    assert!(near(out[0][0], 0.0) && near(out[1][0], 1.0) && near(out[2][0], -16.0 / 219.0), "{out:?}");
    let out = yuv_out(&mut e, &YuvFrame { kind: YuvKind::Y800Full, ..yuv_frame(4, 1, &y800, &[], 1, 1, false) });
    assert!(near(out[3][2], 128.0 / 255.0), "{out:?}");
    // Plan trop court : rien ne change.
    e.convert_yuv(7, &yuv_frame(64, 64, &y800, &[], 1, 1, false));
    assert_eq!(e.texture_size(7), Some((4, 1)));
}

/// Relecture sans attente : l'image arrive après la copie du GPU, identique
/// à la relecture bloquante.
#[test]
fn relecture_sans_attente() {
    let Some(mut e) = engine() else { return };
    let t = e.create_target(300, 7);
    e.render(
        &t,
        &[Node::Solid {
            xf: translate(100.0, 0.0),
            width: 50.0,
            height: 7.0,
            color: color_srgb(0xFF00FF00),
            blend: Blend::Straight,
            srgb: true,
        }],
    );
    let r = e.read_start(&t);
    let img = loop {
        if let Some(img) = e.read_finish(&r, false) {
            break img;
        }
        std::thread::yield_now();
    };
    assert_eq!((r.width, r.height), (300, 7));
    assert_eq!(*img, e.read(&t));
    assert_eq!(px(&img, 300, 120, 3), [0, 255, 0, 255]);
    assert_eq!(px(&img, 300, 99, 3), [0, 0, 0, 0]);
}

/// `opaque.effect` : DrawMultiplyTonemap d'une texture FP16 (écran HDR vers
/// une sortie SDR), Draw d'une texture 8 bits (alpha ignoré), puis le
/// mélange INVDSTCOLOR du curseur monochrome qui inverse le fond.
#[test]
// Constantes de color.effect recopiées telles quelles.
#[allow(clippy::excessive_precision)]
fn effet_opaque_et_curseur_inverse() {
    let Some(mut e) = engine() else { return };
    // (2 ; 0,5 ; 0) et (0,25 ; 1 ; 0,5) en demi-flottants, alpha 0.
    let half = [0x4000u16, 0x3800, 0, 0, 0x3400, 0x3C00, 0x3800, 0];
    let bytes: Vec<u8> = half.iter().flat_map(|h| h.to_le_bytes()).collect();
    e.upload_f16(1, 2, 1, &bytes);
    let t = e.create_target(2, 1);
    let opaque = |tex, multiplier, tonemap| Node::Opaque {
        xf: Affine2::IDENTITY,
        width: 2.0,
        height: 1.0,
        tex,
        multiplier,
        tonemap,
        opaque: true,
    };
    e.render(&t, &[opaque(1, 0.5, true)]);
    let img = e.read(&t);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let to2020 = |v: [f64; 3]| {
        [
            dot(v, [0.62740389593469903, 0.32928303837788370, 0.043313065687417225]),
            dot(v, [0.069097289358232075, 0.91954039507545871, 0.011362315566309178]),
            dot(v, [0.016391438875150280, 0.088013307877225749, 0.89559525324762401]),
        ]
    };
    let to709 = |v: [f64; 3]| {
        [
            dot(v, [1.6604910021084345, -0.58764113878854951, -0.072849863319884883]),
            dot(v, [-0.12455047452159074, 1.1328998971259603, -0.0083494226043694768]),
            dot(v, [-0.018150763354905303, -0.10057889800800739, 1.1187296613629127]),
        ]
    };
    let dec = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let enc = |c: f64| {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    };
    for (i, rgb) in [[2.0, 0.5, 0.0], [0.25, 1.0, 0.5]].into_iter().enumerate() {
        let v = to2020(rgb.map(|c: f64| c * 0.5));
        let v = to709(v.map(|c| dec((c / (c + 1.0)).clamp(0.0, 1.0).powf(1.0 / 2.4))));
        let p = px(&img, 2, i as u32, 0);
        for c in 0..3 {
            assert!(p[c].abs_diff(enc(v[c])) <= 1, "pixel {i} canal {c} : {} au lieu de {}", p[c], enc(v[c]));
        }
        assert_eq!(p[3], 255, "opaque");
    }
    // Draw : texture 8 bits telle quelle, alpha 0 ignoré.
    e.upload(2, 2, 1, &[200, 100, 50, 0, 10, 20, 30, 0]);
    e.render(&t, &[opaque(2, 1.0, false)]);
    let img = e.read(&t);
    assert_eq!((px(&img, 2, 0, 0), px(&img, 2, 1, 0)), ([200, 100, 50, 255], [10, 20, 30, 255]));
    // Curseur monochrome « inversé » (blanc opaque) sur ce fond : 255 - fond.
    e.upload(3, 2, 1, &[255, 255, 255, 255, 0, 0, 0, 0]);
    e.render(
        &t,
        &[
            opaque(2, 1.0, false),
            Node::Texture {
                xf: Affine2::IDENTITY,
                width: 2.0,
                height: 1.0,
                tex: 3,
                blend: Blend::InvDstColor,
                srgb: false,
                point: true,
            },
        ],
    );
    let img = e.read(&t);
    assert_eq!(px(&img, 2, 0, 0)[..3], [55, 155, 205], "inversé");
    assert_eq!(px(&img, 2, 1, 0)[..3], [10, 20, 30], "transparent : fond intact");
    // default.effect de WGC : alpha gardé (texture prémultipliée ici :
    // moitié transparente sur fond transparent).
    e.upload(4, 2, 1, &[128, 0, 0, 128, 0, 0, 0, 0]);
    let t2 = e.create_target(2, 1);
    e.render(
        &t2,
        &[Node::Opaque {
            xf: Affine2::IDENTITY,
            width: 2.0,
            height: 1.0,
            tex: 4,
            multiplier: 1.0,
            tonemap: false,
            opaque: false,
        }],
    );
    let img = e.read(&t2);
    assert_eq!((px(&img, 2, 0, 0)[3], px(&img, 2, 1, 0)[3]), (128, 0), "alpha de WGC");
}

fn obs_effect(rel: &str) -> std::sync::Arc<crate::effect::Effect> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(rel);
    std::sync::Arc::new(crate::effect::create_from_file(&p.to_string_lossy()).unwrap())
}

fn fx_node(
    effect: &std::sync::Arc<crate::effect::Effect>,
    key: u64,
    tech: &str,
    xf: Affine2,
    w: f32,
    h: f32,
) -> crate::EffectNode {
    let technique = effect.techniques.iter().position(|t| t.name == tech).unwrap();
    crate::EffectNode {
        effect: effect.clone(),
        key,
        technique,
        pass: 0,
        values: Vec::new(),
        textures: Vec::new(),
        xf,
        width: w,
        height: h,
        flip: 0,
        blend: Blend::Straight,
        srgb: false,
        view_proj: None,
    }
}

/// Image de test 4×4 aux couleurs variées, alpha compris.
fn motif() -> Vec<u8> {
    (0..16u32)
        .flat_map(|i| [(i * 16) as u8, (255 - i * 9) as u8, (i * 37 % 256) as u8, if i % 5 == 0 { 128 } else { 255 }])
        .collect()
}

#[test]
fn effet_default_comme_le_dessin_natif() {
    let Some(mut e) = engine() else { return };
    let fx = obs_effect("libobs/data/default.effect");
    e.upload(7, 4, 4, &motif());
    let xf = translate(3.0, 2.0);
    let native = e.create_target(10, 8);
    e.render(
        &native,
        &[Node::Texture { xf, width: 4.0, height: 4.0, tex: 7, blend: Blend::Straight, srgb: false, point: false }],
    );
    let mut n = fx_node(&fx, 1, "Draw", xf, 4.0, 4.0);
    n.textures.push(("image".into(), crate::FxTex::Tex(7), false));
    let custom = e.create_target(10, 8);
    e.render(&custom, &[Node::Effect(Box::new(n))]);
    assert_eq!(e.read(&custom), e.read(&native));
}

#[test]
fn effet_solid_et_valeurs() {
    let Some(mut e) = engine() else { return };
    let fx = obs_effect("libobs/data/solid.effect");
    let mut n = fx_node(&fx, 2, "Solid", translate(2.0, 1.0), 3.0, 2.0);
    let color: Vec<u8> = [1.0f32, 0.0, 0.0, 1.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    n.values.push(("color".into(), color));
    let t = e.create_target(8, 4);
    e.render(&t, &[Node::Effect(Box::new(n))]);
    let img = e.read(&t);
    assert_eq!(px(&img, 8, 1, 1), [0, 0, 0, 0]);
    assert_eq!(px(&img, 8, 2, 1), [255, 0, 0, 255]);
    assert_eq!(px(&img, 8, 4, 2), [255, 0, 0, 255]);
    assert_eq!(px(&img, 8, 5, 2), [0, 0, 0, 0]);
    assert_eq!(px(&img, 8, 4, 3), [0, 0, 0, 0]);
}

#[test]
fn effet_ecrit_par_un_script() {
    let Some(mut e) = engine() else { return };
    // HLSL d'OBS : mul, lerp, saturate, fmod, sincos, bool, tableau.
    let src = r#"
uniform float4x4 ViewProj;
uniform texture2d image;
uniform float amount = 0.5;
uniform bool invert;
uniform float4 tint = {1.0, 0.5, 0.25, 1.0};
sampler_state pt { Filter = Point; AddressU = Clamp; AddressV = Clamp; };
struct VertData { float4 pos : POSITION; float2 uv : TEXCOORD0; };
VertData VSMain(VertData v)
{
	VertData o;
	o.pos = mul(float4(v.pos.xyz, 1.0), ViewProj);
	o.uv = v.uv;
	return o;
}
float4 PSMain(VertData v) : TARGET
{
	float4 c = image.Sample(pt, v.uv);
	float s, k;
	sincos(0.0, s, k);
	float3 rgb = invert ? (1.0 - c.rgb) : c.rgb;
	rgb = lerp(rgb, rgb * tint.rgb, amount * k + s);
	return float4(saturate(rgb + fmod(-0.5, 1.0) + 0.5), c.a);
}
technique Draw { pass { vertex_shader = VSMain(v); pixel_shader = PSMain(v); } }
"#;
    let fx = std::sync::Arc::new(crate::effect::create(src, "script", &|_| None).unwrap());
    e.upload(9, 2, 1, &[200, 100, 40, 255, 0, 255, 0, 255]);
    let mut n = fx_node(&fx, 3, "Draw", Affine2::IDENTITY, 2.0, 1.0);
    n.textures.push(("image".into(), crate::FxTex::Tex(9), false));
    n.values.push(("invert".into(), 1i32.to_le_bytes().to_vec()));
    let t = e.create_target(2, 1);
    e.render(&t, &[Node::Effect(Box::new(n))]);
    let img = e.read(&t);
    // inverse (55, 155, 215) puis mélange à 50 % avec ×(1, 0,5, 0,25) ;
    // fmod(-0,5, 1) = -0,5 (HLSL) annulé par + 0,5.
    let f = |c: f32, k: f32| ((c / 255.0) * (1.0 - 0.5 + 0.5 * k) * 255.0).round() as u8;
    let want = [f(55.0, 1.0), f(155.0, 0.5), f(215.0, 0.25), 255];
    let got = px(&img, 2, 0, 0);
    for i in 0..4 {
        assert!((got[i] as i32 - want[i] as i32).abs() <= 1, "{got:?} / {want:?}");
    }
}

/// Partage avec l'encodeur créé puis moteur libéré sans aucune image :
/// wgpu décharge `d3d12.dll` avec son instance, les objets Direct3D 12 du
/// partage ne doivent pas être relâchés après (le programme plantait).
#[cfg(windows)]
#[test]
fn partage_libere_sans_image() {
    for _ in 0..2 {
        let Some(mut e) = Engine::headless() else { return };
        let dev = e.shared_device();
        drop(e);
        drop(dev);
    }
}
