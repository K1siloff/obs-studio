//! Ce que « Move Value » emprunte à la bibliothèque C de Windows (UCRT) et à
//! libobs : `snprintf` et `sscanf` d'un seul réel, `strftime` sur `gmtime`,
//! `rand`, et les conversions sRGB des couleurs.

use std::sync::atomic::{AtomicU32, Ordering};

/// `RAND_MAX` de la CRT de Microsoft.
pub const RAND_MAX: i32 = 0x7FFF;

/// Graine de `rand` : 1 tant que personne n'appelle `srand`, comme le fil
/// qui fait tourner les filtres dans OBS.
static SEED: AtomicU32 = AtomicU32::new(1);

/// Un pas du générateur de la CRT : nouvelle graine, valeur tirée.
pub fn rand_step(seed: u32) -> (u32, i32) {
    let next = seed.wrapping_mul(214_013).wrapping_add(2_531_011);
    (next, ((next >> 16) & 0x7FFF) as i32)
}

/// `rand`
pub fn rand() -> i32 {
    let mut cur = SEED.load(Ordering::Relaxed);
    loop {
        let (next, v) = rand_step(cur);
        match SEED.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return v,
            Err(c) => cur = c,
        }
    }
}

/// `rand_between`
pub fn rand_between(a: i64, b: i64) -> i64 {
    if a == b {
        return a;
    }
    let r = i64::from(rand());
    if b > a { a + r % (b - a) } else { b + r % (a - b) }
}

/// `rand_between_float`
pub fn rand_between_float(a: f32, b: f32) -> f32 {
    let r = rand() as f32 / RAND_MAX as f32;
    if b > a { a + (b - a) * r } else { b + (a - b) * r }
}

/// `rand_between_double`
pub fn rand_between_double(a: f64, b: f64) -> f64 {
    let r = f64::from(rand()) / f64::from(RAND_MAX);
    if b > a { a + (b - a) * r } else { b + (a - b) * r }
}

// ------------------------------------------------------------- couleurs

/// `vec4_from_rgba` : rouge, vert, bleu, alpha de 0 à 1.
pub fn vec4_from_rgba(c: u32) -> [f32; 4] {
    [0, 8, 16, 24].map(|s| ((c >> s) & 0xFF) as u8 as f32 / 255.0)
}

/// `vec4_to_rgba` : `(uint8_t)(f * 255.0f + 0.5f)`, qui passe par un entier
/// 32 bits sous MSVC (une valeur hors de 0..1 garde ses 8 bits de poids
/// faible).
pub fn vec4_to_rgba(v: [f32; 4]) -> u32 {
    v.iter().enumerate().fold(0u32, |acc, (i, f)| acc | (u32::from((f * 255.0 + 0.5) as i32 as u8) << (8 * i)))
}

/// `gs_srgb_nonlinear_to_linear`
pub fn srgb_to_linear(u: f32) -> f32 {
    if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) }
}

/// `gs_srgb_linear_to_nonlinear`
pub fn srgb_to_nonlinear(u: f32) -> f32 {
    if u <= 0.003_130_8 { 12.92 * u } else { (1.055 * u.powf(1.0 / 2.4)) - 0.055 }
}

/// `gs_float3_srgb_nonlinear_to_linear` : alpha inchangé.
pub fn to_linear(mut c: [f32; 4]) -> [f32; 4] {
    for x in &mut c[..3] {
        *x = srgb_to_linear(*x);
    }
    c
}

/// `gs_float3_srgb_linear_to_nonlinear`
pub fn to_nonlinear(mut c: [f32; 4]) -> [f32; 4] {
    for x in &mut c[..3] {
        *x = srgb_to_nonlinear(*x);
    }
    c
}

// -------------------------------------------------------------- printf

/// Une conversion de `printf` lue dans le format.
#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
    /// `ll`, `I64`, `j`, `z`, `t` : 64 bits ; `h` : 16 ; `hh` : 8.
    bits: u32,
}

fn inf_nan(v: f64, upper: bool) -> Option<String> {
    let s = if v.is_infinite() {
        if v < 0.0 { "-inf" } else { "inf" }
    } else if v.is_nan() {
        // `0.0 / 0.0` donne le NaN « indéterminé », signe posé.
        let quiet_only = v.to_bits() & 0x000F_FFFF_FFFF_FFFF == 0x0008_0000_0000_0000;
        match (v.is_sign_negative(), quiet_only) {
            (true, true) => "-nan(ind)",
            (true, false) => "-nan",
            (false, _) => "nan",
        }
    } else {
        return None;
    };
    Some(if upper { s.to_uppercase() } else { s.to_owned() })
}

/// `%e` : mantisse, puis `e±XX` (au moins deux chiffres).
fn fmt_e(v: f64, p: usize, alt: bool, upper: bool) -> String {
    let r = format!("{:.*e}", p, v.abs());
    let (m, e) = r.split_once('e').expect("format {:e} sans exposant");
    let x: i32 = e.parse().expect("exposant invalide");
    let mut m = m.to_owned();
    if alt && p == 0 {
        m.push('.');
    }
    let e = if upper { 'E' } else { 'e' };
    format!("{m}{e}{}{:02}", if x < 0 { '-' } else { '+' }, x.unsigned_abs())
}

/// `%g` : `%e` ou `%f` selon l'exposant, zéros de fin ôtés sans `#`.
fn fmt_g(v: f64, p: usize, alt: bool, upper: bool) -> String {
    let p = p.max(1);
    if !alt {
        let s = obs_util::cfmt::format_g(v.abs(), p);
        return if upper { s.to_uppercase() } else { s };
    }
    let r = format!("{:.*e}", p - 1, v.abs());
    let x: i32 = r.split_once('e').map_or(0, |(_, e)| e.parse().unwrap_or(0));
    let mut s = if x < -4 || x >= p as i32 {
        fmt_e(v, p - 1, true, upper)
    } else {
        format!("{:.*}", (p as i32 - 1 - x) as usize, v.abs())
    };
    if !s.contains('.') {
        match s.find(['e', 'E']) {
            Some(i) => s.insert(i, '.'),
            None => s.push('.'),
        }
    }
    s
}

/// `%a` de l'UCRT : `0x1.xxxxp±e`, 13 chiffres hexadécimaux par défaut.
fn fmt_a(v: f64, p: Option<usize>, alt: bool, upper: bool) -> String {
    let bits = v.abs().to_bits();
    let exp_bits = ((bits >> 52) & 0x7FF) as i32;
    let mut mant = bits & 0x000F_FFFF_FFFF_FFFF;
    let (mut lead, exp) = match (exp_bits, mant) {
        (0, 0) => (0u64, 0),
        (0, _) => (0, -1022),
        _ => (1, exp_bits - 1023),
    };
    let digits = p.unwrap_or(13);
    if digits < 13 {
        // Arrondi au plus proche, égalité vers le pair.
        let shift = 4 * (13 - digits) as u32;
        let half = 1u64 << (shift - 1);
        let rest = mant & ((1u64 << shift) - 1);
        mant >>= shift;
        if rest > half || (rest == half && mant & 1 == 1) {
            mant += 1;
            if mant >> (4 * digits as u32) != 0 {
                mant &= (1u64 << (4 * digits as u32)) - 1;
                lead += 1;
            }
        }
    }
    let mut hex = if digits < 13 { format!("{mant:0digits$x}") } else { format!("{mant:013x}") };
    if digits > 13 {
        hex.push_str(&"0".repeat(digits - 13));
    }
    let dot = if digits > 0 || alt { "." } else { "" };
    let s = format!("0x{lead}{dot}{hex}p{}{}", if exp < 0 { '-' } else { '+' }, exp.unsigned_abs());
    if upper { s.to_uppercase() } else { s }
}

fn pad(mut body: String, sign: &str, prefix: &str, sp: &Spec, numeric: bool) -> String {
    let len = sign.len() + prefix.len() + body.chars().count();
    if len >= sp.width {
        return format!("{sign}{prefix}{body}");
    }
    let fill = sp.width - len;
    if sp.left {
        format!("{sign}{prefix}{body}{}", " ".repeat(fill))
    } else if sp.zero && numeric {
        body.insert_str(0, &"0".repeat(fill));
        format!("{sign}{prefix}{body}")
    } else {
        format!("{}{sign}{prefix}{body}", " ".repeat(fill))
    }
}

fn sign_of(neg: bool, sp: &Spec) -> &'static str {
    if neg {
        "-"
    } else if sp.plus {
        "+"
    } else if sp.space {
        " "
    } else {
        ""
    }
}

/// Une conversion appliquée à la valeur : le réel `v`, ou ses bits tels
/// qu'un entier les lirait (sous Windows x64, un réel passé à une fonction
/// variadique est aussi copié dans le registre entier).
fn convert(sp: &Spec, conv: u8, v: f64) -> String {
    let bits = v.to_bits();
    match conv {
        b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
            let upper = conv.is_ascii_uppercase();
            if let Some(s) = inf_nan(v, upper) {
                let (neg, body) = match s.strip_prefix('-') {
                    Some(b) => (true, b.to_owned()),
                    None => (false, s),
                };
                return pad(body, sign_of(neg, sp), "", sp, false);
            }
            let neg = v.is_sign_negative();
            let body = match conv {
                b'f' | b'F' => {
                    let mut s = format!("{:.*}", sp.precision.unwrap_or(6), v.abs());
                    if sp.alt && sp.precision == Some(0) {
                        s.push('.');
                    }
                    s
                }
                b'e' | b'E' => fmt_e(v, sp.precision.unwrap_or(6), sp.alt, upper),
                b'g' | b'G' => fmt_g(v, sp.precision.unwrap_or(6), sp.alt, upper),
                _ => fmt_a(v, sp.precision, sp.alt, upper),
            };
            pad(body, sign_of(neg, sp), "", sp, true)
        }
        b'd' | b'i' => {
            let n: i64 = match sp.bits {
                64 => bits as i64,
                16 => i64::from(bits as i16),
                8 => i64::from(bits as i8),
                _ => i64::from(bits as i32),
            };
            let mut body = n.unsigned_abs().to_string();
            if let Some(p) = sp.precision {
                if p == 0 && n == 0 {
                    body.clear();
                } else if body.len() < p {
                    body.insert_str(0, &"0".repeat(p - body.len()));
                }
            }
            let mut z = Spec { zero: sp.zero && sp.precision.is_none(), ..Spec::default() };
            z.left = sp.left;
            z.width = sp.width;
            pad(body, sign_of(n < 0, sp), "", &z, true)
        }
        b'u' | b'x' | b'X' | b'o' => {
            let n: u64 = match sp.bits {
                64 => bits,
                16 => u64::from(bits as u16),
                8 => u64::from(bits as u8),
                _ => u64::from(bits as u32),
            };
            let mut body = match conv {
                b'u' => n.to_string(),
                b'x' => format!("{n:x}"),
                b'X' => format!("{n:X}"),
                _ => format!("{n:o}"),
            };
            if let Some(p) = sp.precision {
                if p == 0 && n == 0 {
                    body.clear();
                } else if body.len() < p {
                    body.insert_str(0, &"0".repeat(p - body.len()));
                }
            }
            let prefix = match conv {
                b'x' if sp.alt && n != 0 => "0x",
                b'X' if sp.alt && n != 0 => "0X",
                b'o' if sp.alt && !body.starts_with('0') => "0",
                _ => "",
            };
            let z = Spec { left: sp.left, width: sp.width, zero: sp.zero && sp.precision.is_none(), ..Spec::default() };
            pad(body, "", prefix, &z, true)
        }
        b'c' => pad(char::from(bits as u8).to_string(), "", "", sp, false),
        b'p' => pad(format!("{bits:016X}"), "", "", sp, false),
        // `%s` lirait une chaîne à l'adresse des bits du réel : rien.
        _ => String::new(),
    }
}

/// `snprintf(buf, 256, format, value)` : une seule valeur passée ; une
/// conversion de plus lit ce qui traîne derrière (ici zéro). Le texte est
/// coupé à 255 octets.
pub fn printf_double(format: &str, v: f64) -> String {
    let f = format.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut used = false;
    let mut i = 0;
    while i < f.len() {
        if f[i] != b'%' {
            out.push(f[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut sp = Spec { bits: 32, ..Spec::default() };
        while i < f.len() {
            match f[i] {
                b'-' => sp.left = true,
                b'+' => sp.plus = true,
                b' ' => sp.space = true,
                b'#' => sp.alt = true,
                b'0' => sp.zero = true,
                _ => break,
            }
            i += 1;
        }
        if i < f.len() && f[i] == b'*' {
            i += 1;
        } else {
            while i < f.len() && f[i].is_ascii_digit() {
                sp.width = sp.width.saturating_mul(10).saturating_add(usize::from(f[i] - b'0'));
                i += 1;
            }
        }
        if i < f.len() && f[i] == b'.' {
            i += 1;
            let mut p = 0usize;
            if i < f.len() && f[i] == b'*' {
                i += 1;
            } else {
                while i < f.len() && f[i].is_ascii_digit() {
                    p = p.saturating_mul(10).saturating_add(usize::from(f[i] - b'0'));
                    i += 1;
                }
            }
            sp.precision = Some(p);
        }
        // Longueurs : `hh`, `h`, `l`, `ll`, `L`, `I32`, `I64`, `I`, `j`, `z`, `t`, `w`.
        loop {
            let rest = &f[i.min(f.len())..];
            let (n, bits) = if rest.starts_with(b"hh") {
                (2, 8)
            } else if rest.starts_with(b"ll") || rest.starts_with(b"I64") {
                (if rest[0] == b'I' { 3 } else { 2 }, 64)
            } else if rest.starts_with(b"I32") {
                (3, 32)
            } else if let Some(&c) = rest.first() {
                match c {
                    b'h' => (1, 16),
                    b'l' | b'L' | b'w' => (1, sp.bits),
                    b'I' | b'j' | b'z' | b't' => (1, 64),
                    _ => break,
                }
            } else {
                break;
            };
            sp.bits = bits;
            i += n;
        }
        let Some(&conv) = f.get(i) else { break };
        i += 1;
        if conv == b'%' {
            out.push(b'%');
            continue;
        }
        if conv == b'n' {
            continue;
        }
        let arg = if used { 0.0 } else { v };
        used = true;
        out.extend_from_slice(convert(&sp, conv, arg).as_bytes());
    }
    out.truncate(255);
    String::from_utf8_lossy(&out).into_owned()
}

// --------------------------------------------------------------- sscanf

/// Longueur du plus long réel lisible au début de `b` (`strtod`), au plus
/// `max` octets ; 0 si aucun.
fn float_len(b: &[u8], max: usize) -> usize {
    let b = &b[..b.len().min(max)];
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let rest: Vec<u8> = b[i..].iter().take(8).map(u8::to_ascii_lowercase).collect();
    if rest.starts_with(b"infinity") {
        return i + 8;
    }
    if rest.starts_with(b"inf") || rest.starts_with(b"nan") {
        return i + 3;
    }
    let digits = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    if !b[digits..i].iter().any(u8::is_ascii_digit) {
        return 0;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let save = i;
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if i < b.len() && b[i].is_ascii_digit() {
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        } else {
            i = save;
        }
    }
    i
}

/// Entier lu au début de `b` en base `radix` : longueur et valeur
/// (débordement en boucle, comme la CRT) ; `None` sans chiffre.
fn int_prefix(b: &[u8], max: usize, radix: u32) -> Option<(usize, u64)> {
    let b = &b[..b.len().min(max)];
    let mut i = 0;
    let neg = i < b.len() && b[i] == b'-';
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut radix = radix;
    if radix == 0 {
        radix = if b[i..].starts_with(b"0x") || b[i..].starts_with(b"0X") {
            16
        } else if b.get(i) == Some(&b'0') {
            8
        } else {
            10
        };
    }
    if radix == 16
        && (b[i..].starts_with(b"0x") || b[i..].starts_with(b"0X"))
        && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        i += 2;
    }
    let start = i;
    let mut v: u64 = 0;
    while let Some(d) = b.get(i).and_then(|c| char::from(*c).to_digit(radix)) {
        v = v.wrapping_mul(u64::from(radix)).wrapping_add(u64::from(d));
        i += 1;
    }
    (i > start).then(|| (i, if neg { v.wrapping_neg() } else { v }))
}

/// `sscanf(text, format, &value)` avec `value` un `double` à 0 : seule la
/// première affectation compte (les suivantes écriraient ailleurs). Un `%f`
/// sans `l` n'écrit qu'un `float` dans les 4 octets de poids faible, un `%d`
/// un entier : le réel garde ces bits tels quels.
pub fn sscanf_double(text: &str, format: &str) -> f64 {
    let t = text.as_bytes();
    let f = format.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    let mut bytes = [0u8; 8];
    let skip_ws = |i: &mut usize| {
        while *i < t.len() && t[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    while j < f.len() {
        if f[j].is_ascii_whitespace() {
            skip_ws(&mut i);
            j += 1;
            continue;
        }
        if f[j] != b'%' {
            if t.get(i) != Some(&f[j]) {
                break;
            }
            i += 1;
            j += 1;
            continue;
        }
        j += 1;
        if f.get(j) == Some(&b'%') {
            skip_ws(&mut i);
            if t.get(i) != Some(&b'%') {
                break;
            }
            i += 1;
            j += 1;
            continue;
        }
        let suppress = f.get(j) == Some(&b'*');
        if suppress {
            j += 1;
        }
        let mut width = 0usize;
        while j < f.len() && f[j].is_ascii_digit() {
            width = width.saturating_mul(10).saturating_add(usize::from(f[j] - b'0'));
            j += 1;
        }
        let max = if width == 0 { usize::MAX } else { width };
        let mut size = 4usize;
        loop {
            let rest = &f[j.min(f.len())..];
            if rest.starts_with(b"hh") {
                size = 1;
                j += 2;
            } else if rest.starts_with(b"ll") {
                size = 8;
                j += 2;
            } else if rest.starts_with(b"I64") {
                size = 8;
                j += 3;
            } else if rest.starts_with(b"I32") {
                size = 4;
                j += 3;
            } else {
                match rest.first() {
                    Some(b'h') => size = 2,
                    Some(b'l' | b'L') => size = 8,
                    Some(b'j' | b'z' | b't' | b'I') => size = 8,
                    _ => break,
                }
                j += 1;
            }
        }
        let Some(&conv) = f.get(j) else { break };
        j += 1;
        if conv == b'n' {
            continue;
        }
        if !matches!(conv, b'c') {
            skip_ws(&mut i);
        }
        let rest = &t[i.min(t.len())..];
        let mut store = |v: &[u8]| {
            let n = v.len().min(8);
            bytes[..n].copy_from_slice(&v[..n]);
        };
        match conv {
            b'f' | b'e' | b'g' | b'E' | b'G' | b'a' | b'F' => {
                let n = float_len(rest, max);
                if n == 0 {
                    break;
                }
                let v = obs_util::cfmt::strtod(&String::from_utf8_lossy(&rest[..n]));
                i += n;
                if !suppress {
                    if size == 8 {
                        store(&v.to_le_bytes());
                    } else {
                        store(&(v as f32).to_le_bytes());
                    }
                    break;
                }
            }
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' => {
                let radix = match conv {
                    b'd' | b'u' => 10,
                    b'i' => 0,
                    b'o' => 8,
                    _ => 16,
                };
                let Some((n, v)) = int_prefix(rest, max, radix) else { break };
                i += n;
                if !suppress {
                    store(&v.to_le_bytes()[..size.min(8)]);
                    break;
                }
            }
            b'c' => {
                let n = if width == 0 { 1 } else { width };
                if rest.len() < n {
                    break;
                }
                i += n;
                if !suppress {
                    store(&rest[..n]);
                    break;
                }
            }
            b's' => {
                let n = rest.iter().take(max).take_while(|c| !c.is_ascii_whitespace()).count();
                if n == 0 {
                    break;
                }
                i += n;
                if !suppress {
                    let mut v = rest[..n].to_vec();
                    v.push(0);
                    store(&v);
                    break;
                }
            }
            _ => break,
        }
    }
    f64::from_le_bytes(bytes)
}

/// `sscanf(text, "%u:%u:%u", …)` réduit : jusqu'à `n` entiers non signés
/// séparés par « : ».
pub fn scan_uints(text: &[u8], n: usize) -> Vec<u32> {
    let mut out = Vec::new();
    let mut i = 0;
    while out.len() < n {
        if !out.is_empty() {
            if text.get(i) != Some(&b':') {
                break;
            }
            i += 1;
        }
        while i < text.len() && text[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some((len, v)) = int_prefix(&text[i.min(text.len())..], usize::MAX, 10) else { break };
        out.push(v as u32);
        i += len;
    }
    out
}

// ------------------------------------------------------------- strftime

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `strftime(buf, 256, format, gmtime(&t))` dans la locale « C » de
/// l'UCRT : vide si `gmtime` échoue (avant 1970 ou après l'an 3000), si un
/// code est inconnu ou si le texte ne tient pas dans 256 octets.
pub fn strftime_gm(format: &str, t: i64) -> String {
    use chrono::{Datelike, Timelike};
    if !(0..=32_535_244_799).contains(&t) {
        return String::new();
    }
    let Some(dt) = chrono::DateTime::from_timestamp(t, 0).map(|d| d.naive_utc()) else { return String::new() };
    let f = format.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    let (y, mo, d) = (dt.year(), dt.month(), dt.day());
    let (h, mi, s) = (dt.hour(), dt.minute(), dt.second());
    let wd = dt.weekday().num_days_from_sunday() as usize;
    let yd = dt.ordinal0();
    while i < f.len() {
        if f[i] != b'%' {
            out.push(f[i]);
            i += 1;
            continue;
        }
        i += 1;
        // `#` : sans zéros de tête (et formes longues pour %c, %x).
        let alt = f.get(i) == Some(&b'#');
        if alt {
            i += 1;
        }
        let Some(&c) = f.get(i) else { return String::new() };
        i += 1;
        let n2 = |v: u32| if alt { v.to_string() } else { format!("{v:02}") };
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        // Semaines (`%U` : dimanche, `%W` : lundi).
        let week = |first: usize| (yd as usize + 7 - (wd + 7 - first) % 7) / 7;
        // Semaine et année ISO 8601.
        let iso = dt.iso_week();
        let piece = match c {
            b'a' => DAYS[wd][..3].to_owned(),
            b'A' => DAYS[wd].to_owned(),
            b'b' | b'h' => MONTHS[mo as usize - 1][..3].to_owned(),
            b'B' => MONTHS[mo as usize - 1].to_owned(),
            b'c' if alt => {
                format!("{}, {} {:02}, {} {:02}:{:02}:{:02}", DAYS[wd], MONTHS[mo as usize - 1], d, y, h, mi, s)
            }
            b'c' => format!("{mo:02}/{d:02}/{:02} {h:02}:{mi:02}:{s:02}", y % 100),
            b'C' => n2((y / 100) as u32),
            b'd' => n2(d),
            b'D' => format!("{mo:02}/{d:02}/{:02}", y % 100),
            b'e' => {
                if alt {
                    d.to_string()
                } else {
                    format!("{d:2}")
                }
            }
            b'F' => format!("{y:04}-{mo:02}-{d:02}"),
            b'g' => n2((iso.year() % 100) as u32),
            b'G' => iso.year().to_string(),
            b'H' => n2(h),
            b'I' => n2(h12),
            b'j' => {
                if alt {
                    (yd + 1).to_string()
                } else {
                    format!("{:03}", yd + 1)
                }
            }
            b'm' => n2(mo),
            b'M' => n2(mi),
            b'n' => "\n".to_owned(),
            b'p' => if h < 12 { "AM" } else { "PM" }.to_owned(),
            b'r' => format!("{h12:02}:{mi:02}:{s:02} {}", if h < 12 { "AM" } else { "PM" }),
            b'R' => format!("{h:02}:{mi:02}"),
            b'S' => n2(s),
            b't' => "\t".to_owned(),
            b'T' | b'X' => format!("{h:02}:{mi:02}:{s:02}"),
            b'u' => (if wd == 0 { 7 } else { wd }).to_string(),
            b'U' => n2(week(0) as u32),
            b'V' => n2(iso.week()),
            b'w' => wd.to_string(),
            b'W' => n2(week(1) as u32),
            b'x' if alt => format!("{}, {} {:02}, {}", DAYS[wd], MONTHS[mo as usize - 1], d, y),
            b'x' => format!("{mo:02}/{d:02}/{:02}", y % 100),
            b'y' => n2((y % 100) as u32),
            b'Y' => y.to_string(),
            // Décalage et nom du fuseau local (`_timezone`, `_tzname`).
            b'z' => {
                let off = chrono::Local::now().offset().local_minus_utc();
                format!("{}{:02}{:02}", if off < 0 { '-' } else { '+' }, off.abs() / 3600, off.abs() % 3600 / 60)
            }
            b'Z' => String::new(),
            b'%' => "%".to_owned(),
            _ => return String::new(),
        };
        out.extend_from_slice(piece.as_bytes());
    }
    if out.len() >= 256 {
        return String::new();
    }
    String::from_utf8_lossy(&out).into_owned()
}
