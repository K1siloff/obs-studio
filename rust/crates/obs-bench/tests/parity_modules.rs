//! Parité des modules avec `obs-module.c` et `util/platform-windows.c` :
//! découverte (`find_modules_in_path`), dossier de données
//! (`make_data_directory`) et reconnaissance des plugins (`get_plugin_info`).
//!
//! `PARITY_MODULES` : nombre d'arborescences aléatoires (300 par défaut) ;
//! `PARITY_PE` : nombre de fichiers PE aléatoires (3 000 par défaut).

use obs_module::{ModulePath, ModuleType, find_modules_in_path, make_data_directory};
use std::path::{Path, PathBuf};

fn kind_of(k: i32) -> ModuleType {
    match k {
        1 => ModuleType::Core,
        2 => ModuleType::Plugin,
        3 => ModuleType::LegacyPlugin,
        _ => ModuleType::Undefined,
    }
}

fn rust_find(bin: &str, data: &str, kind: i32) -> String {
    let omp = ModulePath { bin: bin.into(), data: data.into(), kind: kind_of(kind) };
    find_modules_in_path(&omp)
        .iter()
        .map(|m| format!("{}|{}|{}|{}\n", m.name, m.bin_path, m.data_path, m.kind.to_int()))
        .collect()
}

fn same_find(bin: &str, data: &str, kind: i32) -> usize {
    let c = obs_bench::c::find_modules(bin, data, kind);
    let r = rust_find(bin, data, kind);
    assert_eq!(r, c, "bin={bin} data={data}");
    c.lines().count()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.below(v.len())]
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("obs-parity-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn slash(&self) -> String {
        self.0.to_string_lossy().replace('\\', "/")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Un nom peut déjà exister comme dossier ou comme fichier : on garde le
/// premier.
fn touch(p: &Path) {
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(p, b"x");
}

fn mkdir(p: &Path) {
    let _ = std::fs::create_dir_all(p);
}

/// La vraie installation d'OBS et le dossier des plugins tiers, s'ils sont
/// présents sur la machine (seuls les noms sont lus).
#[test]
fn installation_reelle() {
    let install = "C:/Program Files/obs-studio";
    let cases = [
        (format!("{install}/obs-plugins/64bit"), format!("{install}/data/obs-plugins/%module%"), 3),
        (format!("{install}/obs-plugins/64bit/"), format!("{install}/data/obs-plugins/%module%/"), 2),
        (
            "C:/ProgramData/obs-studio/plugins/%module%/bin/64bit".into(),
            "C:/ProgramData/obs-studio/plugins/%module%/data".into(),
            2,
        ),
        (
            "C:/ProgramData/obs-studio/plugins/%module%/bin/64bit/".into(),
            "C:/ProgramData/obs-studio/plugins/%module%/data".into(),
            3,
        ),
        (
            "C:\\Program Files\\obs-studio\\obs-plugins\\64bit".into(),
            "C:\\Program Files\\obs-studio\\data\\obs-plugins\\%module%".into(),
            3,
        ),
        ("C:/Dossier/absent".into(), "C:/Dossier/absent/%module%".into(), 2),
    ];
    let mut total = 0;
    for (bin, data, kind) in &cases {
        total += same_find(bin, data, *kind);
    }
    eprintln!("installation réelle : {total} modules trouvés, identiques");
}

/// Arborescences aléatoires : préfixe `lib`, noms à plusieurs points,
/// extension en majuscules, dossiers sans binaire, données absentes.
#[test]
fn arborescences_aleatoires() {
    let n: usize = std::env::var("PARITY_MODULES").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let mut rng = Rng(0x05EE_D0B5_u64);
    let names =
        ["alpha", "libbeta", "LIBgamma", "lib", "li", "obs.text", "a.b.c", "x", "libx.y", "Zed", "dllx", "plug-in"];
    let exts = [".dll", ".DLL", ".Dll", ".dll.bak", ".so", "", ".txt"];
    let mut found = 0;
    for i in 0..n {
        let t = Temp::new(&format!("tree{i}"));
        let root = t.slash();
        // Mode fichiers : bin/<nom><ext>
        for _ in 0..rng.below(8) {
            let name = format!("{}{}", rng.pick(&names), rng.pick(&exts));
            if rng.below(5) == 0 {
                mkdir(&t.0.join("bin").join(&name));
            } else {
                touch(&t.0.join("bin").join(&name));
            }
        }
        // Mode dossiers : plugins/<dossier>/bin/64bit/[lib]<dossier>.dll
        for _ in 0..rng.below(6) {
            let dir = rng.pick(&names).to_owned();
            let base = t.0.join("plugins").join(&dir);
            mkdir(&base);
            let stem = dir.rsplit_once('.').map_or(dir.as_str(), |(s, _)| s).to_owned();
            match rng.below(4) {
                0 => touch(&base.join("bin/64bit").join(format!("{stem}.dll"))),
                1 => touch(&base.join("bin/64bit").join(format!("lib{stem}.dll"))),
                2 => touch(&base.join("bin/64bit").join(format!("{stem}.DLL"))),
                _ => {}
            }
            if rng.below(2) == 0 {
                touch(&base.join("bin/64bit/autre.dll"));
            }
        }
        // Données : avec ou sans le préfixe `lib`.
        for _ in 0..rng.below(6) {
            let name = rng.pick(&names);
            let name = if rng.below(2) == 0 { name.strip_prefix("lib").unwrap_or(name) } else { name };
            mkdir(&t.0.join("data").join(name));
        }
        if rng.below(4) == 0 {
            touch(&t.0.join("plugins/fichier.dll"));
        }

        let data_forms =
            [format!("{root}/data/%module%"), format!("{root}/data/%module%/"), format!("{root}/data"), String::new()];
        let data = &data_forms[rng.below(data_forms.len())];
        let kind = rng.below(4) as i32;
        found += same_find(&format!("{root}/bin"), data, kind);
        found += same_find(&format!("{root}/bin/"), data, kind);
        found +=
            same_find(&format!("{root}/plugins/%module%/bin/64bit"), &format!("{root}/plugins/%module%/data"), kind);
        found += same_find(&format!("{root}/plugins/%module%"), data, kind);
        found += same_find(&format!("{root}/plugins/%module%/bin/64bit/"), data, kind);
        found += same_find(&format!("{root}\\bin"), data, kind);

        for name in names {
            for d in &data_forms {
                assert_eq!(make_data_directory(name, d), obs_bench::c::module_data_dir(name, d), "{name} {d}");
            }
        }
    }
    eprintln!("découverte : {n} arborescences, {found} modules trouvés, identiques");
}

// ------------------------------------------------------------ get_plugin_info

/// Un PE32+ minimal : `exports` dans une section `.edata` parmi d'autres.
fn make_pe(rng: &mut Rng, exports: &[&str]) -> Vec<u8> {
    let nt = 0x80usize;
    let nsec = 1 + rng.below(4);
    let export_sec = rng.below(nsec);
    let opt_size = 240usize;
    let sec_table = nt + 24 + opt_size;
    let file_align = 0x200usize;
    let headers_end = (sec_table + nsec * 40).div_ceil(file_align) * file_align;

    // Section d'exports : répertoire, table des noms, chaînes.
    let mut edata = vec![0u8; 40];
    let names_off = edata.len();
    edata.resize(names_off + exports.len() * 4, 0);
    let mut strings = Vec::new();
    for e in exports {
        strings.push(edata.len());
        edata.extend_from_slice(e.as_bytes());
        edata.push(0);
    }

    let mut out = vec![0u8; headers_end];
    out[0] = b'M';
    out[1] = b'Z';
    out[0x3C..0x40].copy_from_slice(&(nt as u32).to_le_bytes());
    out[nt..nt + 4].copy_from_slice(b"PE\0\0");
    out[nt + 4..nt + 6].copy_from_slice(&0x8664u16.to_le_bytes());
    out[nt + 6..nt + 8].copy_from_slice(&(nsec as u16).to_le_bytes());
    out[nt + 20..nt + 22].copy_from_slice(&(opt_size as u16).to_le_bytes());
    out[nt + 24..nt + 26].copy_from_slice(&0x20Bu16.to_le_bytes());

    let mut export_va = 0u32;
    for s in 0..nsec {
        let va = 0x1000 * (s as u32 + 1);
        let raw = out.len();
        let body: Vec<u8> = if s == export_sec {
            export_va = va;
            let mut b = edata.clone();
            b[24..28].copy_from_slice(&(exports.len() as u32).to_le_bytes());
            b[32..36].copy_from_slice(&(va + names_off as u32).to_le_bytes());
            for (j, off) in strings.iter().enumerate() {
                b[names_off + j * 4..names_off + j * 4 + 4].copy_from_slice(&(va + *off as u32).to_le_bytes());
            }
            b
        } else {
            (0..32 + rng.below(64)).map(|_| rng.next() as u8).collect()
        };
        out.extend_from_slice(&body);
        out.resize(out.len().div_ceil(file_align) * file_align, 0);
        let h = sec_table + s * 40;
        out[h..h + 6].copy_from_slice(if s == export_sec { b".edata" } else { b".text\0" });
        out[h + 8..h + 12].copy_from_slice(&(body.len() as u32).to_le_bytes());
        out[h + 12..h + 16].copy_from_slice(&va.to_le_bytes());
        let raw_size = (out.len() - raw) as u32;
        out[h + 16..h + 20].copy_from_slice(&raw_size.to_le_bytes());
        out[h + 20..h + 24].copy_from_slice(&(raw as u32).to_le_bytes());
    }
    let dd = nt + 24 + 112;
    out[dd..dd + 4].copy_from_slice(&export_va.to_le_bytes());
    let size = if exports.is_empty() && rng.below(2) == 0 { 0 } else { edata.len() as u32 };
    out[dd + 4..dd + 8].copy_from_slice(&size.to_le_bytes());
    out
}

#[cfg(windows)]
fn same_pe(path: &Path, skipped: &mut usize) -> bool {
    let bytes = std::fs::read(path).unwrap();
    if obs_module::pe::reads_outside_mapping(&bytes) {
        *skipped += 1;
        return false;
    }
    let p = path.to_string_lossy().replace('\\', "/");
    let c = obs_bench::c::plugin_info(&p);
    assert_eq!(obs_module::is_obs_plugin(&p), c, "{p}");
    assert_eq!(obs_module::is_obs_plugin_bytes(&bytes), c, "{p}");
    c
}

/// Les DLL de l'installation d'OBS et de Windows.
#[cfg(windows)]
#[test]
fn plugins_reels() {
    let dirs = [
        "C:/Program Files/obs-studio/obs-plugins/64bit",
        "C:/Program Files/obs-studio/bin/64bit",
        "C:/ProgramData/obs-studio/plugins",
        "C:/Windows/System32",
    ];
    let (mut files, mut plugins, mut skipped) = (0, 0, 0);
    for d in dirs {
        let mut stack = vec![PathBuf::from(d)];
        let mut taken = 0;
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    if !d.ends_with("System32") {
                        stack.push(p);
                    }
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll")) && taken < 400 {
                    taken += 1;
                    files += 1;
                    plugins += usize::from(same_pe(&p, &mut skipped));
                }
            }
        }
    }
    assert!(skipped == 0, "{skipped} fichiers réels lus hors projection");
    eprintln!("get_plugin_info : {files} DLL réelles, {plugins} plugins OBS, réponses identiques");
}

#[cfg(windows)]
#[test]
fn pe_aleatoires() {
    let n: usize = std::env::var("PARITY_PE").ok().and_then(|v| v.parse().ok()).unwrap_or(3000);
    let mut rng = Rng(0xD11_C0DE);
    let t = Temp::new("pe");
    let pool = ["obs_module_load", "obs_module_unload", "obs_module_load_x", "obs_module_loa", "DllMain", "x", ""];
    let (mut plugins, mut skipped) = (0, 0);
    for i in 0..n {
        let exports: Vec<&str> = (0..rng.below(5)).map(|_| rng.pick(&pool)).collect();
        let mut pe = make_pe(&mut rng, &exports);
        // Quelques octets abîmés, surtout dans les en-têtes.
        for _ in 0..rng.below(4) {
            let at = if rng.below(3) == 0 { rng.below(pe.len()) } else { rng.below(0x80 + 24 + 240 + 160) };
            pe[at] = match rng.below(4) {
                0 => 0,
                1 => 0xFF,
                _ => rng.next() as u8,
            };
        }
        if rng.below(10) == 0 {
            pe.truncate(rng.below(pe.len()));
        }
        let path = t.0.join(format!("p{i}.dll"));
        std::fs::write(&path, &pe).unwrap();
        plugins += usize::from(same_pe(&path, &mut skipped));
    }
    eprintln!(
        "get_plugin_info : {n} fichiers aléatoires, {plugins} plugins, {skipped} écartés (lecture hors projection)"
    );
    assert!(skipped < n / 4, "trop de fichiers écartés : {skipped}");
}

/// La DLL des bancs d'essai est bien reconnue, avec ou sans l'export.
#[cfg(windows)]
#[test]
fn dll_des_bancs() {
    let t = Temp::new("fixture");
    let mut skipped = 0;
    for (with, n) in [(true, 500), (false, 500), (true, 1), (false, 0)] {
        let mut names: Vec<String> = (0..n.max(1) - 1).map(|i| format!("obs_export_{i:03}")).collect();
        if with {
            names.push("obs_module_load".into());
        }
        let p = t.0.join(format!("f{with}{n}.dll"));
        std::fs::write(&p, obs_bench::fixtures::pe_with_exports(&names)).unwrap();
        assert_eq!(same_pe(&p, &mut skipped), with);
    }
    assert_eq!(skipped, 0);
}
