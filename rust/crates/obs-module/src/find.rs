//! Découverte des modules sur le disque (`find_modules_in_path`,
//! `process_found_module`, `parse_binary_from_directory`,
//! `make_data_directory` d'`obs-module.c`).
//!
//! Les chemins sont construits comme les chaînes du C : seules les barres
//! obliques `/` séparent les dossiers (un chemin écrit avec `\` garde
//! ses `\` et son nom de module est pris après le dernier `/`).

use std::path::Path;

/// Extension des modules natifs (`get_module_extension`).
#[cfg(windows)]
pub const MODULE_EXTENSION: &str = ".dll";
#[cfg(target_os = "macos")]
pub const MODULE_EXTENSION: &str = ".plugin";
#[cfg(all(unix, not(target_os = "macos")))]
pub const MODULE_EXTENSION: &str = ".so";

/// Type de module (`enum obs_runtime_module_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModuleType {
    Undefined,
    Core,
    Plugin,
    LegacyPlugin,
}

impl ModuleType {
    pub fn to_int(self) -> i32 {
        match self {
            ModuleType::Undefined => 0,
            ModuleType::Core => 1,
            ModuleType::Plugin => 2,
            ModuleType::LegacyPlugin => 3,
        }
    }
}

/// Un chemin de recherche (`struct obs_module_path`) : `bin` peut contenir
/// `%module%` (un dossier par module), `data` aussi.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModulePath {
    pub bin: String,
    pub data: String,
    pub kind: ModuleType,
}

/// Un module trouvé (`struct obs_module_info2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundModule {
    pub name: String,
    pub bin_path: String,
    pub data_path: String,
    pub kind: ModuleType,
}

/// `os_file_exists` : `FindFirstFile` échoue sur un chemin vide.
pub(crate) fn file_exists(path: &str) -> bool {
    !path.is_empty() && Path::new(path).exists()
}

fn make_data_dir(data_dir: &str, name: &str) -> String {
    let mut d = data_dir.replace("%module%", name);
    if d.ends_with('/') {
        d.pop();
    }
    d
}

/// `make_data_directory` : avec le nom du module, sinon sans son préfixe
/// `lib` (comparaison sans casse) si le premier dossier n'existe pas.
pub fn make_data_directory(name: &str, data_dir: &str) -> String {
    let d = make_data_dir(data_dir, name);
    if !file_exists(&d) && name.len() >= 3 && name.as_bytes()[..3].eq_ignore_ascii_case(b"lib") {
        return make_data_dir(data_dir, &name[3..]);
    }
    d
}

/// `parse_binary_from_directory` : `<dossier>/<nom><ext>`, sinon
/// `<dossier>/lib<nom><ext>`. (Le C prépare aussi un essai en `.so` qu'il
/// écrase aussitôt : il ne sert jamais.)
pub fn parse_binary_from_directory(bin_path: &str, file: &str) -> Option<String> {
    let mut directory = bin_path.replace("%module%", file);
    if !directory.ends_with('/') {
        directory.push('/');
    }
    let plain = format!("{directory}{file}{MODULE_EXTENSION}");
    if file_exists(&plain) {
        return Some(plain);
    }
    let lib = format!("{directory}lib{file}{MODULE_EXTENSION}");
    file_exists(&lib).then_some(lib)
}

/// `os_glob` sur `<search>*` ou `<search>*<ext>` : (nom, est un dossier),
/// dans l'ordre du système de fichiers (sans casse sous Windows).
fn glob(search: &str, ext: Option<&str>) -> Vec<(String, bool)> {
    let dir = match search.strip_suffix('/') {
        Some("") => "/",
        Some(d) => d,
        None => ".",
    };
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(ext) = ext {
            let tail = name.len().checked_sub(ext.len()).map(|i| &name.as_bytes()[i..]);
            let matches = tail.is_some_and(|t| {
                if cfg!(windows) { t.eq_ignore_ascii_case(ext.as_bytes()) } else { t == ext.as_bytes() }
            });
            if !matches {
                continue;
            }
        }
        out.push((name, is_dir(&e)));
    }
    out
}

/// `is_dir` du C : l'attribut « dossier » (vrai aussi pour une jonction).
#[cfg(windows)]
fn is_dir(e: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    e.metadata().is_ok_and(|m| m.file_attributes() & 0x10 != 0)
}

#[cfg(not(windows))]
fn is_dir(e: &std::fs::DirEntry) -> bool {
    e.file_type().is_ok_and(|t| t.is_dir())
}

fn process_found_module(omp: &ModulePath, path: &str, directory: bool) -> Option<FoundModule> {
    let file = path.rsplit('/').next().unwrap_or(path);
    if file == "." || file == ".." {
        return None;
    }
    let name = match file.rfind('.') {
        Some(i) => &file[..i],
        None => file,
    };
    let bin_path = if directory { parse_binary_from_directory(&omp.bin, name)? } else { path.to_owned() };
    if omp.data.is_empty() {
        return None;
    }
    let data_path = make_data_directory(name, &omp.data);
    Some(FoundModule { name: name.to_owned(), bin_path, data_path, kind: omp.kind })
}

/// `find_modules_in_path` : les modules d'un chemin de recherche, dans
/// l'ordre du système de fichiers.
pub fn find_modules_in_path(omp: &ModulePath) -> Vec<FoundModule> {
    let (mut search, directories) = match omp.bin.find("%module%") {
        Some(i) => (omp.bin[..i].to_owned(), true),
        None => (omp.bin.clone(), false),
    };
    if !search.is_empty() && !search.ends_with('/') {
        search.push('/');
    }
    // `make_globent` : le motif jusqu'à son dernier `/` (donc `search`),
    // puis le nom trouvé.
    glob(&search, (!directories).then_some(MODULE_EXTENSION))
        .into_iter()
        .filter(|(_, is_dir)| *is_dir == directories)
        .filter_map(|(name, is_dir)| process_found_module(omp, &format!("{search}{name}"), is_dir))
        .collect()
}
