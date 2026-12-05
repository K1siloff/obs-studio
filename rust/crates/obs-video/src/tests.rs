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
