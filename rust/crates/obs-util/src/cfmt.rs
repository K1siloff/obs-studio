//! Formatage et lecture des nombres avec la sémantique exacte de la bibliothèque C.
//!
//! OBS écrit ses fichiers avec `printf("%.17g")` (jansson et `os_dtostr`) et
//! `printf("%g")` (`config_set_default_double`). On reproduit ces formats octet
//! pour octet, pour que les fichiers produits par le port Rust soient
//! identiques à ceux d'OBS.

/// Équivalent de `printf("%.*g", precision, value)`.
pub fn format_g(value: f64, precision: usize) -> String {
    let p = precision.max(1);

    if value.is_nan() {
        return if value.is_sign_negative() { "-nan" } else { "nan" }.to_owned();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_owned();
    }

    // L'exposant X est celui qu'aurait la conversion %e avec P-1 décimales
    // (donc après arrondi), comme le dit la norme C.
    let e_repr = format!("{:.*e}", p - 1, value);
    let (mantissa, exp) = e_repr.split_once('e').expect("format {:e} sans exposant");
    let x: i32 = exp.parse().expect("exposant invalide");

    if x < -4 || x >= p as i32 {
        let mut m = mantissa.to_owned();
        strip_trailing_zeros(&mut m);
        let sign = if x < 0 { '-' } else { '+' };
        format!("{m}e{sign}{:02}", x.unsigned_abs())
    } else {
        let decimals = (p as i32 - 1 - x) as usize;
        let mut f = format!("{value:.decimals$}");
        strip_trailing_zeros(&mut f);
        f
    }
}

fn strip_trailing_zeros(s: &mut String) {
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
}

fn ensure_real_marker(s: &mut String) {
    if !s.contains('.') && !s.contains('e') {
        s.push_str(".0");
    }
}

/// `os_dtostr` : `%.17g`, puis `.0` ajouté s'il n'y a ni point ni exposant.
pub fn dtostr(value: f64) -> String {
    let mut s = format_g(value, 17);
    ensure_real_marker(&mut s);
    s
}

/// Format des réels de jansson ≥ 2.14 compilé avec `DTOA_ENABLED` (celui
/// livré avec OBS) : les chiffres les plus courts qui relisent exactement le
/// même nombre (`dtoa` mode 0), mis en forme comme `format_float_short` de
/// CPython. Exposant si le point décimal tombe avant la 4ᵉ décimale ou après
/// le 16ᵉ chiffre (`1e-5`, `1e20`), sinon toujours un point (`1920.0`).
///
/// Renvoie `None` pour NaN et l'infini, que jansson refuse d'encoder.
pub fn json_real(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    // `{:e}` donne le nombre de chiffres le plus court qui relit la même
    // valeur. Parmi les écritures de cette longueur, dtoa garde la plus
    // proche, et le chiffre pair en cas d'égalité parfaite : c'est ce que
    // donne le formatage exact à n chiffres (`{:.N$e}`, arrondi au pair).
    let shortest = format!("{:e}", value.abs());
    let n = shortest.split_once('e')?.0.chars().filter(char::is_ascii_digit).count();
    let sci = format!("{:.*e}", n - 1, value.abs());
    let (mantissa, exp) = sci.split_once('e')?;
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let mut decpt: i32 = exp.parse::<i32>().ok()? + 1;
    let len = digits.len() as i32;

    let mut out = String::with_capacity(32);
    if value.is_sign_negative() {
        out.push('-');
    }
    let mut exp_part = None;
    if decpt <= -4 || decpt > 16 {
        exp_part = Some(decpt - 1);
        decpt = 1;
    }

    if decpt <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-decpt) as usize));
        out.push_str(&digits);
    } else if decpt <= len {
        out.push_str(&digits[..decpt as usize]);
        out.push('.');
        out.push_str(&digits[decpt as usize..]);
        if decpt == len && exp_part.is_none() {
            out.push('0');
        }
    } else {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (decpt - len) as usize));
        out.push_str(".0");
    }
    if out.ends_with('.') {
        out.pop();
    }
    if let Some(e) = exp_part {
        out.push('e');
        out.push_str(&e.to_string());
    }
    Some(out)
}

/// Format des réels d'un jansson sans `DTOA_ENABLED` (anciennes versions,
/// certaines distributions Linux) : `%.17g`, `.0` ajouté si besoin, et
/// l'exposant sans `+` ni zéros de tête (`1e+20` → `1e20`).
pub fn json_real_g17(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let mut s = dtostr(value);
    if let Some(pos) = s.find('e') {
        let (head, tail) = s.split_at(pos + 1);
        let (neg, digits) = match tail.strip_prefix('-') {
            Some(d) => (true, d),
            None => (false, tail.strip_prefix('+').unwrap_or(tail)),
        };
        let digits = digits.trim_start_matches('0');
        let digits = if digits.is_empty() { "0" } else { digits };
        s = format!("{head}{}{digits}", if neg { "-" } else { "" });
    }
    Some(s)
}

/// Caractères ignorés en tête par `strtol`/`strtod` (`isspace`).
fn is_c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
}

fn skip_space(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&b| is_c_space(b)).count();
    &s[n..]
}

/// Lit le signe et les chiffres comme `strtoull` ; renvoie (négatif, valeur, débordement).
fn parse_unsigned(s: &str, base: u32) -> (bool, u64, bool) {
    let mut b = skip_space(s.as_bytes());
    let mut negative = false;
    if let Some((&c, rest)) = b.split_first()
        && (c == b'-' || c == b'+')
    {
        negative = c == b'-';
        b = rest;
    }
    if base == 16 && b.len() > 2 && b[0] == b'0' && (b[1] | 0x20) == b'x' && (b[2] as char).is_ascii_hexdigit() {
        b = &b[2..];
    }

    let mut value: u64 = 0;
    let mut overflow = false;
    for &c in b {
        let Some(d) = (c as char).to_digit(base) else { break };
        match value.checked_mul(base as u64).and_then(|v| v.checked_add(d as u64)) {
            Some(v) => value = v,
            None => overflow = true,
        }
    }
    (negative, value, overflow)
}

/// `strtoll(s, NULL, base)` : préfixe numérique, saturation en cas de débordement.
pub fn strtoll(s: &str, base: u32) -> i64 {
    let (negative, value, overflow) = parse_unsigned(s, base);
    if negative {
        if overflow || value > i64::MAX as u64 + 1 { i64::MIN } else { (value as i64).wrapping_neg() }
    } else if overflow || value > i64::MAX as u64 {
        i64::MAX
    } else {
        value as i64
    }
}

/// `strtoull(s, NULL, base)` : un signe `-` donne la négation modulo 2^64.
pub fn strtoull(s: &str, base: u32) -> u64 {
    let (negative, value, overflow) = parse_unsigned(s, base);
    if overflow {
        u64::MAX
    } else if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

/// `strtod(s, NULL)` : lit le plus long préfixe décimal valide (0.0 sinon).
pub fn strtod(s: &str) -> f64 {
    let b = skip_space(s.as_bytes());
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }

    // inf, infinity, nan (sans tenir compte de la casse)
    let rest = &b[i..];
    let lower: Vec<u8> = rest.iter().take(8).map(u8::to_ascii_lowercase).collect();
    let negative = i > 0 && b[0] == b'-';
    if lower.starts_with(b"inf") {
        return if negative { f64::NEG_INFINITY } else { f64::INFINITY };
    }
    if lower.starts_with(b"nan") {
        return f64::NAN;
    }

    let int_digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    i += int_digits;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        frac_digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if int_digits + frac_digits > 0 {
            i += 1 + frac_digits;
        }
    }
    if int_digits + frac_digits == 0 {
        return 0.0;
    }
    if i < b.len() && (b[i] | 0x20) == b'e' {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exp_digits = b[j..].iter().take_while(|c| c.is_ascii_digit()).count();
        if exp_digits > 0 {
            i = j + exp_digits;
        }
    }

    // Le préfixe ne contient que de l'ASCII : la conversion est sûre.
    let text = std::str::from_utf8(&b[..i]).unwrap_or("0");
    text.parse().unwrap_or(0.0)
}

#[cfg(test)]
#[allow(clippy::excessive_precision)]
mod tests {
    use super::*;

    #[test]
    fn g_comme_printf() {
        assert_eq!(format_g(0.1, 17), "0.10000000000000001");
        assert_eq!(format_g(1.0, 17), "1");
        assert_eq!(format_g(1920.0, 17), "1920");
        assert_eq!(format_g(-1.7777777910232544, 17), "-1.7777777910232544");
        assert_eq!(format_g(1e20, 17), "1e+20");
        assert_eq!(format_g(1.5e-5, 17), "1.5e-05");
        assert_eq!(format_g(0.0001, 6), "0.0001");
        assert_eq!(format_g(0.00001, 6), "1e-05");
        assert_eq!(format_g(123456.0, 6), "123456");
        assert_eq!(format_g(1234567.0, 6), "1.23457e+06");
        assert_eq!(format_g(0.5, 6), "0.5");
        assert_eq!(format_g(9.9999999, 2), "10");
        assert_eq!(format_g(-0.0, 6), "-0");
        assert_eq!(format_g(0.0, 17), "0");
    }

    #[test]
    fn reels_jansson() {
        assert_eq!(json_real(1.0).unwrap(), "1.0");
        assert_eq!(json_real(0.0).unwrap(), "0.0");
        assert_eq!(json_real(-0.0).unwrap(), "-0.0");
        assert_eq!(json_real(0.5).unwrap(), "0.5");
        assert_eq!(json_real(1920.0).unwrap(), "1920.0");
        assert_eq!(json_real(123.456).unwrap(), "123.456");
        assert_eq!(json_real(1e20).unwrap(), "1e20");
        assert_eq!(json_real(1e16).unwrap(), "1e16");
        assert_eq!(json_real(1e15).unwrap(), "1000000000000000.0");
        assert_eq!(json_real(1.5e17).unwrap(), "1.5e17");
        assert_eq!(json_real(1e-5).unwrap(), "1e-5");
        assert_eq!(json_real(0.0001).unwrap(), "0.0001");
        assert_eq!(json_real(0.00039126488263718784).unwrap(), "0.00039126488263718784");
        assert_eq!(json_real(-2.5e-7).unwrap(), "-2.5e-7");
        assert_eq!(json_real(f64::from(-0.53888887_f32)).unwrap(), "-0.5388888716697693");
        assert_eq!(json_real(f64::from(-1.7777778_f32)).unwrap(), "-1.7777777910232544");
        // Égalité parfaite entre deux écritures de 17 chiffres : chiffre pair.
        assert_eq!(json_real(-1022.94000244140625).unwrap(), "-1022.9400024414062");
        assert!(json_real(f64::NAN).is_none());

        assert_eq!(json_real_g17(1e-5).unwrap(), "1.0000000000000001e-5");
        assert_eq!(json_real_g17(1e20).unwrap(), "1e20");
        assert_eq!(dtostr(3.0), "3.0");
    }

    #[test]
    fn entiers_c() {
        assert_eq!(strtoll("  42px", 10), 42);
        assert_eq!(strtoll("-17", 10), -17);
        assert_eq!(strtoll("abc", 10), 0);
        assert_eq!(strtoll("99999999999999999999", 10), i64::MAX);
        assert_eq!(strtoll("-99999999999999999999", 10), i64::MIN);
        assert_eq!(strtoll("ff", 16), 255);
        assert_eq!(strtoll("0xff", 16), 255);
        assert_eq!(strtoull("-1", 10), u64::MAX);
        assert_eq!(strtoull("18446744073709551616", 10), u64::MAX);
    }

    #[test]
    fn reels_c() {
        assert_eq!(strtod("1.5abc"), 1.5);
        assert_eq!(strtod("  -2e3x"), -2000.0);
        assert_eq!(strtod("3e"), 3.0);
        assert_eq!(strtod(".5"), 0.5);
        assert_eq!(strtod("5."), 5.0);
        assert_eq!(strtod("."), 0.0);
        assert_eq!(strtod("x"), 0.0);
        assert!(strtod("INF").is_infinite());
    }
}
