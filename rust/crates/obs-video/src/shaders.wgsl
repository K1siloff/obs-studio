// Effets de libobs (default.effect, solid.effect, bicubic_scale.effect,
// lanczos_scale.effect, area.effect, bilinear_lowres_scale.effect) en WGSL,
// pour l'espace sRGB (SDR) : techniques Draw, DrawUpscale et Solid.

struct U {
    // Matrice de dessin : a, b, c, d (x' = a x + c y + tx, y' = b x + d y + ty).
    m: vec4<f32>,
    // tx, ty, largeur et hauteur de la cible.
    t: vec4<f32>,
    // Largeur et hauteur du quadrilatère, largeur et hauteur de la texture.
    size: vec4<f32>,
    // Couleur de Solid.
    color: vec4<f32>,
    // 1 / largeur et 1 / hauteur de la texture (base_dimension_i).
    inv: vec4<f32>,
    // Coordonnées de texture : u0, v0, u1, v1.
    uv: vec4<f32>,
    // Paramètres des transitions et des filtres.
    p: vec4<f32>,
    // Paramètres supplémentaires des filtres (matrice, couleurs, LUT).
    q0: vec4<f32>,
    q1: vec4<f32>,
    q2: vec4<f32>,
    q3: vec4<f32>,
    q4: vec4<f32>,
    q5: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
// B d'une transition, image de luma.
@group(0) @binding(3) var image_b: texture_2d<f32>;
@group(0) @binding(4) var image_l: texture_2d<f32>;
// LUT 3D du filtre « Appliquer une LUT ».
@group(0) @binding(5) var image_v: texture_3d<f32>;

struct VertOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertOut {
    // Bande de deux triangles : (0,0) (1,0) (0,1) (1,1), comme gs_draw_sprite.
    let k = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    let p = k * u.size.xy;
    let x = p.x * u.m.x + p.y * u.m.z + u.t.x;
    let y = p.x * u.m.y + p.y * u.m.w + u.t.y;
    var o: VertOut;
    o.pos = vec4<f32>(x / u.t.z * 2.0 - 1.0, 1.0 - y / u.t.w * 2.0, 0.0, 1.0);
    o.uv = mix(u.uv.xy, u.uv.zw, k);
    return o;
}

@fragment
fn fs_solid(v: VertOut) -> @location(0) vec4<f32> {
    return u.color;
}

// PSDrawBare
@fragment
fn fs_draw(v: VertOut) -> @location(0) vec4<f32> {
    return textureSample(image, samp, v.uv);
}

fn load(c: vec2<f32>) -> vec4<f32> {
    return textureLoad(image, vec2<i32>(c), 0);
}

// bicubic_scale.effect : « bicubic sharper », B = 0, C = 0,75.
fn weight4(x: f32) -> vec4<f32> {
    return vec4<f32>(
        ((-0.75 * x + 1.5) * x - 0.75) * x,
        (1.25 * x - 2.25) * x * x + 1.0,
        ((-1.25 * x + 1.5) * x + 0.75) * x,
        (0.75 * x - 0.75) * x * x);
}

@fragment
fn fs_bicubic(v: VertOut) -> @location(0) vec4<f32> {
    let base = u.size.zw;
    let base_i = u.inv.xy;
    let pos = v.uv * base;
    let pos1 = floor(pos - 0.5) + 0.5;
    let f = pos - pos1;
    let rowtaps = weight4(f.x);
    let coltaps = weight4(f.y);
    let uv1 = pos1 * base_i;
    let uv0 = uv1 - base_i;
    let uv2 = uv1 + base_i;
    let uv3 = uv2 + base_i;

    let u_weight_sum = rowtaps.y + rowtaps.z;
    let u_middle = uv1.x + rowtaps.z * base_i.x / u_weight_sum;
    let v_weight_sum = coltaps.y + coltaps.z;
    let v_middle = uv1.y + coltaps.z * base_i.y / v_weight_sum;

    let tl = vec2<f32>(vec2<i32>(max(uv0 * base, vec2<f32>(0.5))));
    let br = vec2<f32>(vec2<i32>(min(uv3 * base, base - 0.5)));

    let s_top = textureSample(image, samp, vec2<f32>(u_middle, uv0.y));
    let s_ml = textureSample(image, samp, vec2<f32>(uv0.x, v_middle));
    let s_mm = textureSample(image, samp, vec2<f32>(u_middle, v_middle));
    let s_mr = textureSample(image, samp, vec2<f32>(uv3.x, v_middle));
    let s_bot = textureSample(image, samp, vec2<f32>(u_middle, uv3.y));

    var top = load(tl) * rowtaps.x;
    top += s_top * u_weight_sum;
    top += load(vec2<f32>(br.x, tl.y)) * rowtaps.w;
    var total = top * coltaps.x;

    var middle = s_ml * rowtaps.x;
    middle += s_mm * u_weight_sum;
    middle += s_mr * rowtaps.w;
    total += middle * v_weight_sum;

    var bottom = load(vec2<f32>(tl.x, br.y)) * rowtaps.x;
    bottom += s_bot * u_weight_sum;
    bottom += load(br) * rowtaps.w;
    total += bottom * coltaps.w;
    return total;
}

// lanczos_scale.effect
fn lweight(x: f32) -> f32 {
    let x_pi = x * 3.141592654;
    return 3.0 * sin(x_pi) * sin(x_pi * (1.0 / 3.0)) / (x_pi * x_pi);
}

struct Taps {
    t012: vec3<f32>,
    t345: vec3<f32>,
};

fn weight6(f_neg: f32) -> Taps {
    var t: Taps;
    // min : NaN remplacé par 1.
    t.t012 = vec3<f32>(lweight(f_neg - 2.0), lweight(f_neg - 1.0), min(1.0, lweight(f_neg)));
    t.t345 = vec3<f32>(lweight(f_neg + 1.0), lweight(f_neg + 2.0), lweight(f_neg + 3.0));
    let sum = t.t012.x + t.t012.y + t.t012.z + t.t345.x + t.t345.y + t.t345.z;
    let sum_i = 1.0 / sum;
    t.t012 = t.t012 * sum_i;
    t.t345 = t.t345 * sum_i;
    return t;
}

@fragment
fn fs_lanczos(v: VertOut) -> @location(0) vec4<f32> {
    let base = u.size.zw;
    let base_i = u.inv.xy;
    let pos = v.uv * base;
    let pos2 = floor(pos - 0.5) + 0.5;
    let f_neg = pos2 - pos;
    let row = weight6(f_neg.x);
    let col = weight6(f_neg.y);

    let uv2 = pos2 * base_i;
    let uv1 = uv2 - base_i;
    let uv0 = uv1 - base_i;
    let uv3 = uv2 + base_i;
    let uv4 = uv3 + base_i;
    let uv5 = uv4 + base_i;

    let u_weight_sum = row.t012.z + row.t345.x;
    let u_middle = uv2.x + row.t345.x * base_i.x / u_weight_sum;
    let v_weight_sum = col.t012.z + col.t345.x;
    let v_middle = uv2.y + col.t345.x * base_i.y / v_weight_sum;

    let limit = base - 0.5;
    let c0 = vec2<f32>(vec2<i32>(max(uv0 * base, vec2<f32>(0.5))));
    let c1 = vec2<f32>(vec2<i32>(max(uv1 * base, vec2<f32>(0.5))));
    let c4 = vec2<f32>(vec2<i32>(min(uv4 * base, limit)));
    let c5 = vec2<f32>(vec2<i32>(min(uv5 * base, limit)));

    let s0 = textureSample(image, samp, vec2<f32>(u_middle, uv0.y));
    let s1 = textureSample(image, samp, vec2<f32>(u_middle, uv1.y));
    let m0 = textureSample(image, samp, vec2<f32>(uv0.x, v_middle));
    let m1 = textureSample(image, samp, vec2<f32>(uv1.x, v_middle));
    let mm = textureSample(image, samp, vec2<f32>(u_middle, v_middle));
    let m4 = textureSample(image, samp, vec2<f32>(uv4.x, v_middle));
    let m5 = textureSample(image, samp, vec2<f32>(uv5.x, v_middle));
    let s4 = textureSample(image, samp, vec2<f32>(u_middle, uv4.y));
    let s5 = textureSample(image, samp, vec2<f32>(u_middle, uv5.y));

    var row0 = load(c0) * row.t012.x;
    row0 += load(vec2<f32>(c1.x, c0.y)) * row.t012.y;
    row0 += s0 * u_weight_sum;
    row0 += load(vec2<f32>(c4.x, c0.y)) * row.t345.y;
    row0 += load(vec2<f32>(c5.x, c0.y)) * row.t345.z;
    var total = row0 * col.t012.x;

    var row1 = load(vec2<f32>(c0.x, c1.y)) * row.t012.x;
    row1 += load(vec2<f32>(c1.x, c1.y)) * row.t012.y;
    row1 += s1 * u_weight_sum;
    row1 += load(vec2<f32>(c4.x, c1.y)) * row.t345.y;
    row1 += load(vec2<f32>(c5.x, c1.y)) * row.t345.z;
    total += row1 * col.t012.y;

    var row23 = m0 * row.t012.x;
    row23 += m1 * row.t012.y;
    row23 += mm * u_weight_sum;
    row23 += m4 * row.t345.y;
    row23 += m5 * row.t345.z;
    total += row23 * v_weight_sum;

    var row4 = load(vec2<f32>(c0.x, c4.y)) * row.t012.x;
    row4 += load(vec2<f32>(c1.x, c4.y)) * row.t012.y;
    row4 += s4 * u_weight_sum;
    row4 += load(vec2<f32>(c4.x, c4.y)) * row.t345.y;
    row4 += load(vec2<f32>(c5.x, c4.y)) * row.t345.z;
    total += row4 * col.t345.y;

    var row5 = load(vec2<f32>(c0.x, c5.y)) * row.t012.x;
    row5 += load(vec2<f32>(c1.x, c5.y)) * row.t012.y;
    row5 += s5 * u_weight_sum;
    row5 += load(vec2<f32>(c4.x, c5.y)) * row.t345.y;
    row5 += load(c5) * row.t345.z;
    total += row5 * col.t345.z;
    return total;
}

// area.effect : DrawArea (réduction)
@fragment
fn fs_area(v: VertOut) -> @location(0) vec4<f32> {
    let base = u.size.zw;
    let base_i = u.inv.xy;
    let uv = v.uv;
    let uv_delta = vec2<f32>(dpdx(uv.x), dpdy(uv.y));
    let uv_min = uv - 0.5 * uv_delta;
    let uv_max = uv_min + uv_delta;
    let load_index_begin = floor(uv_min * base);
    let load_index_end = ceil(uv_max * base);
    let target_dimension = 1.0 / uv_delta;
    let target_pos = uv * target_dimension;
    let target_pos_min = target_pos - 0.5;
    let target_pos_max = target_pos + 0.5;
    let scale = base_i * target_dimension;
    var total_color = vec4<f32>(0.0);
    var load_index_y = load_index_begin.y;
    loop {
        let source_y_min = load_index_y * scale.y;
        let source_y_max = source_y_min + scale.y;
        let y_min = max(source_y_min, target_pos_min.y);
        let y_max = min(source_y_max, target_pos_max.y);
        let height = y_max - y_min;
        var load_index_x = load_index_begin.x;
        loop {
            let source_x_min = load_index_x * scale.x;
            let source_x_max = source_x_min + scale.x;
            let x_min = max(source_x_min, target_pos_min.x);
            let x_max = min(source_x_max, target_pos_max.x);
            let width = x_max - x_min;
            let area = width * height;
            let color = load(vec2<f32>(load_index_x, load_index_y));
            total_color += area * color;
            load_index_x += 1.0;
            if !(load_index_x < load_index_end.x) {
                break;
            }
        }
        load_index_y += 1.0;
        if !(load_index_y < load_index_end.y) {
            break;
        }
    }
    return total_color;
}

// area.effect : DrawAreaUpscale (agrandissement)
@fragment
fn fs_area_upscale(v: VertOut) -> @location(0) vec4<f32> {
    let base = u.size.zw;
    let base_i = u.inv.xy;
    var uv = v.uv;
    let uv_delta = vec2<f32>(dpdx(uv.x), dpdy(uv.y));
    let uv_min = uv - 0.5 * uv_delta;
    let uv_max = uv_min + uv_delta;
    let load_index_first = floor(uv_min * base);
    let load_index_last = ceil(uv_max * base) - 1.0;
    if load_index_first.x < load_index_last.x {
        let uv_boundary_x = load_index_last.x * base_i.x;
        uv.x = ((uv.x - uv_boundary_x) / uv_delta.x) * base_i.x + uv_boundary_x;
    } else {
        uv.x = (load_index_first.x + 0.5) * base_i.x;
    }
    if load_index_first.y < load_index_last.y {
        let uv_boundary_y = load_index_last.y * base_i.y;
        uv.y = ((uv.y - uv_boundary_y) / uv_delta.y) * base_i.y + uv_boundary_y;
    } else {
        uv.y = (load_index_first.y + 0.5) * base_i.y;
    }
    return textureSampleLevel(image, samp, uv, 0.0);
}

// bilinear_lowres_scale.effect : motif de huit échantillons de Direct3D.
@fragment
fn fs_lowres(v: VertOut) -> @location(0) vec4<f32> {
    let uv = v.uv;
    let stepxy = vec2<f32>(dpdx(uv.x), dpdy(uv.y));
    let s1 = stepxy * 0.0625;
    let s3 = stepxy * 0.1875;
    let s5 = stepxy * 0.3125;
    let s7 = stepxy * 0.4375;
    var c = textureSample(image, samp, uv + vec2<f32>(s1.x, -s3.y));
    c += textureSample(image, samp, uv + vec2<f32>(-s1.x, s3.y));
    c += textureSample(image, samp, uv + vec2<f32>(s5.x, s1.y));
    c += textureSample(image, samp, uv + vec2<f32>(-s3.x, -s5.y));
    c += textureSample(image, samp, uv + vec2<f32>(-s5.x, s5.y));
    c += textureSample(image, samp, uv + vec2<f32>(-s7.x, -s1.y));
    c += textureSample(image, samp, uv + vec2<f32>(s3.x, s7.y));
    c += textureSample(image, samp, uv + vec2<f32>(s7.x, -s7.y));
    return c * 0.125;
}

// ---------------------------------------------------------------- transitions

fn srgb_nonlinear_to_linear_channel(c: f32) -> f32 {
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

fn srgb_nonlinear_to_linear(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_nonlinear_to_linear_channel(v.r),
        srgb_nonlinear_to_linear_channel(v.g),
        srgb_nonlinear_to_linear_channel(v.b));
}

// fade_transition.effect : PSFade (textures brutes, fondu non linéaire).
@fragment
fn fs_fade(v: VertOut) -> @location(0) vec4<f32> {
    let a = textureSample(image, samp, v.uv);
    let b = textureSample(image_b, samp, v.uv);
    var rgba = mix(a, b, u.p.x);
    return vec4<f32>(srgb_nonlinear_to_linear(rgba.rgb), rgba.a);
}

// PSFadeSingle
@fragment
fn fs_fade_single(v: VertOut) -> @location(0) vec4<f32> {
    return textureSample(image, samp, v.uv) * u.p.x;
}

fn outside(uv: vec2<f32>) -> bool {
    return (uv.x - saturate(uv.x) != 0.0) || (uv.y - saturate(uv.y) != 0.0);
}

// slide_transition.effect : tex_a_dir = p.xy, tex_b_dir = p.zw.
@fragment
fn fs_slide(v: VertOut) -> @location(0) vec4<f32> {
    let a_uv = v.uv + u.p.xy;
    let b_uv = v.uv - u.p.zw;
    let a = textureSample(image, samp, a_uv);
    let b = textureSample(image_b, samp, b_uv);
    return select(a, b, outside(a_uv));
}

// swipe_transition.effect : swipe_val = p.xy.
@fragment
fn fs_swipe(v: VertOut) -> @location(0) vec4<f32> {
    let s_uv = v.uv + u.p.xy;
    let a = textureSample(image, samp, s_uv);
    let b = textureSample(image_b, samp, v.uv);
    return select(a, b, outside(s_uv));
}

// fade_to_color_transition.effect : swp = p.x.
@fragment
fn fs_fade_to_color(v: VertOut) -> @location(0) vec4<f32> {
    return mix(textureSample(image, samp, v.uv), u.color, u.p.x);
}

// luma_wipe_transition.effect : progress = p.x, invert = p.y, softness = p.z.
@fragment
fn fs_luma_wipe(v: VertOut) -> @location(0) vec4<f32> {
    let a_color = textureSample(image, samp, v.uv);
    let b_color = textureSample(image_b, samp, v.uv);
    var luma = textureSample(image_l, samp, v.uv).x;
    if u.p.y > 0.5 {
        luma = 1.0 - luma;
    }
    let softness = u.p.z;
    let time = mix(0.0, 1.0 + softness, u.p.x);
    if luma <= time - softness {
        return b_color;
    } else if luma >= time {
        return a_color;
    }
    let alpha = (time - luma) / softness;
    return mix(a_color, b_color, alpha);
}

// stinger_matte_transition.effect (PSStingerMatte) : luminance Rec. 709 du
// cache (inversée si p.x), A et B mêlés, puis linéarisés.
@fragment
fn fs_stinger_matte(v: VertOut) -> @location(0) vec4<f32> {
    let a_color = textureSample(image, samp, v.uv);
    let b_color = textureSample(image_b, samp, v.uv);
    let matte_color = textureSample(image_l, samp, v.uv);
    var matte_luma = (matte_color.x * 0.2126) + (matte_color.y * 0.7152) + (matte_color.z * 0.0722);
    if u.p.x > 0.5 {
        matte_luma = 1.0 - matte_luma;
    }
    let rgba = mix(a_color, b_color, matte_luma);
    return vec4<f32>(srgb_nonlinear_to_linear(rgba.rgb), rgba.a);
}

// -------------------------------------------------------------- filtres vidéo
// obs-filters : chaque filtre lit le rendu de sa cible (`filter_texrender`,
// prémultiplié) et le dessine avec son effet (`obs_source_process_filter_end`).

fn sample0(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(image, samp, uv, 0.0);
}

// rgba.rgb *= (rgba.a > 0.) ? (1. / rgba.a) : 0.;
fn unpremul(c: vec4<f32>) -> vec4<f32> {
    let k = select(0.0, 1.0 / c.a, c.a > 0.0);
    return vec4<f32>(c.rgb * k, c.a);
}

fn premul(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn srgb_linear_to_nonlinear_channel(u: f32) -> f32 {
    return select(1.055 * pow(u, 1.0 / 2.4) - 0.055, 12.92 * u, u <= 0.0031308);
}

fn srgb_linear_to_nonlinear(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_linear_to_nonlinear_channel(v.r),
        srgb_linear_to_nonlinear_channel(v.g),
        srgb_linear_to_nonlinear_channel(v.b));
}

// smoothstep de HLSL, y compris min = max (division par zéro, `saturate`).
fn hlsl_smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if a == b {
        return select(0.0, 1.0, x > a);
    }
    let t = saturate((x - a) / (b - a));
    return t * t * (3.0 - 2.0 * t);
}

// x / y saturé comme HLSL (0 / 0 donne 0, x / 0 donne 0 ou 1).
fn sat_div(x: f32, y: f32) -> f32 {
    if y == 0.0 {
        return select(0.0, 1.0, x > 0.0);
    }
    return saturate(x / y);
}

// crop_filter.effect avec AddressU/V = Border, BorderColor = 0 : filtrage
// bilinéaire où les texels hors de l'image sont transparents.
fn texel_or_zero(c: vec2<i32>, dim: vec2<i32>) -> vec4<f32> {
    if c.x < 0 || c.y < 0 || c.x >= dim.x || c.y >= dim.y {
        return vec4<f32>(0.0);
    }
    return textureLoad(image, c, 0);
}

@fragment
fn fs_draw_border(v: VertOut) -> @location(0) vec4<f32> {
    let dim = vec2<i32>(textureDimensions(image));
    let p = v.uv * vec2<f32>(dim) - 0.5;
    let f = floor(p);
    let t = p - f;
    let c = vec2<i32>(f);
    let a = texel_or_zero(c, dim);
    let b = texel_or_zero(c + vec2<i32>(1, 0), dim);
    let d = texel_or_zero(c + vec2<i32>(0, 1), dim);
    let e = texel_or_zero(c + vec2<i32>(1, 1), dim);
    return mix(mix(a, b, t.x), mix(d, e, t.x), t.y);
}

// bicubic_scale.effect et lanczos_scale.effect : DrawUndistort
// (undistort_factor = p.x).
fn aspect_undistort_u(uu: f32) -> f32 {
    let x = (uu - 0.5) * 2.0;
    let a = u.p.x;
    return ((1.0 - a) * (x * x * x * x * x) + a * x) * 0.5 + 0.5;
}

fn undistort_pixel(x: f32, y: f32) -> vec4<f32> {
    return sample0(vec2<f32>(aspect_undistort_u(x), y));
}

fn undistort_line4(xpos: vec4<f32>, y: f32, taps: vec4<f32>) -> vec4<f32> {
    return undistort_pixel(xpos.x, y) * taps.x + undistort_pixel(xpos.y, y) * taps.y
        + undistort_pixel(xpos.z, y) * taps.z + undistort_pixel(xpos.w, y) * taps.w;
}

@fragment
fn fs_bicubic_undistort(v: VertOut) -> @location(0) vec4<f32> {
    let base = u.size.zw;
    let base_i = u.inv.xy;
    let pos = v.uv * base;
    let pos1 = floor(pos - 0.5) + 0.5;
    let f = pos - pos1;
    let rowtaps = weight4(f.x);
    let coltaps = weight4(f.y);
    let uv1 = pos1 * base_i;
    let uv0 = uv1 - base_i;
    let uv2 = uv1 + base_i;
    let uv3 = uv2 + base_i;
    let xpos = vec4<f32>(uv0.x, uv1.x, uv2.x, uv3.x);
    return undistort_line4(xpos, uv0.y, rowtaps) * coltaps.x + undistort_line4(xpos, uv1.y, rowtaps) * coltaps.y
        + undistort_line4(xpos, uv2.y, rowtaps) * coltaps.z + undistort_line4(xpos, uv3.y, rowtaps) * coltaps.w;
}

fn undistort_line6(x012: vec3<f32>, x345: vec3<f32>, y: f32, t: Taps) -> vec4<f32> {
    return undistort_pixel(x012.x, y) * t.t012.x + undistort_pixel(x012.y, y) * t.t012.y
        + undistort_pixel(x012.z, y) * t.t012.z + undistort_pixel(x345.x, y) * t.t345.x
        + undistort_pixel(x345.y, y) * t.t345.y + undistort_pixel(x345.z, y) * t.t345.z;
}

@fragment
fn fs_lanczos_undistort(v: VertOut) -> @location(0) vec4<f32> {
    let base = u.size.zw;
    let base_i = u.inv.xy;
    let pos = v.uv * base;
    let pos2 = floor(pos - 0.5) + 0.5;
    let f_neg = pos2 - pos;
    let row = weight6(f_neg.x);
    let col = weight6(f_neg.y);
    let uv2 = pos2 * base_i;
    let uv1 = uv2 - base_i;
    let uv0 = uv1 - base_i;
    let uv3 = uv2 + base_i;
    let uv4 = uv3 + base_i;
    let uv5 = uv4 + base_i;
    let x012 = vec3<f32>(uv0.x, uv1.x, uv2.x);
    let x345 = vec3<f32>(uv3.x, uv4.x, uv5.x);
    return undistort_line6(x012, x345, uv0.y, row) * col.t012.x + undistort_line6(x012, x345, uv1.y, row) * col.t012.y
        + undistort_line6(x012, x345, uv2.y, row) * col.t012.z + undistort_line6(x012, x345, uv3.y, row) * col.t345.x
        + undistort_line6(x012, x345, uv4.y, row) * col.t345.y + undistort_line6(x012, x345, uv5.y, row) * col.t345.z;
}

// color_correction_filter.effect : gamma = p.x, color_matrix (lignes q0..q3),
// `mul(color_matrix, pixel)` = pixel × matrice d'OBS.
@fragment
fn fs_color_matrix(v: VertOut) -> @location(0) vec4<f32> {
    var px = unpremul(sample0(v.uv));
    px = vec4<f32>(pow(px.rgb, vec3<f32>(u.p.x)), px.a);
    px = px.r * u.q0 + px.g * u.q1 + px.b * u.q2 + px.a * u.q3;
    return premul(px);
}

// CalcColor : gamma = p.w, contrast = p.y, brightness = p.z.
fn calc_color(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(pow(c.rgb, vec3<f32>(u.p.w)) * u.p.y + u.p.z, c.a);
}

// color_key_filter_v2.effect : opacity = p.x, key_color = q1,
// similarity = q0.x, smoothness = q0.y.
@fragment
fn fs_color_key(v: VertOut) -> @location(0) vec4<f32> {
    var rgba = unpremul(sample0(v.uv));
    rgba.a *= u.p.x;
    let dist = distance(u.q1.rgb, srgb_linear_to_nonlinear(rgba.rgb));
    rgba.a *= sat_div(max(dist - u.q0.x, 0.0), u.q0.y);
    return premul(calc_color(rgba));
}

// color_key_filter.effect (v1, valeurs brutes, alpha droit) : color = u.color.
@fragment
fn fs_color_key_v1(v: VertOut) -> @location(0) vec4<f32> {
    var rgba = unpremul(sample0(v.uv));
    rgba *= u.color;
    let dist = distance(u.q1.rgb, rgba.rgb);
    rgba.a *= sat_div(max(dist - u.q0.x, 0.0), u.q0.y);
    return calc_color(rgba);
}

const CB_V4 = vec4<f32>(-0.100644, -0.338572, 0.439216, 0.501961);
const CR_V4 = vec4<f32>(0.439216, -0.398942, -0.040274, 0.501961);

// chroma_key = q2.xy
fn chroma_dist(rgb: vec3<f32>) -> f32 {
    let cb = dot(rgb, CB_V4.xyz) + CB_V4.w;
    let cr = dot(rgb, CR_V4.xyz) + CR_V4.w;
    return distance(u.q2.xy, vec2<f32>(cb, cr));
}

// GetBoxFilteredChromaDist : pixel_size = q2.zw ; `nonlinear` : v2 lit les
// voisins en sRGB non linéaire.
fn box_chroma_dist(rgb: vec3<f32>, uv: vec2<f32>, nonlinear: bool) -> f32 {
    let ps = u.q2.zw;
    let h = ps / 2.0;
    let p0 = vec2<f32>(ps.x, h.y);
    let p1 = vec2<f32>(h.x, -ps.y);
    var s0 = sample0(uv - p0).rgb;
    var s1 = sample0(uv + p0).rgb;
    var s2 = sample0(uv - p1).rgb;
    var s3 = sample0(uv + p1).rgb;
    var c = rgb;
    if nonlinear {
        s0 = srgb_linear_to_nonlinear(s0);
        s1 = srgb_linear_to_nonlinear(s1);
        s2 = srgb_linear_to_nonlinear(s2);
        s3 = srgb_linear_to_nonlinear(s3);
        c = srgb_linear_to_nonlinear(c);
    }
    var d = chroma_dist(s0) + chroma_dist(s1) + chroma_dist(s2) + chroma_dist(s3);
    d *= 2.0;
    d += chroma_dist(c);
    return d / 9.0;
}

// chroma_key_filter_v2.effect : similarity, smoothness, spill = q0.xyz.
@fragment
fn fs_chroma_key(v: VertOut) -> @location(0) vec4<f32> {
    var rgba = unpremul(sample0(v.uv));
    let base_mask = box_chroma_dist(rgba.rgb, v.uv, true) - u.q0.x;
    let full_mask = pow(sat_div(base_mask, u.q0.y), 1.5);
    let spill_val = pow(sat_div(base_mask, u.q0.z), 1.5);
    rgba.a *= u.p.x;
    rgba.a *= full_mask;
    let desat = dot(rgba.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    rgba = vec4<f32>(mix(vec3<f32>(desat), rgba.rgb, spill_val), rgba.a);
    return premul(calc_color(rgba));
}

// chroma_key_filter.effect (v1)
@fragment
fn fs_chroma_key_v1(v: VertOut) -> @location(0) vec4<f32> {
    var rgba = unpremul(sample0(v.uv));
    let base_mask = box_chroma_dist(rgba.rgb, v.uv, false) - u.q0.x;
    let full_mask = pow(sat_div(base_mask, u.q0.y), 1.5);
    let spill_val = pow(sat_div(base_mask, u.q0.z), 1.5);
    rgba *= u.color;
    rgba.a *= full_mask;
    let desat = rgba.r * 0.2126 + rgba.g * 0.7152 + rgba.b * 0.0722;
    rgba = vec4<f32>(saturate(vec3<f32>(desat)) * (1.0 - spill_val) + rgba.rgb * spill_val, rgba.a);
    return calc_color(rgba);
}

// luma_key_filter_v2.effect : lumaMax, lumaMin, lumaMaxSmooth,
// lumaMinSmooth = p.xyzw.
@fragment
fn fs_luma_key(v: VertOut) -> @location(0) vec4<f32> {
    var rgba = unpremul(sample0(v.uv));
    let l = dot(rgba.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let clo = hlsl_smoothstep(u.p.y, u.p.y + u.p.w, l);
    let chi = 1.0 - hlsl_smoothstep(u.p.x - u.p.z, u.p.x, l);
    rgba.a *= clo * chi;
    return premul(rgba);
}

// luma_key_filter.effect (v1) : l'alpha est remplacé.
@fragment
fn fs_luma_key_v1(v: VertOut) -> @location(0) vec4<f32> {
    let rgba = unpremul(sample0(v.uv));
    let l = dot(rgba, vec4<f32>(0.2989, 0.5870, 0.1140, 0.0));
    let clo = hlsl_smoothstep(u.p.y, u.p.y + u.p.w, l);
    let chi = 1.0 - hlsl_smoothstep(u.p.x - u.p.z, u.p.x, l);
    return vec4<f32>(rgba.rgb, clo * chi);
}

// sharpness.effect : sharpness = p.x, texture_width = p.y, texture_height = p.z.
@fragment
fn fs_sharpen(v: VertOut) -> @location(0) vec4<f32> {
    let dx = 1.0 / u.p.y;
    let dy = 1.0 / u.p.z;
    let uv = v.uv;
    let e = sample0(uv);
    var color = 8.0 * e;
    let b = sample0(uv + vec2<f32>(0.0, -dy));
    let d = sample0(uv + vec2<f32>(-dx, 0.0));
    let f = sample0(uv + vec2<f32>(dx, 0.0));
    let h = sample0(uv + vec2<f32>(0.0, dy));
    color -= sample0(uv + vec2<f32>(-dx, -dy));
    color -= b;
    color -= sample0(uv + vec2<f32>(dx, -dy));
    color -= d;
    color -= f;
    color -= sample0(uv + vec2<f32>(-dx, dy));
    color -= h;
    color -= sample0(uv + vec2<f32>(dx, dy));
    let edge = (distance(e, f) != 0.0 && distance(e, d) != 0.0) || (distance(e, b) != 0.0 && distance(e, h) != 0.0);
    return select(e, saturate(e + color * u.p.x), edge);
}

// mask_*_filter.effect et blend_*_filter.effect : color = u.color, cible
// (image_b) en uv * mul_val + add_val (q0.xy, q0.zw), mode = p.x
// (0 alpha, 1 couleur, 2 addition, 3 multiplication, 4 soustraction).
@fragment
fn fs_mask(v: VertOut) -> @location(0) vec4<f32> {
    var rgba = unpremul(sample0(v.uv));
    rgba *= u.color;
    let t = textureSampleLevel(image_b, samp, v.uv * u.q0.xy + u.q0.zw, 0.0);
    let mode = i32(u.p.x + 0.5);
    if mode == 0 {
        rgba.a *= t.a;
    } else if mode == 1 {
        rgba.a *= (t.r + t.g + t.b) / 3.0;
    } else if mode == 2 {
        rgba = vec4<f32>(saturate(rgba.rgb + t.rgb), rgba.a);
    } else if mode == 3 {
        rgba = vec4<f32>(saturate(rgba.rgb * t.rgb), rgba.a);
    } else {
        rgba = vec4<f32>(saturate(rgba.rgb - t.rgb), rgba.a);
    }
    return premul(rgba);
}

// color_grade_filter.effect : clut_amount = p.x, mode = p.y (0 LUT3D,
// 1 LUTAlpha3D, 2 LUTAmount3D, 3 LUTDomain3D), clut_scale = q0, clut_offset
// = q1, domain_min = q2, domain_max = q3.
@fragment
fn fs_lut3d(v: VertOut) -> @location(0) vec4<f32> {
    let mode = i32(u.p.y + 0.5);
    var c = sample0(v.uv);
    if mode == 0 {
        let nl = srgb_linear_to_nonlinear(c.rgb);
        let lut = textureSampleLevel(image_v, samp, nl * u.q0.xyz + u.q1.xyz, 0.0).rgb;
        return vec4<f32>(lut, c.a);
    }
    c = unpremul(c);
    let nl = srgb_linear_to_nonlinear(c.rgb);
    let lut = textureSampleLevel(image_v, samp, nl * u.q0.xyz + u.q1.xyz, 0.0).rgb;
    if mode == 1 {
        c = vec4<f32>(lut, c.a);
    } else if mode == 2 {
        c = vec4<f32>(mix(c.rgb, lut, u.p.x), c.a);
    } else if all(nl >= u.q2.xyz) && all(nl <= u.q3.xyz) {
        c = vec4<f32>(mix(c.rgb, lut, u.p.x), c.a);
    }
    return premul(c);
}

// LUT1D : LUT 1D dans image_l ; le résultat n'est pas remultiplié (comme OBS).
@fragment
fn fs_lut1d(v: VertOut) -> @location(0) vec4<f32> {
    var c = unpremul(sample0(v.uv));
    let nl = srgb_linear_to_nonlinear(c.rgb);
    let ur = textureSampleLevel(image_l, samp, vec2<f32>(nl.r * u.q0.x + u.q1.x, 0.5), 0.0).r;
    let ug = textureSampleLevel(image_l, samp, vec2<f32>(nl.g * u.q0.y + u.q1.y, 0.5), 0.0).g;
    let ub = textureSampleLevel(image_l, samp, vec2<f32>(nl.b * u.q0.z + u.q1.z, 0.5), 0.0).b;
    if nl.r >= u.q2.x && nl.r <= u.q3.x {
        c.r = mix(c.r, ur, u.p.x);
    }
    if nl.g >= u.q2.y && nl.g <= u.q3.y {
        c.g = mix(c.g, ug, u.p.x);
    }
    if nl.b >= u.q2.z && nl.b <= u.q3.z {
        c.b = mix(c.b, ub, u.p.x);
    }
    return c;
}

// ------------------------------------------------------------ espace étendu
// color.effect de libobs.

fn rec709_to_rec2020(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(v, vec3<f32>(0.62740389593469903, 0.32928303837788370, 0.043313065687417225)),
        dot(v, vec3<f32>(0.069097289358232075, 0.91954039507545871, 0.011362315566309178)),
        dot(v, vec3<f32>(0.016391438875150280, 0.088013307877225749, 0.89559525324762401)));
}

fn rec2020_to_rec709(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(v, vec3<f32>(1.6604910021084345, -0.58764113878854951, -0.072849863319884883)),
        dot(v, vec3<f32>(-0.12455047452159074, 1.1328998971259603, -0.0083494226043694768)),
        dot(v, vec3<f32>(-0.018150763354905303, -0.10057889800800739, 1.1187296613629127)));
}

fn reinhard(rgb_in: vec3<f32>) -> vec3<f32> {
    var rgb = rgb_in / (rgb_in + vec3<f32>(1.0));
    rgb = saturate(rgb);
    rgb = pow(rgb, vec3<f32>(1.0 / 2.4));
    return srgb_nonlinear_to_linear(rgb);
}

fn linear_to_st2084_channel(x: f32) -> f32 {
    let c = pow(abs(x), 0.1593017578);
    return pow((0.8359375 + 18.8515625 * c) / (1.0 + 18.6875 * c), 78.84375);
}

fn st2084_to_linear_channel(u: f32) -> f32 {
    let c = pow(abs(u), 1.0 / 78.84375);
    return pow(abs(max(c - 0.8359375, 0.0) / (18.8515625 - 18.6875 * c)), 1.0 / 0.1593017578);
}

fn eetf_0_lmax(max_rgb1_pq: f32, lw: f32, lmax: f32) -> f32 {
    let lw_pq = linear_to_st2084_channel(lw / 10000.0);
    let e1 = saturate(max_rgb1_pq / lw_pq);
    let max_lum = linear_to_st2084_channel(lmax / 10000.0) / lw_pq;
    let ks = (1.5 * max_lum) - 0.5;
    var e2 = e1;
    if e1 > ks {
        let t = (e1 - ks) / (1.0 - ks);
        let t2 = t * t;
        let t3 = t2 * t;
        e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * ks + (t3 - 2.0 * t2 + t) * (1.0 - ks) + (-2.0 * t3 + 3.0 * t2) * max_lum;
    }
    return e2 * lw_pq;
}

fn max_rgb_eetf_linear_to_linear(rgb_linear: vec3<f32>, lw: f32, lmax: f32) -> vec3<f32> {
    var max_rgb1_linear = max(max(rgb_linear.r, rgb_linear.g), rgb_linear.b);
    let max_rgb1_pq = linear_to_st2084_channel(max_rgb1_linear);
    let max_rgb2_pq = eetf_0_lmax(max_rgb1_pq, lw, lmax);
    let max_rgb2_linear = st2084_to_linear_channel(max_rgb2_pq);
    max_rgb1_linear = max(6.10352e-5, max_rgb1_linear);
    return rgb_linear * (max_rgb2_linear / max_rgb1_linear);
}

// ---------------------------------------------------------------- YUV

// update_async_texrender : une image YUV vers une texture GS_RGBA16F avec
// les techniques « _Reverse » de format_conversion.effect. image : plan Y
// (un octet, ou deux pour 16 bits : octet bas puis haut) ; image_b : Cb et
// Cr entrelacés. size = (largeur, hauteur, largeur et hauteur de chroma) ;
// q0..q2 : color_vec0..2 ; q3.xyz / q4.xyz : color_range_min / _max ;
// q3.w : 16 bits (1 : P010, 2 : I010) ; q4.w : transfert (0 aucun, 1 sRGB,
// 2 PQ, 3 HLG) ;
// q5 = (maximum_over_sdr_white_nits, hlg_exponent, hdr_lw, hdr_lmax) ;
// p.x : 0 YUV, 1 Y800_Limited, 2 Y800_Full.
fn yuv_u16(lo: f32, hi: f32) -> f32 {
    return (round(lo * 255.0) + round(hi * 255.0) * 256.0) / 65535.0;
}

fn yuv_chroma_at(x: f32, y: f32) -> vec2<f32> {
    let t = textureLoad(image_b, vec2<i32>(i32(x), i32(y)), 0);
    if u.q3.w > 0.5 {
        return vec2<f32>(yuv_u16(t.r, t.g), yuv_u16(t.b, t.a));
    }
    return t.rg;
}

// def_sampler en bilinéaire, borné, poids sur 8 bits de sous-texel :
// (texel, texel suivant, poids).
fn yuv_tap(coord: f32, size: f32) -> vec3<f32> {
    let t = coord * size - 0.5;
    let f = floor(t);
    let w = round((t - f) * 256.0) / 256.0;
    return vec3<f32>(clamp(f, 0.0, size - 1.0), clamp(f + 1.0, 0.0, size - 1.0), w);
}

fn hlg_to_linear_channel(c: f32) -> f32 {
    let ln2_i = 1.0 / log(2.0);
    let m = ln2_i / 0.17883277;
    let a = -ln2_i * 0.55991073 / 0.17883277;
    return select((exp2(c * m + a) + 0.28466892) / 12.0, (c * c) / 3.0, c <= 0.5);
}

fn hlg_to_linear(v: vec3<f32>, exponent: f32) -> vec3<f32> {
    let rgb = vec3<f32>(hlg_to_linear_channel(v.r), hlg_to_linear_channel(v.g), hlg_to_linear_channel(v.b));
    let ys = dot(rgb, vec3<f32>(0.2627, 0.678, 0.0593));
    return rgb * pow(ys, exponent);
}

fn st2084_to_linear_eetf(rgb: vec3<f32>, lw: f32, lmax: f32) -> vec3<f32> {
    let lin = vec3<f32>(st2084_to_linear_channel(rgb.r), st2084_to_linear_channel(rgb.g), st2084_to_linear_channel(rgb.b));
    if lw > lmax {
        // maxRGB_eetf_pq_to_linear
        let max1_lin = max(max(lin.r, lin.g), lin.b);
        let max1_pq = max(max(rgb.r, rgb.g), rgb.b);
        let max2_lin = st2084_to_linear_channel(eetf_0_lmax(max1_pq, lw, lmax));
        return lin * (max2_lin / max(6.10352e-5, max1_lin));
    }
    return lin;
}

@fragment
fn fs_yuv(v: VertOut) -> @location(0) vec4<f32> {
    let w = u.size.x;
    let h = u.size.y;
    let px = min(floor(v.uv.x * w), w - 1.0);
    let py = min(floor(v.uv.y * h), h - 1.0);
    let l = textureLoad(image, vec2<i32>(i32(px), i32(py)), 0);
    var y = l.r;
    if u.q3.w > 0.5 {
        y = yuv_u16(l.r, l.g);
    }
    if u.p.x > 1.5 {
        return vec4<f32>(y, y, y, 1.0);
    }
    if u.p.x > 0.5 {
        let g = (255.0 / 219.0) * y - (16.0 / 219.0);
        return vec4<f32>(g, g, g, 1.0);
    }
    // VS420Left_Reverse : chroma décalée d'un demi-texel de luma à droite.
    let tx = yuv_tap((px + 0.5) / w + 0.5 / w, u.size.z);
    let ty = yuv_tap((py + 0.5) / h, u.size.w);
    let a = yuv_chroma_at(tx.x, ty.x);
    let b = yuv_chroma_at(tx.y, ty.x);
    let c = yuv_chroma_at(tx.x, ty.y);
    let d = yuv_chroma_at(tx.y, ty.y);
    let top = a + (b - a) * tx.z;
    let bottom = c + (d - c) * tx.z;
    var yuv = vec3<f32>(y, top + (bottom - top) * ty.z);
    if u.q3.w > 1.5 {
        // PSI010_*_Reverse : 10 bits en bas des 16.
        yuv = yuv * (65535.0 / 1023.0);
    } else if u.q3.w > 0.5 {
        // PSP010_*_Reverse : ramené sur 10 bits.
        yuv = floor(floor(yuv * 65535.0 + 0.5) * 0.015625) / 1023.0;
    }
    yuv = clamp(yuv, u.q3.xyz, u.q4.xyz);
    var rgb = vec3<f32>(dot(u.q0.xyz, yuv) + u.q0.w, dot(u.q1.xyz, yuv) + u.q1.w, dot(u.q2.xyz, yuv) + u.q2.w);
    if u.q4.w > 2.5 {
        rgb = rec2020_to_rec709(hlg_to_linear(rgb, u.q5.y) * u.q5.x);
    } else if u.q4.w > 1.5 {
        rgb = rec2020_to_rec709(st2084_to_linear_eetf(rgb, u.q5.z, u.q5.w) * u.q5.x);
    } else if u.q4.w > 0.5 {
        rgb = srgb_nonlinear_to_linear(rgb);
    }
    return vec4<f32>(rgb, 1.0);
}

// DrawTonemap (crop_filter.effect, default.effect…)
@fragment
fn fs_tonemap(v: VertOut) -> @location(0) vec4<f32> {
    let c = sample0(v.uv);
    return vec4<f32>(rec2020_to_rec709(reinhard(rec709_to_rec2020(c.rgb))), c.a);
}

// opaque.effect (p.y = 1 : alpha à 1) et default.effect : Draw et
// DrawMultiply (multiplier = p.x).
@fragment
fn fs_opaque(v: VertOut) -> @location(0) vec4<f32> {
    let c = sample0(v.uv);
    return vec4<f32>(c.rgb * u.p.x, select(c.a, 1.0, u.p.y > 0.5));
}

// opaque.effect et default.effect : DrawMultiplyTonemap.
@fragment
fn fs_opaque_tonemap(v: VertOut) -> @location(0) vec4<f32> {
    let c = sample0(v.uv);
    var rgb = c.rgb * u.p.x;
    rgb = rec709_to_rec2020(rgb);
    rgb = reinhard(rgb);
    rgb = rec2020_to_rec709(rgb);
    return vec4<f32>(rgb, select(c.a, 1.0, u.p.y > 0.5));
}

// sdr_on_hdr_filter.effect : multiplier = p.x, power = p.y, p.z = GammaPower.
@fragment
fn fs_sdr_on_hdr(v: VertOut) -> @location(0) vec4<f32> {
    var c = sample0(v.uv);
    if u.p.z > 0.5 {
        c = vec4<f32>(pow(srgb_linear_to_nonlinear(c.rgb), vec3<f32>(u.p.y)), c.a);
    }
    return vec4<f32>(c.rgb * u.p.x, c.a);
}

// hdr_tonemap_filter.effect : multiplier = p.x, input_maximum_nits = p.y,
// output_maximum_nits = p.z, technique = p.w (Reinhard, MaxRGB, MaxRGBSDR).
@fragment
fn fs_hdr_tonemap(v: VertOut) -> @location(0) vec4<f32> {
    var c = sample0(v.uv);
    let mode = i32(u.p.w + 0.5);
    var rgb = rec709_to_rec2020(c.rgb * u.p.x);
    if mode == 0 {
        rgb = rec2020_to_rec709(reinhard(rgb));
    } else {
        rgb = rec2020_to_rec709(max_rgb_eetf_linear_to_linear(rgb, u.p.y, u.p.z));
        if mode == 1 {
            rgb *= 1.0 / u.p.x;
        } else {
            rgb *= 10000.0 / u.p.z;
            rgb = srgb_nonlinear_to_linear(pow(saturate(rgb), vec3<f32>(1.0 / 2.4)));
        }
    }
    return vec4<f32>(rgb, c.a);
}
