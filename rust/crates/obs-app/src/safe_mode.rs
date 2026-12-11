//! Mode sans échec (`safe_mode` d'OBS) : scripts et serveur WebSocket
//! désactivés, plugins marqués désactivés, titre « (MODE SANS ECHEC) ».
//!
//! Il s'active par `--safe-mode`, par « Aide > Redémarrer en mode sans
//! échec », ou au lancement qui suit une fermeture anormale
//! (`CrashHandler` : un fichier témoin `run_<UUID>` par lancement, effacé à
//! la fermeture normale ; un témoin d'un autre lancement trouvé au
//! démarrage veut dire que celui-là ne s'est pas fermé proprement). Les
//! témoins sont rangés dans le dossier de ce programme (`.sentinel`), pas
//! dans celui d'OBS, pour que l'un ne prenne pas l'autre pour un plantage.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// `crashSentinelPrefix`
const PREFIX: &str = "run_";

static SAFE: AtomicBool = AtomicBool::new(false);
static SENTINEL: OnceLock<PathBuf> = OnceLock::new();
/// Rapport de plantage à envoyer au démarrage (case cochée).
static SEND_REPORT: AtomicBool = AtomicBool::new(false);

/// `safe_mode`
pub fn enabled() -> bool {
    SAFE.load(Ordering::Relaxed)
}

/// Rapport de plantage demandé dans la question du démarrage (lu une fois).
pub fn take_send_report() -> bool {
    SEND_REPORT.swap(false, Ordering::Relaxed)
}

/// `--safe-mode` et `--only-bundled-plugins` de la ligne de commande.
pub fn parse_args<S: AsRef<str>>(args: &[S]) -> (bool, bool) {
    let has = |a: &str| args.iter().skip(1).any(|x| x.as_ref() == a);
    (has("--safe-mode"), has("--only-bundled-plugins"))
}

/// `CrashHandler::checkCrashState` : crée le témoin de ce lancement ; vrai
/// si un témoin d'un autre lancement est resté (fermeture anormale).
pub fn check_crash_state(dir: &Path, launch: &str) -> (PathBuf, bool) {
    let mine = dir.join(format!("{PREFIX}{launch}"));
    if !dir.exists()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        log::error!("Crash sentinel location '{}' does not exist and unable to create directory:\n{e}.", dir.display());
        return (mine, false);
    }
    let mut unclean = false;
    let mut found = false;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(PREFIX) {
            continue;
        }
        if entry.path() == mine {
            found = true;
            continue;
        }
        unclean = true;
    }
    if !found {
        let _ = std::fs::File::create(&mine);
    }
    (mine, unclean)
}

/// `CrashHandler::applicationShutdownHandler` : tous les témoins effacés.
pub fn remove_sentinels(dir: &Path) {
    if !dir.exists() {
        log::error!("Crash sentinel location '{}' does not exist", dir.display());
        return;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) || !entry.file_name().to_string_lossy().starts_with(PREFIX) {
            continue;
        }
        if let Err(e) = std::fs::remove_file(entry.path()) {
            log::error!("Failed to delete crash sentinel file:\n{e}");
        }
    }
}

/// Démarrage (`OBSApp` puis `checkForUncleanShutdown`) : témoin posé, mode
/// lu sur la ligne de commande, puis la question d'OBS si le lancement
/// précédent ne s'est pas fermé proprement.
pub fn startup(base: Option<&Path>) {
    let args: Vec<String> = std::env::args().collect();
    let (mut safe, only_bundled) = parse_args(&args);
    if let Some(base) = base {
        let dir = base.join(".sentinel");
        let (mine, unclean) = check_crash_state(&dir, &uuid::Uuid::new_v4().to_string());
        let _ = SENTINEL.set(mine);
        if unclean {
            let new_crash = crate::journal::CrashState::default().refresh(base) == Some(true);
            let (use_safe, send) = ask_unclean(new_crash);
            safe = use_safe;
            SEND_REPORT.store(send, Ordering::Relaxed);
        }
    }
    SAFE.store(safe, Ordering::Relaxed);
    if safe {
        log::warn!("Safe Mode enabled.");
    } else if only_bundled {
        log::warn!("Third-party plugins disabled.");
    }
}

/// `handleUncleanShutdown` : mode sans échec ou normal ; avec un rapport de
/// plantage pas encore envoyé, l'envoi est proposé (avis de
/// confidentialité).
fn ask_unclean(new_crash: bool) -> (bool, bool) {
    log::warn!("Crash or unclean shutdown detected");
    const SAFE_BTN: &str = "Démarrer en mode sans échec";
    const NORMAL_BTN: &str = "Démarrer en mode normal";
    let r = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(crate::langue::tr("Détection d'un crash d'OBS Studio"))
        .set_description(
            "OBS Studio ne s'est pas arrêté correctement. \n\nExécuter en mode sans échec (plugins tiers, scripts et WebSockets désactivés)?",
        )
        .set_buttons(rfd::MessageButtons::OkCancelCustom(SAFE_BTN.into(), NORMAL_BTN.into()))
        .show();
    let safe = matches!(&r, rfd::MessageDialogResult::Custom(s) if s == SAFE_BTN) || r == rfd::MessageDialogResult::Ok;
    if safe {
        log::info!("[Safe Mode] Safe mode launch selected, loading third-party plugins is disabled");
    } else {
        log::warn!("[Safe Mode] Normal launch selected, loading third-party plugins is enabled");
    }
    let send = new_crash
        && rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Info)
            .set_title(crate::langue::tr("Détection d'un crash d'OBS Studio"))
            .set_description(
                "Vous pouvez également téléverser automatiquement le rapport de crash le plus récent vers OBSProject.\n\nVeuillez lire la Politique de Confidentialité (https://obsproject.com/privacy-policy) et porter une attention particulière aux sections concernant le téléversement avant de téléverser des fichiers.\n\nJ'ai lu la politique de confidentialité et j'accepte le téléversement.",
            )
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
    if send {
        log::info!("User selected to send crash report");
    }
    (safe, send)
}

/// Fermeture normale : les témoins sont effacés.
pub fn clean_shutdown() {
    if let Some(dir) = SENTINEL.get().and_then(|p| p.parent()) {
        remove_sentinels(dir);
    }
}

/// Arguments du nouveau lancement (`restart` / `restart_safe`) : ceux de
/// ce lancement, avec ou sans `--safe-mode`.
pub fn restart_args<S: AsRef<str>>(args: &[S], safe: bool) -> Vec<String> {
    let mut v: Vec<String> = args.iter().skip(1).map(|a| a.as_ref().to_owned()).collect();
    if safe {
        v.push("--safe-mode".into());
    } else {
        v.retain(|a| a != "--safe-mode");
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temoins_de_lancement() {
        let dir = std::env::temp_dir().join(format!("obs-rs-sentinel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Premier lancement : rien d'anormal, son témoin est posé.
        let (a, unclean) = check_crash_state(&dir, "a");
        assert!(!unclean && a.exists());
        // Le lancement « a » n'a pas effacé son témoin : « b » le voit.
        let (b, unclean) = check_crash_state(&dir, "b");
        assert!(unclean && b.exists());
        // Fermeture normale : tous les témoins partent.
        std::fs::write(dir.join("autre.txt"), "").unwrap();
        remove_sentinels(&dir);
        assert!(!a.exists() && !b.exists() && dir.join("autre.txt").exists());
        let (_, unclean) = check_crash_state(&dir, "c");
        assert!(!unclean);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arguments() {
        assert_eq!(parse_args(&["obs", "--safe-mode"]), (true, false));
        assert_eq!(parse_args(&["obs", "--only-bundled-plugins"]), (false, true));
        assert_eq!(parse_args(&["--safe-mode"]), (false, false));
        assert_eq!(restart_args(&["obs", "--profile", "P"], true), ["--profile", "P", "--safe-mode"]);
        assert_eq!(restart_args(&["obs", "--safe-mode", "--multi"], false), ["--multi"]);
    }
}
