//! Parité des traductions avec `util/text-lookup.c` : tous les fichiers
//! `locale/*.ini` du dépôt, puis des fichiers aléatoires.
//!
//! `PARITY_LOCALE` : nombre de fichiers aléatoires (5 000 par défaut).

use obs_util::text_lookup::{TextLookup, crashes_libobs};
use std::path::{Path, PathBuf};

fn rust_entries(path: &Path) -> Option<Vec<(String, String)>> {
    let t = TextLookup::from_file(path)?;
    let mut v: Vec<(String, String)> = t.iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
    v.sort();
    Some(v)
}

fn locale_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if p.is_dir() {
            if !matches!(name.as_ref(), ".git" | "rust" | "build" | "deps" | "node_modules") {
                locale_files(&p, out);
            }
        } else if name.ends_with(".ini") && p.parent().is_some_and(|d| d.ends_with("locale")) {
            out.push(p);
        }
    }
}

#[test]
fn fichiers_de_langue_du_depot() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut files = Vec::new();
    locale_files(&root, &mut files);
    assert!(files.len() > 1000, "fichiers de langue trouvés : {}", files.len());
    let mut entries = 0;
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        assert!(!crashes_libobs(&bytes), "{}", f.display());
        let c = obs_bench::c::text_lookup_entries(f.to_str().unwrap());
        let r = rust_entries(f);
        entries += r.as_ref().map_or(0, Vec::len);
        assert_eq!(r, c, "{}", f.display());
    }
    eprintln!("traductions : {} fichiers, {entries} entrées identiques", files.len());
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn fichiers_aleatoires() {
    let n: u64 = std::env::var("PARITY_LOCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(5_000);
    let pieces: [&[u8]; 22] = [
        b"Key",
        b"Name2",
        b"=",
        b"\"",
        b"\\",
        b"\n",
        b"\\\"",
        b"#",
        b" ",
        b"\t",
        b"\n",
        b"\r",
        b"\r\n",
        b"\n\r",
        b"x",
        b"9",
        b"\xC3\xA9",
        b"\xEF\xBB\xBF",
        b"\0",
        b"Val ue",
        b"==",
        b"\"\"",
    ];
    let dir = std::env::temp_dir().join(format!("obs-rs-locale-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fr-FR.ini");
    let (mut compared, mut avoided) = (0, 0);
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for _ in 0..n {
        let mut data = Vec::new();
        if rng.next().is_multiple_of(8) {
            data.extend_from_slice(b"\xEF\xBB\xBF");
        }
        for _ in 0..rng.next() % 40 {
            data.extend_from_slice(pieces[(rng.next() % pieces.len() as u64) as usize]);
        }
        if crashes_libobs(&data) {
            avoided += 1;
            continue;
        }
        std::fs::write(&path, &data).unwrap();
        let c = obs_bench::c::text_lookup_entries(path.to_str().unwrap());
        assert_eq!(rust_entries(&path), c, "{:?}", String::from_utf8_lossy(&data));
        compared += 1;
    }
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("traductions aléatoires : {compared} fichiers identiques, {avoided} évités (débordement du C)");
}
