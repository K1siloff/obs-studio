//! Les effets livrés avec OBS se compilent tous.

use super::*;
use std::path::Path;

fn effects() -> Vec<std::path::PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut out = Vec::new();
    for dir in [
        "libobs/data",
        "plugins/obs-filters/data",
        "plugins/obs-transitions/data",
        "plugins/text-freetype2/data",
        "plugins/nv-filters/data",
    ] {
        let mut v: Vec<_> =
            std::fs::read_dir(root.join(dir)).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        v.retain(|p| p.extension().is_some_and(|x| x == "effect"));
        out.extend(v);
    }
    out.sort();
    out
}

#[test]
fn effets_d_obs_compiles() {
    let mut failed = Vec::new();
    let all = effects();
    assert!(all.len() >= 49, "{}", all.len());
    for p in &all {
        match create_from_file(&p.to_string_lossy()) {
            Ok(e) => {
                let has = std::fs::read_to_string(p).unwrap().lines().any(|l| {
                    (l.starts_with("technique") && !l.ends_with(char::from(92))) || l.starts_with("TECHNIQUE(")
                });
                assert_eq!(!e.techniques.is_empty(), has, "{}", p.display());
            }
            Err(e) => failed.push(format!("{}:\n{e}", p.display())),
        }
    }
    assert!(failed.is_empty(), "{} / {} en échec :\n{}", failed.len(), all.len(), failed.join("\n"));
}

#[test]
fn lexer_comme_libobs() {
    let (t, ok) = lexer::lex("float4 a = 1.0f; // note\n/* bloc */x.5 \"a\\\"b\"", "f");
    assert!(ok);
    let texts: Vec<&str> = t.iter().map(|t| &*t.text).collect();
    assert_eq!(
        texts,
        ["float4", " ", "a", " ", "=", " ", "1.0f", ";", "  ", "\n", " ", "x", ".5", " ", "\"a\\\"b\"", ""]
    );
    // Commentaire `/*` non fermé : échec.
    assert!(!lexer::lex("a /* b", "f").1);
}

#[test]
fn preprocesseur_comme_libobs() {
    let src = "#define N 3\n#define ADD(a, b) ((a) + (b))\n#if N >= 2\nint x = ADD(N, 1);\n#else\nint y;\n#endif\n#ifdef _D3D11\nfloat d;\n#endif\n";
    let cf = parse::Cf::parse(src, "f", &[PREPROCESSOR_NAME], &|_| None).unwrap();
    let text: String = cf.t.iter().map(|t| &*t.text).collect();
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(compact, "int x = (( 3 ) + ( 1 )); float d;");
    assert!(cf.errors.is_empty());
}
