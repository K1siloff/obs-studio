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
    // Paramètres des transitions.
    p: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
// B d'une transition, image de luma.
@group(0) @binding(3) var image_b: texture_2d<f32>;
@group(0) @binding(4) var image_l: texture_2d<f32>;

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
