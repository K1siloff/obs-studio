//! Images asynchrones de libobs converties en RGBA sur le processeur :
//! matrices de `media-io/video-matrices.c`
//! (`video_format_get_parameters_for_format`) et techniques « _Reverse »
//! de `format_conversion.effect` choisies par `get_convert_type`
//! (`obs-source.c`). Les échantillonnages du GPU sont refaits à
//! l'identique : luminance lue au texel (`Load`), chrominance filtrée
//! en bilinéaire (`def_sampler`, coordonnées décalées de `width_x2_i`),
//! poids sur 8 bits de sous-texel comme le matériel.

/// `enum video_colorspace`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSpace {
    #[default]
    Default,
    Bt601,
    Bt709,
    Srgb,
    Pq2100,
    Hlg2100,
}

/// `enum video_range_type`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    Default,
    Partial,
    Full,
}

/// Formats que les sources asynchrones donnent ici (`enum video_format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    I420,
    Nv12,
    Yvyu,
    Yuy2,
    Uyvy,
    Y800,
    Bgra,
    Bgrx,
    Rgba,
    I422,
}

impl Format {
    /// `format_is_yuv`
    pub fn is_yuv(self) -> bool {
        matches!(self, Self::I420 | Self::Nv12 | Self::Yvyu | Self::Yuy2 | Self::Uyvy | Self::I422)
    }
}

/// `resolve_video_range` : plage partielle par défaut pour le YUV.
pub fn resolve_range(format: Format, range: Range) -> Range {
    match range {
        Range::Default if format.is_yuv() => Range::Partial,
        Range::Default => Range::Full,
        r => r,
    }
}

/// Matrice et bornes d'une image (`color_matrix`, `color_range_min`,
/// `color_range_max`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub matrix: [f32; 16],
    pub range_min: [f32; 3],
    pub range_max: [f32; 3],
}

/// `vec3_dot` (SSE) : (x·x' + z·z') + y·y'.
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[2] * b[2]) + a[1] * b[1]
}

/// `initialize_matrix`
fn initialize_matrix(
    kb: f32,
    kr: f32,
    bit_range_max: f32,
    range_min: [f32; 3],
    range_max: [f32; 3],
    black: [f32; 3],
) -> [f32; 16] {
    let yvals = range_max[0] - range_min[0];
    let uvals = (range_max[1] - range_min[1]) / 2.0;
    let vvals = (range_max[2] - range_min[2]) / 2.0;
    let yscale = bit_range_max / yvals;
    let uscale = bit_range_max / uvals;
    let vscale = bit_range_max / vvals;
    let kg = 1.0 - kb - kr;
    let x = [yscale, 0.0, vscale * (1.0 - kr)];
    let y = [yscale, uscale * (kb - 1.0) * kb / kg, vscale * (kr - 1.0) * kr / kg];
    let z = [yscale, uscale * (1.0 - kb), 0.0];
    let offsets = [-black[0] / bit_range_max, -black[1] / bit_range_max, -black[2] / bit_range_max];
    [
        x[0],
        x[1],
        x[2],
        dot3(offsets, x),
        y[0],
        y[1],
        y[2],
        dot3(offsets, y),
        z[0],
        z[1],
        z[2],
        dot3(offsets, z),
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// `video_format_get_parameters_for_bpc` (calculé à la demande, comme
/// `initialize_matrices` le fait une fois pour toutes).
pub fn parameters_for_bpc(cs: ColorSpace, range: Range, bpc: u32) -> Params {
    let (kb, kr) = match cs {
        ColorSpace::Bt601 => (0.114f32, 0.299f32),
        ColorSpace::Pq2100 | ColorSpace::Hlg2100 => (0.0593, 0.2627),
        _ => (0.0722, 0.2126),
    };
    let bpc = bpc.clamp(8, 16);
    let mut min_value = 16.0f32;
    let mut max_luma = 235.0f32;
    let mut max_chroma = 240.0f32;
    let mut size = 256.0f32;
    for _ in 8..bpc {
        min_value *= 2.0;
        max_luma *= 2.0;
        max_chroma *= 2.0;
        size *= 2.0;
    }
    let mid_chroma = 0.5 * (min_value + max_chroma);
    let range_max = size - 1.0;
    let full = range == Range::Full;
    let matrix = if full {
        initialize_matrix(kb, kr, range_max, [0.0; 3], [range_max; 3], [0.0, mid_chroma, mid_chroma])
    } else {
        initialize_matrix(
            kb,
            kr,
            range_max,
            [min_value; 3],
            [max_luma, max_chroma, max_chroma],
            [min_value, mid_chroma, mid_chroma],
        )
    };
    let (range_min, range_max) = if full {
        ([0.0; 3], [1.0; 3])
    } else {
        ([min_value / range_max; 3], [max_luma / range_max, max_chroma / range_max, max_chroma / range_max])
    };
    Params { matrix, range_min, range_max }
}

/// `video_format_get_parameters_for_format` (formats 8 bits ici).
pub fn parameters(cs: ColorSpace, range: Range) -> Params {
    parameters_for_bpc(cs, range, 8)
}

/// Plans d'une image (`frame.data`, `frame.linesize`).
#[derive(Clone, Copy, Debug)]
pub struct Planes<'a> {
    pub data: [&'a [u8]; 3],
    pub linesize: [usize; 3],
}

/// Une composante 8 bits d'une texture (R8, ou un canal d'une texture
/// à plusieurs octets par texel).
#[derive(Clone, Copy)]
struct Channel<'a> {
    data: &'a [u8],
    linesize: usize,
    width: usize,
    height: usize,
    step: usize,
    offset: usize,
}

impl Channel<'_> {
    fn load(&self, x: usize, y: usize) -> f32 {
        f32::from(self.data[y * self.linesize + x * self.step + self.offset]) / 255.0
    }

    fn fits(&self) -> bool {
        self.width == 0
            || self.height == 0
            || (self.height - 1) * self.linesize + (self.width - 1) * self.step + self.offset < self.data.len()
    }
}

/// Position de filtrage bilinéaire sur un axe : texels voisins (bornés,
/// `Clamp`) et poids du second, sur 8 bits de sous-texel.
#[derive(Clone, Copy)]
struct Tap {
    i0: usize,
    i1: usize,
    w: f32,
}

fn tap(coord: f32, size: usize) -> Tap {
    let t = coord * size as f32 - 0.5;
    let f = t.floor();
    let w = ((t - f) * 256.0).round() / 256.0;
    let last = size as i64 - 1;
    let i = f as i64;
    Tap { i0: i.clamp(0, last) as usize, i1: (i + 1).clamp(0, last) as usize, w }
}

fn sample(c: &Channel, tx: Tap, ty: Tap) -> f32 {
    let a = c.load(tx.i0, ty.i0);
    let b = c.load(tx.i1, ty.i0);
    let top = a + (b - a) * tx.w;
    let a = c.load(tx.i0, ty.i1);
    let b = c.load(tx.i1, ty.i1);
    let bottom = a + (b - a) * tx.w;
    top + (bottom - top) * ty.w
}

/// `YUV_to_RGB`
fn yuv_to_rgb(p: &Params, yuv: [f32; 3]) -> [f32; 3] {
    let yuv = [
        yuv[0].clamp(p.range_min[0], p.range_max[0]),
        yuv[1].clamp(p.range_min[1], p.range_max[1]),
        yuv[2].clamp(p.range_min[2], p.range_max[2]),
    ];
    let m = &p.matrix;
    let row = |o: usize| (m[o] * yuv[0] + m[o + 1] * yuv[1] + m[o + 2] * yuv[2]) + m[o + 3];
    [row(0), row(4), row(8)]
}

/// Écriture dans la cible 8 bits (UNORM).
fn unorm(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Convertit une image en RGBA 8 bits de haut en bas (`flip` la
/// retourne), alpha droit. `None` si un plan est trop court ou si le
/// format n'a pas de conversion.
pub fn convert(
    format: Format,
    width: u32,
    height: u32,
    planes: &Planes,
    params: &Params,
    full_range: bool,
    flip: bool,
) -> Option<Vec<u8>> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let hw = w.div_ceil(2);
    let hh = h.div_ceil(2);
    let chan = |plane: usize, width: usize, height: usize, step: usize, offset: usize| Channel {
        data: planes.data[plane],
        linesize: planes.linesize[plane],
        width,
        height,
        step,
        offset,
    };
    let mut out = vec![0u8; w * h * 4];
    // Coordonnées de chrominance : u = (x + 0,5)/w + 0,5/w, v = (y + 0,5)/h.
    let cu = |x: usize| (x as f32 + 0.5) / w as f32 + 0.5 / w as f32;
    let cv = |y: usize| (y as f32 + 0.5) / h as f32;
    let row_of = |y: usize| if flip { h - 1 - y } else { y };
    match format {
        Format::I420 | Format::I422 | Format::Nv12 => {
            let ch = if format == Format::I422 { h } else { hh };
            let y_plane = chan(0, w, h, 1, 0);
            let (cb, cr) = if format == Format::Nv12 {
                (chan(1, hw, ch, 2, 0), chan(1, hw, ch, 2, 1))
            } else {
                (chan(1, hw, ch, 1, 0), chan(2, hw, ch, 1, 0))
            };
            if !y_plane.fits() || !cb.fits() || !cr.fits() {
                return None;
            }
            let xs: Vec<Tap> = (0..w).map(|x| tap(cu(x), hw)).collect();
            for y in 0..h {
                let ty = tap(cv(y), ch);
                let dst = &mut out[row_of(y) * w * 4..][..w * 4];
                for (x, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let yuv = [y_plane.load(x, y), sample(&cb, xs[x], ty), sample(&cr, xs[x], ty)];
                    let rgb = yuv_to_rgb(params, yuv);
                    px.copy_from_slice(&[unorm(rgb[0]), unorm(rgb[1]), unorm(rgb[2]), 255]);
                }
            }
        }
        Format::Yuy2 | Format::Yvyu | Format::Uyvy => {
            // Texels BGRA de deux pixels : octets Y0 U Y1 V (YUY2),
            // Y0 V Y1 U (YVYU), U Y0 V Y1 (UYVY).
            let (y0, y1, u, v) = match format {
                Format::Yuy2 => (0, 2, 1, 3),
                Format::Yvyu => (0, 2, 3, 1),
                _ => (1, 3, 0, 2),
            };
            let luma = [chan(0, hw, h, 4, y0), chan(0, hw, h, 4, y1)];
            let cb = chan(0, hw, h, 4, u);
            let cr = chan(0, hw, h, 4, v);
            if !luma[0].fits() || !luma[1].fits() {
                return None;
            }
            let xs: Vec<Tap> = (0..w).map(|x| tap(cu(x), hw)).collect();
            for y in 0..h {
                let ty = tap(cv(y), h);
                let dst = &mut out[row_of(y) * w * 4..][..w * 4];
                for (x, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let yuv = [luma[x & 1].load(x / 2, y), sample(&cb, xs[x], ty), sample(&cr, xs[x], ty)];
                    let rgb = yuv_to_rgb(params, yuv);
                    px.copy_from_slice(&[unorm(rgb[0]), unorm(rgb[1]), unorm(rgb[2]), 255]);
                }
            }
        }
        Format::Y800 => {
            let c = chan(0, w, h, 1, 0);
            if !c.fits() {
                return None;
            }
            for y in 0..h {
                let dst = &mut out[row_of(y) * w * 4..][..w * 4];
                for (x, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let l = c.load(x, y);
                    // `PSY800_Limited` / `PSY800_Full`
                    let v = unorm(if full_range { l } else { (255.0 / 219.0) * l - (16.0 / 219.0) });
                    px.copy_from_slice(&[v, v, v, 255]);
                }
            }
        }
        Format::Bgra | Format::Bgrx | Format::Rgba => {
            let c = chan(0, w, h, 4, 0);
            if !c.fits() || (h - 1) * c.linesize + w * 4 > c.data.len() {
                return None;
            }
            let (r, b) = if format == Format::Rgba { (0, 2) } else { (2, 0) };
            for y in 0..h {
                let src = &c.data[y * c.linesize..][..w * 4];
                let dst = &mut out[row_of(y) * w * 4..][..w * 4];
                for (s, px) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0) {
                    let a = if format == Format::Bgrx { 255 } else { s[3] };
                    let mut rgb = [s[r], s[1], s[b]];
                    if !full_range {
                        // `PSRGB_Limited`
                        for v in &mut rgb {
                            *v = unorm((255.0 / 219.0) * (f32::from(*v) / 255.0) - (16.0 / 219.0));
                        }
                    }
                    px.copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Matrices de `video-matrices.c` relevées dans OBS (`LOG_MATRICES`)
    /// pour le 709 partiel : 1,164384 / 1,792741 / -0,972945…
    #[test]
    fn matrices_de_libobs() {
        let p = parameters(ColorSpace::Bt709, Range::Partial);
        let m = p.matrix;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        assert!(near(m[0], 1.164_383_6), "{}", m[0]);
        assert!(near(m[2], 1.792_741_1), "{}", m[2]);
        assert!(near(m[3], -0.972_945_1), "{}", m[3]);
        assert!(near(m[5], -0.213_248_6), "{}", m[5]);
        assert!(near(m[6], -0.532_909_3), "{}", m[6]);
        assert!(near(m[9], 2.112_401_8), "{}", m[9]);
        assert!(near(m[11], -1.133_402_2), "{}", m[11]);
        assert!(near(p.range_min[0], 16.0 / 255.0));
        assert!(near(p.range_max[1], 240.0 / 255.0));
        // Plage complète 601 : y + 1,402·(v − 0,5)…
        let f = parameters(ColorSpace::Bt601, Range::Full).matrix;
        assert!(near(f[0], 1.0) && near(f[2], 1.402) && near(f[3], -0.703_749), "{f:?}");
        // Défaut et sRGB valent le 709, HLG le PQ.
        assert_eq!(parameters(ColorSpace::Default, Range::Full), parameters(ColorSpace::Bt709, Range::Full));
        assert_eq!(parameters(ColorSpace::Srgb, Range::Partial), parameters(ColorSpace::Bt709, Range::Partial));
        assert_eq!(parameters_for_bpc(ColorSpace::Hlg2100, Range::Full, 10).matrix, {
            parameters_for_bpc(ColorSpace::Pq2100, Range::Full, 10).matrix
        });
    }

    #[test]
    fn plage_par_defaut() {
        assert_eq!(resolve_range(Format::Nv12, Range::Default), Range::Partial);
        assert_eq!(resolve_range(Format::Y800, Range::Default), Range::Full);
        assert_eq!(resolve_range(Format::Bgrx, Range::Default), Range::Full);
        assert_eq!(resolve_range(Format::Yuy2, Range::Full), Range::Full);
    }

    /// Gris neutre et couleurs pures du 709 partiel : noir 16, blanc 235.
    #[test]
    fn couleurs_connues() {
        let p = parameters(ColorSpace::Bt709, Range::Partial);
        let one = |y: u8, u: u8, v: u8| {
            let yp = [y, y];
            let (up, vp) = ([u], [v]);
            let planes = Planes { data: [&yp, &up, &vp], linesize: [2, 1, 1] };
            convert(Format::I420, 2, 1, &planes, &p, false, false).unwrap()
        };
        assert_eq!(&one(16, 128, 128)[..4], &[0, 0, 0, 255]);
        assert_eq!(&one(235, 128, 128)[..4], &[255, 255, 255, 255]);
        assert_eq!(&one(126, 128, 128)[..4], &[128, 128, 128, 255]);
        // Rouge 709 : Y 63, U 102, V 240.
        let r = one(63, 102, 240);
        assert!(r[0] >= 254 && r[1] <= 1 && r[2] <= 1, "{r:?}");
        // Valeurs hors plage bornées (`clamp` du shader).
        assert_eq!(&one(0, 128, 128)[..4], &[0, 0, 0, 255]);
    }

    /// La chrominance est filtrée comme le GPU : pixel pair au texel,
    /// pixel impair à mi-chemin du suivant ; verticalement à ¼ et ¾.
    #[test]
    fn chroma_filtree_comme_le_gpu() {
        let p = parameters(ColorSpace::Bt709, Range::Full);
        // 4×4 en NV12, Y à 64, U en dégradé, V neutre.
        let y = [64u8; 16];
        let uv = [100u8, 128, 200, 128, 180, 128, 40, 128];
        let planes = Planes { data: [&y, &uv, &[]], linesize: [4, 4, 0] };
        let out = convert(Format::Nv12, 4, 4, &planes, &p, true, false).unwrap();
        let b = |x: usize, y: usize| out[(y * 4 + x) * 4 + 2];
        // Bleu = y + 1,8556·(u − 128/255) : u = 100, (100+200)/2, 200,
        // 200 (bord borné).
        let blue = |u: f32| unorm(64.0 / 255.0 + 1.8556 * (u / 255.0 - 128.0 / 255.0));
        assert_eq!([b(0, 0), b(1, 0), b(2, 0), b(3, 0)], [12, 105, 198, 198]);
        assert_eq!(b(1, 0), blue(150.0));
        // Ligne 1 : ¾ de la ligne 0 de chroma, ¼ de la ligne 1 ;
        // ligne 2 : l'inverse.
        assert_eq!(b(0, 1), blue(0.75 * 100.0 + 0.25 * 180.0));
        assert_eq!(b(0, 2), blue(0.25 * 100.0 + 0.75 * 180.0));
        assert_eq!([b(0, 1), b(0, 2)], [49, 123]);
    }

    #[test]
    fn formats_emballes_et_rgb() {
        let p = parameters(ColorSpace::Bt709, Range::Full);
        // YUY2 : Y0 U Y1 V ; UYVY : U Y0 V Y1 ; mêmes pixels attendus.
        let yuy2 = [10u8, 128, 200, 128];
        let uyvy = [128u8, 10, 128, 200];
        let yvyu = [10u8, 128, 200, 128];
        for (f, d) in [(Format::Yuy2, &yuy2), (Format::Uyvy, &uyvy), (Format::Yvyu, &yvyu)] {
            let planes = Planes { data: [d, &[], &[]], linesize: [4, 0, 0] };
            let out = convert(f, 2, 1, &planes, &p, true, false).unwrap();
            assert_eq!(out, [10, 10, 10, 255, 200, 200, 200, 255], "{f:?}");
        }
        // BGRX de bas en haut retourné, BGRA garde l'alpha.
        let bgra = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let planes = Planes { data: [&bgra, &[], &[]], linesize: [4, 0, 0] };
        let out = convert(Format::Bgra, 1, 2, &planes, &p, true, true).unwrap();
        assert_eq!(out, [7, 6, 5, 8, 3, 2, 1, 4]);
        let out = convert(Format::Bgrx, 1, 2, &planes, &p, true, false).unwrap();
        assert_eq!(out, [3, 2, 1, 255, 7, 6, 5, 255]);
        // Y800 partiel : 16 → 0, 235 → 255.
        let y8 = [16u8, 235];
        let planes = Planes { data: [&y8, &[], &[]], linesize: [2, 0, 0] };
        let out = convert(Format::Y800, 2, 1, &planes, &p, false, false).unwrap();
        assert_eq!(out, [0, 0, 0, 255, 255, 255, 255, 255]);
        // Plan trop court : pas d'image.
        assert!(convert(Format::Y800, 4, 4, &planes, &p, true, false).is_none());
    }
}
