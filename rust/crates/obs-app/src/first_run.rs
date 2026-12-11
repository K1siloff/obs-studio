//! Premier lancement, comme OBS : sur un ordinateur où OBS n'a jamais
//! tourné, le dossier de configuration, un profil et une collection sont
//! créés (`OBSApp::InitGlobalConfig`, `InitBasicConfigDefaults`,
//! `CreateDefaultScene`, `CreateFirstRunSources`), puis l'assistant de
//! configuration s'ouvre (`OBSInit`).
//!
//! Le dossier est celui d'OBS (`%APPDATA%\obs-studio`) : les deux
//! programmes partagent leurs fichiers. Rien n'est touché quand des
//! collections et un profil existent déjà.

use crate::manage;
use obs_config::{Config, OpenType};
use std::path::{Path, PathBuf};

/// `Str("Untitled")`.
const UNTITLED: &str = "Sans nom";
/// `scaled_vals`.
const SCALED: [f64; 11] = [1.0, 1.25, 1.0 / 0.75, 1.5, 1.0 / 0.6, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0];

/// Canevas et sortie par défaut d'un écran (`InitBasicConfigDefaults`) :
/// au plus 1920×1080 pour le canevas, au plus autant de pixels que
/// 1280×720 pour la sortie.
pub fn default_sizes(screen: (u32, u32)) -> ((u32, u32), (u32, u32)) {
    let (mut cx, mut cy) = if screen.0 == 0 || screen.1 == 0 { (1920, 1080) } else { screen };
    if cx.saturating_mul(cy) > 1920 * 1080 {
        (cx, cy) = (1920, 1080);
    }
    let (mut sx, mut sy) = (cx, cy);
    for s in SCALED {
        if sx * sy <= 1280 * 720 {
            break;
        }
        sx = (f64::from(cx) / s) as u32;
        sy = (f64::from(cy) / s) as u32;
    }
    ((cx, cy), (sx, sy))
}

/// Dossier où OBS range sa configuration, existant ou non.
pub fn target_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OBS_RS_CONFIG") {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("obs-studio"))
}

/// Ce que l'ordinateur offre au premier lancement.
#[derive(Clone, Copy, Debug)]
pub struct Machine {
    pub screen: (u32, u32),
    /// `HasAudioDevices` : sorties, entrées.
    pub desktop_audio: bool,
    pub input_audio: bool,
}

impl Machine {
    fn detect() -> Self {
        use cpal::traits::HostTrait;
        let host = cpal::default_host();
        Self {
            screen: crate::settings::screens().1,
            desktop_audio: host.default_output_device().is_some(),
            input_audio: host.default_input_device().is_some(),
        }
    }
}

/// Crée ce qui manque dans `dir`. Rend vrai si quelque chose a été créé.
pub fn prepare(dir: &Path, machine: impl FnOnce() -> Machine) -> Result<bool, String> {
    let collections = manage::scan_collections(dir);
    let profiles = manage::scan_profiles(dir);
    if !collections.is_empty() && !profiles.is_empty() {
        return Ok(false);
    }
    let m = machine();
    let (base, output) = default_sizes(m.screen);
    // `MakeUserDirs` et `MakeUserProfileDirs`.
    for sub in ["basic/scenes", "basic/profiles", "logs", "profiler_data", "crashes", "plugin_config"] {
        std::fs::create_dir_all(dir.join(sub)).map_err(|e| format!("{sub} : {e}"))?;
    }
    let fresh = !user_flag(dir, "FirstRun");
    let folder = |p: &Path| p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    if profiles.is_empty() {
        let p = manage::new_profile(dir, UNTITLED)?;
        let mut c = Config::open(p.join("basic.ini"), OpenType::Always).map_err(|e| e.to_string())?;
        c.set_uint("Video", "BaseCX", base.0.into());
        c.set_uint("Video", "BaseCY", base.1.into());
        c.set_uint("Video", "OutputCX", output.0.into());
        c.set_uint("Video", "OutputCY", output.1.into());
        c.save_safe("tmp", None).map_err(|e| e.to_string())?;
        set_user(dir, &[("Profile", UNTITLED), ("ProfileDir", &folder(&p))])?;
    }
    if collections.is_empty() {
        let p = manage::new_collection(dir, UNTITLED, base)?;
        if fresh {
            let mut doc = crate::doc::Doc::open(&p, false)?;
            doc.skip_backup();
            for (i, on) in [(0, m.desktop_audio), (2, m.input_audio)] {
                let (key, input, _, name) = crate::settings_audio::GLOBALS[i];
                if on {
                    let id = if input { "wasapi_input_capture" } else { "wasapi_output_capture" };
                    doc.reset_audio_device(key, id, "default", name);
                }
            }
            doc.save_now();
            let _ = std::fs::remove_file(p.with_extension("json.bak"));
        }
        set_user(dir, &[("SceneCollection", UNTITLED), ("SceneCollectionFile", &folder(&p))])?;
    }
    Ok(true)
}

/// `user.ini`, même quand seul `global.ini` existe : OBS 31 et plus n'y
/// range plus rien d'autre que ses propres réglages.
fn set_user(dir: &Path, values: &[(&str, &str)]) -> Result<(), String> {
    let mut c = Config::open(dir.join("user.ini"), OpenType::Always).map_err(|e| e.to_string())?;
    for (k, v) in values {
        c.set_string("Basic", k, v);
    }
    c.save_safe("tmp", None).map_err(|e| e.to_string())
}

fn user_flag(dir: &Path, key: &str) -> bool {
    Config::open(dir.join("user.ini"), OpenType::Existing).is_ok_and(|c| c.get_bool("General", key))
}

/// Au démarrage, avant la fenêtre.
pub fn startup() {
    let Some(dir) = target_dir() else { return };
    match prepare(&dir, Machine::detect) {
        Ok(true) => log::info!("First run: default profile and scene collection created"),
        Ok(false) => {}
        Err(e) => log::error!("First run: {e}"),
    }
}

/// `OBSInit` : l'assistant s'ouvre une seule fois, sauf si OBS a déjà
/// tourné ici (`LastVersion` de `global.ini`).
pub fn wants_wizard(dir: &Path) -> bool {
    if user_flag(dir, "FirstRun") {
        return false;
    }
    let Ok(mut c) = Config::open(dir.join("user.ini"), OpenType::Always) else { return false };
    c.set_bool("General", "FirstRun", true);
    if let Err(e) = c.save_safe("tmp", None) {
        log::warn!("user.ini: {e}");
    }
    !Config::open(dir.join("global.ini"), OpenType::Existing).is_ok_and(|c| c.has_user_value("General", "LastVersion"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PC: Machine = Machine { screen: (2560, 1440), desktop_audio: true, input_audio: false };

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("obs-rs-premier-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn tailles_comme_obs() {
        assert_eq!(default_sizes((1920, 1080)), ((1920, 1080), (1280, 720)));
        assert_eq!(default_sizes((3840, 2160)), ((1920, 1080), (1280, 720)));
        assert_eq!(default_sizes((1280, 720)), ((1280, 720), (1280, 720)));
        assert_eq!(default_sizes((1366, 768)), ((1366, 768), (1092, 614)));
        assert_eq!(default_sizes((0, 0)), ((1920, 1080), (1280, 720)));
    }

    /// Dossier absent : profil, collection et `user.ini` créés, relus par
    /// le programme, avec l'audio des périphériques présents seulement.
    #[test]
    fn ordinateur_neuf() {
        let d = folder("neuf");
        assert!(prepare(&d, || PC).unwrap());
        let cols = manage::scan_collections(&d);
        assert_eq!(cols.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), [UNTITLED]);
        let cur = crate::model::current(&d);
        assert_eq!(cur.collection_name.as_deref(), Some(UNTITLED));
        let p = crate::model::profile(&d, cur.profile_dir.as_deref().unwrap()).unwrap();
        assert_eq!((p.name.as_str(), p.base, p.output), (UNTITLED, (1920, 1080), (1280, 720)));
        let doc = crate::doc::Doc::open(&cols[0].path, true).unwrap();
        let audio = doc.coll.data.get_obj("DesktopAudioDevice1").unwrap();
        assert_eq!((audio.get_string("name"), audio.get_string("id")), ("Audio du bureau", "wasapi_output_capture"));
        assert!(doc.coll.data.get_obj("AuxAudioDevice1").is_none());
        assert_eq!(doc.coll.data.get_string("current_scene"), "Scène");
        // Une seule fois.
        assert!(!prepare(&d, || unreachable!()).unwrap());
        assert!(wants_wizard(&d));
        assert!(!wants_wizard(&d));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Fichiers d'OBS déjà là : rien ne change ; OBS a déjà tourné, pas
    /// d'assistant.
    #[test]
    fn obs_deja_present() {
        let d = folder("present");
        prepare(&d, || PC).unwrap();
        std::fs::write(d.join("global.ini"), "[General]\nLastVersion=536870912\n").unwrap();
        let read = |p: &str| std::fs::read(d.join(p)).unwrap();
        let before = (read("user.ini"), read("basic/scenes/Sans_nom.json"), read("basic/profiles/Sans_nom/basic.ini"));
        assert!(!prepare(&d, || unreachable!()).unwrap());
        let after = (read("user.ini"), read("basic/scenes/Sans_nom.json"), read("basic/profiles/Sans_nom/basic.ini"));
        assert_eq!(before, after);
        assert!(!wants_wizard(&d));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
