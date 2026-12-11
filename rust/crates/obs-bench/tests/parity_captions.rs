//! Parité des sous-titres de la diffusion : `libcaption` compilée telle
//! qu'OBS la livre, appelée comme `add_caption` et
//! `obs_output_output_caption_text2`, contre `obs-app/src/caption_sei.rs`.

#![allow(unsafe_code)]

#[path = "../../obs-app/src/caption_sei.rs"]
#[allow(dead_code)]
mod caption_sei;

use caption_sei as cs;
use obs_bench as _;
use std::ffi::{c_char, c_int};

unsafe extern "C" {
    fn cap_c_from_utf8(s: *const c_char) -> u16;
    fn cap_c_sei(text: *const c_char, len: usize, out: *mut u8, cap: usize) -> usize;
    fn cap_c_row(text: *const c_char, len: usize, row: c_int, out: *mut c_char) -> usize;
    fn cap_c_truncate(text: *const c_char, out: *mut c_char) -> usize;
}

fn c_sei(text: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 8192];
    let n = unsafe { cap_c_sei(text.as_ptr().cast(), text.len(), out.as_mut_ptr(), out.len()) };
    assert!(n <= out.len());
    out.truncate(n);
    out
}

fn c_row(text: &[u8], row: usize) -> String {
    let mut out = vec![0u8; 256];
    let n = unsafe { cap_c_row(text.as_ptr().cast(), text.len(), row as c_int, out.as_mut_ptr().cast()) };
    String::from_utf8_lossy(&out[..n]).into_owned()
}

/// Générateur de `rand()` de MSVC, pour des textes reproductibles.
struct Lcg(u32);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        (self.0 >> 16) & 0x7FFF
    }
}

#[test]
fn table_utf8_exhaustive() {
    let mut n = 0;
    for a in 0u8..=255 {
        for b in 0u8..=255 {
            let thirds: Vec<u8> = if a == 0xE2 { (0u8..=255).collect() } else { vec![0] };
            for &c in &thirds {
                let s = [a, b, c, 0];
                let want = unsafe { cap_c_from_utf8(s.as_ptr().cast()) };
                assert_eq!(cs::from_utf8(&s), want, "{a:02X} {b:02X} {c:02X}");
                n += 1;
            }
        }
    }
    assert!(n > 100_000);
}

#[test]
fn sei_des_textes_au_bit_pres() {
    // Lettres, ponctuation, accents français, caractères spéciaux et
    // étendus d'EIA-608, caractères sans équivalent, espaces, retours.
    let alphabet: Vec<&str> = vec![
        "a", "b", "e", "s", "t", "z", "A", "Q", "0", "7", " ", " ", " ", " ", ",", ".", "'", "*", "\\", "^", "_", "`",
        "{", "|", "}", "~", "é", "è", "ê", "à", "â", "ç", "ù", "û", "ô", "î", "ï", "ë", "É", "È", "À", "Ç", "Ô", "®",
        "°", "½", "¿", "™", "¢", "£", "♪", "\u{a0}", "Á", "Ü", "ü", "‘", "’", "¡", "—", "©", "℠", "•", "“", "”", "«",
        "»", "Ã", "ã", "Í", "Ì", "ì", "Ò", "ò", "Õ", "õ", "Ä", "ä", "Ö", "ö", "ß", "¥", "¤", "¦", "Å", "å", "Ø", "ø",
        "┌", "┐", "└", "┘", "█", "÷", "ñ", "Ñ", "€", "日", "😀", "\n", "\r\n", "\t", "\u{7f}",
    ];
    let mut rng = Lcg(1);
    let mut cases = 0;
    for _ in 0..20_000 {
        let len = (rng.next() % 90) as usize;
        let mut t = String::new();
        for _ in 0..len {
            // Des mots : beaucoup de lettres, quelques espaces.
            let i = if rng.next().is_multiple_of(3) {
                (rng.next() as usize) % alphabet.len()
            } else {
                (rng.next() as usize) % 6
            };
            t.push_str(alphabet[i]);
        }
        let b = t.as_bytes();
        assert_eq!(cs::sei_from_text(b), c_sei(b), "{t:?}");
        for r in [0, 1, 2, 3, 14] {
            assert_eq!(cs::Frame::from_text(b).row(r), c_row(b, r), "ligne {r} de {t:?}");
        }
        cases += 1;
    }
    // Textes coupés au milieu d'un caractère (128 octets de `snprintf`).
    let long = "Voilà déjà « très » long, ça dépasse ½ écran — c’est sûr ! ".repeat(4);
    for cut in 1..=long.len().min(140) {
        let b = &long.as_bytes()[..cut];
        assert_eq!(cs::sei_from_text(b), c_sei(b), "coupé à {cut}");
        cases += 1;
    }
    assert!(cases > 20_000);
}

#[test]
fn texte_coupe_comme_snprintf() {
    for t in ["court", &"é".repeat(70), &"abc".repeat(50), &"x€".repeat(40)] {
        let cs_text = t.to_owned() + "\0";
        let mut out = vec![0u8; 256];
        let n = unsafe { cap_c_truncate(cs_text.as_ptr().cast(), out.as_mut_ptr().cast()) };
        let mut track = cs::Track::default();
        track.push(t, 2.0);
        // Le sous-titre gardé est porté par le premier paquet H.264.
        let mut p = vec![0, 0, 0, 1, 0x65];
        track.on_video(0, &mut p, 0.0, 0, cs::Codec::Avc);
        let mut want = vec![0, 0, 0, 1, 0x65, 0, 0, 0, 1];
        want.extend(c_sei(&out[..n]));
        assert_eq!(p, want, "{t}");
    }
}
