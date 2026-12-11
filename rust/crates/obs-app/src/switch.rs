//! Passer d'OBS à ce programme et inversement, sans rien perdre.
//!
//! Les deux lisent et écrivent les mêmes fichiers (`%APPDATA%\obs-studio`) ;
//! OBS réécrit sa collection et son profil en se fermant. D'où :
//! - « Fermer OBS et continuer ici » : la fenêtre principale d'OBS reçoit
//!   la même demande que sa croix (il enregistre et quitte, en demandant
//!   confirmation s'il diffuse ou enregistre) ;
//! - quand OBS se ferme, tout est relu depuis le disque : collection et
//!   profil courants de `user.ini`, réglages, listes ;
//! - « Ouvrir dans OBS » : la collection est enregistrée, OBS démarre sur la
//!   même collection, le même profil et la même scène (`--collection`,
//!   `--profile`, `--scene`), puis ce programme se ferme ;
//! - ces trois options de démarrage d'OBS sont aussi acceptées ici.

use std::path::PathBuf;

/// Options de démarrage d'OBS (`obs-main.cpp`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartArgs {
    pub collection: Option<String>,
    pub profile: Option<String>,
    pub scene: Option<String>,
}

/// `arg_is(argv[i], "--collection", nullptr)` et suivants : la valeur suit
/// l'option.
pub fn parse_args<S: AsRef<str>>(args: &[S]) -> StartArgs {
    let mut out = StartArgs::default();
    let mut i = 0;
    while i < args.len() {
        let slot = match args[i].as_ref() {
            "--collection" => Some(&mut out.collection),
            "--profile" => Some(&mut out.profile),
            "--scene" => Some(&mut out.scene),
            _ => None,
        };
        if let Some(slot) = slot
            && let Some(v) = args.get(i + 1)
        {
            *slot = Some(v.as_ref().to_owned());
            i += 1;
        }
        i += 1;
    }
    out
}

/// Arguments à donner à OBS pour reprendre au même endroit.
pub fn obs_args(collection: Option<&str>, profile: Option<&str>, scene: Option<&str>) -> Vec<String> {
    let mut v = Vec::new();
    for (k, val) in [("--collection", collection), ("--profile", profile), ("--scene", scene)] {
        if let Some(val) = val.filter(|s| !s.is_empty()) {
            v.push(k.to_owned());
            v.push(val.to_owned());
        }
    }
    v
}

/// `obs64.exe` de l'OBS installé.
pub fn obs_exe() -> Option<PathBuf> {
    let p = crate::encoder_props::installed_obs_bin_dir()?.join("obs64.exe");
    p.is_file().then_some(p)
}

/// Lance OBS ; son dossier de travail doit être `bin\64bit`, comme le fait
/// son raccourci.
pub fn launch_obs(args: &[String]) -> Result<(), String> {
    let exe = obs_exe().ok_or("OBS n'est pas installé sur cet ordinateur.")?;
    let dir = exe.parent().ok_or("dossier d'OBS invalide")?;
    std::process::Command::new(&exe).current_dir(dir).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Identifiants des processus OBS ouverts.
pub fn obs_pids(sys: &mut sysinfo::System) -> Vec<u32> {
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes()
        .iter()
        .filter(|(_, p)| {
            let n = p.name().to_string_lossy().to_ascii_lowercase();
            n == "obs64.exe" || n == "obs32.exe" || n == "obs.exe"
        })
        .map(|(pid, _)| pid.as_u32())
        .collect()
}

/// Demande à OBS de se fermer (comme sa croix). Renvoie le nombre de
/// fenêtres prévenues.
pub fn close_obs(sys: &mut sysinfo::System) -> usize {
    let pids = obs_pids(sys);
    #[cfg(windows)]
    {
        obs_platform::close_windows(&obs_platform::find_main_windows(&pids, "OBS "))
    }
    #[cfg(not(windows))]
    {
        let _ = pids;
        0
    }
}

// ------------------------------------------------------------ programme

use crate::App;
use crate::theme::*;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use std::time::Instant;

impl App {
    /// Bandeau tant qu'OBS est ouvert : ses fichiers sont aussi les nôtres.
    pub(crate) fn obs_banner(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::WARNING).color(WARNING()));
            ui.label(
                RichText::new(
                    "OBS est ouvert : il réécrira la collection et le profil en se fermant. \
                     Fermez-le pour reprendre ici sans rien perdre.",
                )
                .color(PARAGRAPH()),
            );
            match self.closing_obs {
                Some(t) if t.elapsed().as_secs() < 30 => {
                    ui.spinner();
                    ui.label(RichText::new("Fermeture d'OBS…").color(ICON()));
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                }
                _ => {
                    if ui.button(format!("{}  Fermer OBS et continuer ici", icon::ARROW_FAT_LINES_LEFT)).clicked() {
                        self.close_obs_and_continue();
                    }
                }
            }
        });
    }

    /// « Fermer OBS et continuer ici ».
    pub(crate) fn close_obs_and_continue(&mut self) {
        self.closing_obs = Some(Instant::now());
        // Jamais pendant les tests : ce serait l'OBS de l'ordinateur.
        if self.test {
            return;
        }
        let n = close_obs(&mut self.obs_sys);
        log::info!("Asked OBS to close ({n} window(s))");
        if n == 0 {
            self.closing_obs = None;
            self.notify("La fenêtre d'OBS n'a pas été trouvée : fermez-le à la main.");
        }
        // Vérification de sa fermeture au plus vite.
        self.obs_check = None;
    }

    /// OBS fermé : collection et profil courants, réglages et listes relus
    /// depuis le disque (ce qu'OBS vient d'écrire l'emporte).
    pub(crate) fn reload_from_disk(&mut self) {
        self.closing_obs = None;
        let Some(dir) = self.dir.clone() else { return };
        let cur = crate::model::current(&dir);
        self.reload_lists();
        if let Some(folder) = cur.profile_dir.clone() {
            self.profile = crate::model::profile(&dir, &folder);
            self.profile_dir = Some(folder);
        }
        self.settings = None;
        self.load_frontend_hotkeys();
        self.output_channels = self.profile.as_ref().map_or(2, |p| crate::channels_of(&p.channels));
        self.general = crate::settings_general::General::read(Some(&dir));
        self.tray_cfg = crate::tray::TrayCfg::read(Some(&dir));
        self.mv_cfg = crate::multiview::MvCfg::read(Some(&dir));
        self.browser_docks = crate::browser_docks::read(Some(&dir));
        self.sync_browser_layout();
        self.snapping = crate::xform::snapping(Some(&dir));
        // Les changements faits ici pendant qu'OBS tournait ne sont pas
        // réécrits par-dessus son fichier.
        self.doc = None;
        if let Some(p) = crate::pick_collection(&self.collections, &cur) {
            self.open(p);
        }
        self.strips.clear();
        self.rebuild_strips();
        // Le port d'obs-websocket est libre : réglages relus, serveur relancé.
        if self.shot.is_none() {
            self.ws_load();
        }
        log::info!("OBS closed: scene collection and profile reloaded from disk");
        self.notify("OBS est fermé : collection et profil repris ici.");
    }

    /// « Ouvrir dans OBS » : enregistre, lance OBS au même endroit, ferme
    /// ce programme.
    pub(crate) fn switch_to_obs(&mut self, ctx: &egui::Context) {
        if let Some(d) = self.doc.as_mut() {
            d.save_now();
        }
        let collection =
            self.collections.iter().find(|(_, p)| Some(p) == self.collection.as_ref()).map(|(n, _)| n.clone());
        let profile = self
            .profiles
            .iter()
            .find(|e| {
                e.path.file_name().is_some_and(|f| Some(f.to_string_lossy().as_ref()) == self.profile_dir.as_deref())
            })
            .map(|e| e.name.clone());
        let args = obs_args(collection.as_deref(), profile.as_deref(), Some(&self.program));
        if self.test {
            self.obs_launch = Some(args);
            return;
        }
        match launch_obs(&args) {
            Ok(()) => {
                log::info!("Switching to OBS");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => self.notify(format!("OBS n'a pas pu démarrer : {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_d_obs() {
        let a = parse_args(&["obs-rs-studio.exe", "--profile", "Diffusion", "--collection", "Soirée", "--verbose"]);
        assert_eq!(a, StartArgs { collection: Some("Soirée".into()), profile: Some("Diffusion".into()), scene: None });
        assert_eq!(parse_args(&["x", "--scene"]), StartArgs::default());
        assert_eq!(
            obs_args(Some("Soirée"), Some("Diffusion"), Some("Jeu")),
            ["--collection", "Soirée", "--profile", "Diffusion", "--scene", "Jeu"]
        );
        assert_eq!(obs_args(None, Some(""), None), Vec::<String>::new());
        assert_eq!(parse_args(&obs_args(Some("A"), Some("B"), Some("C"))).scene.as_deref(), Some("C"));
    }

    /// OBS ouvert sur cet ordinateur (lancé à la main) : sa fenêtre
    /// principale est trouvée, une seule, sans rien lui envoyer.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn fenetre_d_obs_trouvee() {
        let mut sys = sysinfo::System::new();
        let pids = obs_pids(&mut sys);
        assert!(!pids.is_empty(), "OBS n'est pas ouvert");
        assert_eq!(obs_platform::find_main_windows(&pids, "OBS ").len(), 1);
    }

    /// Vrai OBS (lancé à la main, OBS fermé) : démarré par `launch_obs`,
    /// fermé par la même demande que sa croix, il quitte de lui-même.
    #[test]
    #[ignore]
    fn bascule_reelle() {
        let mut sys = sysinfo::System::new();
        assert!(obs_pids(&mut sys).is_empty(), "OBS est déjà ouvert");
        launch_obs(&[]).unwrap();
        let t = std::time::Instant::now();
        let mut asked = 0;
        while asked == 0 && t.elapsed().as_secs() < 60 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            asked = close_obs(&mut sys);
        }
        assert!(asked > 0, "fenêtre d'OBS introuvable");
        while !obs_pids(&mut sys).is_empty() && t.elapsed().as_secs() < 90 {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        assert!(obs_pids(&mut sys).is_empty(), "OBS ne s'est pas fermé");
    }
}
