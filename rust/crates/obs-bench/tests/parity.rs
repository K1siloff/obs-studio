//! Parité stricte avec le code C d'OBS : sur les mêmes entrées, le moteur
//! Rust doit produire exactement les mêmes octets et les mêmes valeurs.

use obs_bench::{c, fixtures};
use obs_data::Data;

/// Compare deux textes et montre le premier écart avec un peu de contexte.
#[track_caller]
fn same(rust: &str, c: &str) {
    if rust == c {
        return;
    }
    let at = rust.bytes().zip(c.bytes()).take_while(|(a, b)| a == b).count();
    let ctx = |s: &str| {
        let start = s.floor_char_boundary(at.saturating_sub(60));
        let end = s.ceil_char_boundary((at + 60).min(s.len()));
        s[start..end].to_owned()
    };
    panic!(
        "écart à l'octet {at}
  rust : {:?}
  c    : {:?}",
        ctx(rust),
        ctx(c)
    );
}

fn c_json(text: &str, pretty: bool) -> String {
    let mut d = c::Data::from_json(&c::cstring(text)).expect("le C refuse le JSON");
    d.json(pretty).to_owned()
}

#[test]
fn collection_identique_au_c() {
    c::init();
    let text = fixtures::scene_collection(48, 10, 14).to_json_pretty();
    let rust = Data::from_json(&text).unwrap();
    same(&rust.to_json_pretty(), &c_json(&text, true));
    same(&rust.to_json(), &c_json(&text, false));
    // Le texte produit par le générateur est déjà au format d'OBS.
    same(&rust.to_json_pretty(), &text);
}

/// Valeurs écrites par un JSON plat `{"clé":nombre,...}`.
fn flat_numbers(json: &str) -> Vec<(String, String)> {
    json.trim_matches(|c| c == '{' || c == '}')
        .split(',')
        .map(|kv| {
            let (k, v) = kv.split_once(':').unwrap();
            (k.trim_matches('"').to_owned(), v.to_owned())
        })
        .collect()
}

/// Vrai si la valeur exacte du double tombe pile entre deux écritures les
/// plus courtes (18e chiffre exact égal à 5).
fn exact_tie(v: f64) -> bool {
    let n = format!("{:e}", v.abs()).split_once('e').unwrap().0.chars().filter(char::is_ascii_digit).count();
    let exact = format!("{:.80e}", v.abs());
    let digits: String = exact.split_once('e').unwrap().0.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    digits.len() == n + 1 && digits.ends_with('5')
}

/// Réels : même texte que jansson (dtoa), sauf sur les égalités parfaites que
/// la branche approchée « BF96 » de dtoa tranche parfois vers le bas (environ
/// 1 valeur f32 sur 1,5 million) ; les deux textes relisent alors exactement
/// le même double. `PARITY_REALS=500000` pour une passe plus large.
#[test]
fn reels_identiques_a_jansson_dtoa() {
    c::init();
    let iter: usize = std::env::var("PARITY_REALS").ok().and_then(|v| v.parse().ok()).unwrap_or(20_000);
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut d = Data::new();
    for i in 0..iter {
        let v = match i % 4 {
            // bits quelconques : toutes les magnitudes
            0 => f64::from_bits(next()),
            // valeurs typiques d'OBS : f32 convertis (positions, échelles)
            1 => f64::from((next() % 4_000_000) as f32 / 1000.0 - 2000.0),
            2 => (next() % 1_000_000) as f64 / 997.0,
            _ => f64::from(f32::from_bits((next() >> 32) as u32)),
        };
        if v.is_finite() {
            d.set_double(&format!("r{i}"), v);
        }
    }
    let rust = d.to_json();
    let c = c_json(&rust, false);
    if rust == c {
        return;
    }
    let (r, cc) = (flat_numbers(&rust), flat_numbers(&c));
    assert_eq!(r.len(), cc.len());
    let mut ties = 0;
    for ((key, rv), (ckey, cv)) in r.iter().zip(&cc) {
        assert_eq!(key, ckey);
        if rv != cv {
            let (a, b): (f64, f64) = (rv.parse().unwrap(), cv.parse().unwrap());
            assert_eq!(a.to_bits(), b.to_bits(), "{key} : {rv} et {cv} ne relisent pas le même double");
            assert!(exact_tie(a), "{key} : {rv} contre {cv} sans égalité parfaite");
            ties += 1;
        }
    }
    eprintln!("{} réels, {ties} égalité(s) parfaite(s) tranchée(s) autrement par dtoa (même valeur)", r.len());
}

#[test]
fn chaines_et_echappements_identiques() {
    c::init();
    let mut d = Data::new();
    d.set_string("ctl", "a\u{1}b\u{1f}\t\r\n\u{8}\u{c}\"\\/\u{7f}");
    d.set_string("utf8", "é à ü — 漢字 😀");
    d.set_string("vide", "");
    d.set_int("neg", i64::MIN);
    d.set_int("max", i64::MAX);
    d.set_bool("vrai", true);
    d.set_null("nul");
    d.set_obj("vide_obj", Data::new());
    d.set_array("vide_tab", obs_data::DataArray::new());
    let text = d.to_json_pretty();
    same(&text, &c_json(&text, true));
}

#[test]
fn ini_memes_valeurs_que_le_c() {
    c::init();
    let texts = [
        fixtures::basic_ini(),
        "\u{feff}[A]\n  x = 1 \n#c=2\nsans\n[B]\r\ny=0x1F\r\nz=TRUE\nw=-12abc\nv=a\\nb\\\\c\\q\n[]\n[C]\nq=1\n"
            .to_owned(),
        "avant\n[S]\nk=v\nfin".to_owned(),
        "[S]\nk=1\nk=2\n".to_owned(),
    ];
    let keys = [
        ("A", "x "),
        ("A", "x"),
        ("A", "#c"),
        ("B", "y"),
        ("B", "z"),
        ("B", "w"),
        ("B", "v"),
        ("C", "q"),
        ("S", "k"),
        ("S", "fin"),
    ];
    for text in &texts {
        // Le C attend le texte sans BOM (os_fread_utf8 le retire).
        let text = text.trim_start_matches('\u{feff}');
        let cconf = c::Config::parse(&c::cstring(text)).unwrap();
        let rconf = obs_config::Config::parse(text);
        let all_keys = keys.iter().copied().chain(fixtures::INI_LOOKUPS.iter().copied());
        for (s, k) in all_keys {
            let (cs, ck) = (c::cstring(s), c::cstring(k));
            assert_eq!(rconf.get_string(s, k), cconf.get_string(&cs, &ck), "chaîne [{s}] {k:?} dans {text:?}");
            assert_eq!(rconf.get_int(s, k), cconf.get_int(&cs, &ck), "entier [{s}] {k:?}");
            assert_eq!(rconf.get_bool(s, k), cconf.get_bool(&cs, &ck), "booléen [{s}] {k:?}");
        }
    }
}

// ------------------------------------------------------------ callback/

fn rust_decl(s: &str) -> Option<String> {
    obs_callback::parse_decl(s).ok().map(|d| d.to_string())
}

#[test]
fn declarations_reelles_comme_le_c() {
    c::init();
    let real = fixtures::real_declarations();
    assert!(real.len() > 100, "seulement {} déclarations trouvées", real.len());
    for d in &real {
        let c = c::decl_canon(&c::cstring(d));
        assert!(c.is_some(), "le C refuse une déclaration réelle : {d}");
        assert_eq!(rust_decl(d), c, "{d:?}");
    }
}

#[test]
fn declarations_abimees_comme_le_c() {
    c::init();
    let real = fixtures::real_declarations();
    let n: usize = std::env::var("PARITY_DECLS").ok().and_then(|v| v.parse().ok()).unwrap_or(50_000);
    let variants = fixtures::declaration_variants(&real, n);
    let (mut accepted, mut refused, mut skipped) = (0, 0, 0);
    let trace = std::env::var_os("PARITY_TRACE").is_some();
    for v in &variants {
        if trace {
            eprintln!("{v:?}");
        }
        // Le C lit de la mémoire non initialisée ou un pointeur nul sur
        // ces chaînes ; le Rust les refuse.
        if obs_callback::decl::crashes_libobs(v) {
            assert_eq!(rust_decl(v), None, "{v:?}");
            skipped += 1;
            continue;
        }
        let c = c::decl_canon(&c::cstring(v));
        assert_eq!(rust_decl(v), c, "{v:?}");
        if c.is_some() { accepted += 1 } else { refused += 1 }
    }
    // Le jeu doit exercer les deux issues.
    assert!(accepted > n / 10 && refused > n / 10, "{accepted} acceptées, {refused} refusées");
    assert!(skipped < n / 10, "{skipped} chaînes évitées");
    eprintln!("{accepted} acceptées, {refused} refusées à l'identique ; {skipped} évitées (défaut du C)");
}

#[test]
fn ajout_de_signaux_comme_le_c() {
    c::init();
    // Toutes les déclarations réelles dans un seul gestionnaire : les noms
    // en double (« activate », « destroy »…) doivent être refusés pareil.
    let mut decls = fixtures::real_declarations();
    decls.extend(fixtures::declaration_variants(&decls.clone(), 2000));
    let mut ch = c::Signals::new(&[], &c::cstring("volume"), 0);
    let rh = obs_callback::SignalHandler::new();
    for d in decls.iter().filter(|d| !obs_callback::decl::crashes_libobs(d)) {
        assert_eq!(rh.add(d).is_ok(), ch.add(&c::cstring(d)), "{d:?}");
    }
}

#[test]
fn calldata_memes_valeurs_que_le_c() {
    c::init();
    // Chaque nom garde un type (le C relit sans contrôle de type).
    const NAMES: [(&str, u8); 8] = [
        ("source", 0),
        ("volume", 1),
        ("muted", 2),
        ("new_name", 3),
        ("prev_name", 3),
        ("flags", 0),
        ("balance", 1),
        ("x", 3),
    ];
    let mut seed = 0x1234_5678_u64;
    let mut rnd = |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for _round in 0..200 {
        let mut cd = c::Calldata::default();
        let mut rd = obs_callback::Calldata::new();
        for _ in 0..rnd(40) {
            let (name, ty) = NAMES[rnd(NAMES.len() as u64) as usize];
            let cn = c::cstring(name);
            match ty {
                0 => {
                    let v = rnd(u64::MAX) as i64 - (1 << 40);
                    cd.set_int(&cn, v);
                    rd.set_int(name, v);
                }
                1 => {
                    let v = rnd(1_000_000) as f64 / 7.0;
                    cd.set_float(&cn, v);
                    rd.set_float(name, v);
                }
                2 => {
                    let v = rnd(2) == 1;
                    cd.set_bool(&cn, v);
                    rd.set_bool(name, v);
                }
                _ => {
                    // Longueurs variées : agrandit et rétrécit la pile du C.
                    let v = (rnd(5) != 0).then(|| "é".repeat(rnd(60) as usize));
                    cd.set_string(&cn, v.as_deref().map(c::cstring).as_deref());
                    rd.set_string(name, v.as_deref());
                }
            }
            for (name, ty) in NAMES {
                let cn = c::cstring(name);
                match ty {
                    0 => assert_eq!(rd.get_int(name), cd.get_int(&cn), "{name}"),
                    1 => assert_eq!(rd.get_float(name).map(f64::to_bits), cd.get_float(&cn).map(f64::to_bits)),
                    2 => assert_eq!(rd.get_bool(name), cd.get_bool(&cn), "{name}"),
                    _ => assert_eq!(rd.get_string(name).map(|s| s.map(str::to_owned)), cd.get_string(&cn), "{name}"),
                }
            }
        }
    }
}
