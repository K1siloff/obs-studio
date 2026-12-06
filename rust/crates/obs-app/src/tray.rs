//! Icône dans la zone de notification (`OBSBasic_SysTray.cpp`).
//!
//! Réglages d'OBS (`[BasicWindow]` de `user.ini`) : `SysTrayEnabled`
//! (icône affichée), `SysTrayWhenStarted` (programme caché dans la zone de
//! notification dès le démarrage) et `SysTrayMinimizeToTray` (réduire
//! cache la fenêtre au lieu de la laisser dans la barre des tâches). Clic
//! sur l'icône : afficher ou cacher la fenêtre (`IconActivated`) ; menu :
//! Restaurer / Réduire, les sorties (diffusion, enregistrement, tampon de
//! relecture, caméra virtuelle : texte et état suivis comme dans OBS,
//! `sysTrayStream` et suivants), les projecteurs de l'aperçu et
//! du programme (écrans puis « Nouvelle fenêtre », `updateSysTrayProjectorMenu`)
//! et « Quitter OBS ».

use obs_config::{Config, OpenType};
use std::path::Path;

/// Réglages de la zone de notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayCfg {
    pub enabled: bool,
    pub when_started: bool,
    pub minimize_to_tray: bool,
}

impl Default for TrayCfg {
    fn default() -> Self {
        Self { enabled: true, when_started: false, minimize_to_tray: false }
    }
}

impl TrayCfg {
    pub fn read(dir: Option<&Path>) -> Self {
        let Some(c) = dir.and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok()) else {
            return Self::default();
        };
        let b = |k: &str, def: bool| {
            if c.get_string("BasicWindow", k).is_some() { c.get_bool("BasicWindow", k) } else { def }
        };
        Self {
            enabled: b("SysTrayEnabled", true),
            when_started: b("SysTrayWhenStarted", false),
            minimize_to_tray: b("SysTrayMinimizeToTray", false),
        }
    }
}

/// Entrées des sorties : texte et entrée active, dans l'ordre du menu.
pub type OutputItems = [(&'static str, bool); 4];

/// Texte de l'entrée Restaurer / Réduire (`SystemTray`).
pub fn show_hide_label(visible: bool) -> &'static str {
    if visible { "Réduire" } else { "Restaurer" }
}

#[cfg(windows)]
pub use imp::{Tray, take_output_requests, take_projector_requests};

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::projector::ProjKind;
    use eframe::egui;
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    const OBS_PNG: &[u8] = include_bytes!("../../../../frontend/forms/images/obs.png");

    /// Réglages lus par la procédure de la fenêtre (même fil).
    static ENABLED: AtomicBool = AtomicBool::new(true);
    static MINIMIZE: AtomicBool = AtomicBool::new(false);
    /// Projecteurs demandés depuis le menu, ouverts à l'image suivante.
    static REQUESTS: Mutex<Vec<(ProjKind, Option<usize>)>> = Mutex::new(Vec::new());
    /// Entrées de sortie cliquées (0 diffusion, 1 enregistrement, 2 tampon,
    /// 3 caméra virtuelle), traitées à l'image suivante.
    static OUTPUT_REQUESTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    /// `StreamActionTriggered`, `RecordActionTriggered`,
    /// `ReplayBufferActionTriggered`, `VirtualCamActionTriggered`.
    pub fn take_output_requests() -> Vec<usize> {
        OUTPUT_REQUESTS.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default()
    }

    /// Projecteurs demandés depuis la zone de notification.
    pub fn take_projector_requests() -> Vec<(ProjKind, Option<usize>)> {
        REQUESTS.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default()
    }

    /// Sous-menu de projecteur : un écran par entrée, puis « Nouvelle
    /// fenêtre ».
    fn projector_submenu(
        label: &str,
        kind: ProjKind,
        screens: &[crate::projector::Screen],
        ids: &mut Vec<(MenuId, (ProjKind, Option<usize>))>,
    ) -> Option<Submenu> {
        let sub = Submenu::new(label, true);
        for (i, s) in screens.iter().enumerate() {
            let it = MenuItem::new(&s.label, true, None);
            ids.push((it.id().clone(), (kind.clone(), Some(i))));
            sub.append(&it).ok()?;
        }
        sub.append(&PredefinedMenuItem::separator()).ok()?;
        let it = MenuItem::new("Nouvelle fenêtre", true, None);
        ids.push((it.id().clone(), (kind, None)));
        sub.append(&it).ok()?;
        Some(sub)
    }

    thread_local! {
        /// Entrée Restaurer / Réduire, mise à jour quand la fenêtre change.
        static SHOW_HIDE: RefCell<Option<MenuItem>> = const { RefCell::new(None) };
    }

    fn shown(hwnd: isize) -> bool {
        obs_platform::window_visible(hwnd) && !obs_platform::window_minimized(hwnd)
    }

    fn refresh_label(hwnd: isize) {
        let label = show_hide_label(shown(hwnd));
        SHOW_HIDE.with(|m| {
            if let Some(m) = m.borrow().as_ref()
                && m.text() != label
            {
                m.set_text(label);
            }
        });
    }

    /// `changeEvent` : réduite, la fenêtre part dans la zone de
    /// notification si `SysTrayMinimizeToTray` est coché.
    fn on_change(hwnd: isize, c: obs_platform::WindowChange) {
        if c == obs_platform::WindowChange::Minimized
            && ENABLED.load(Ordering::Relaxed)
            && MINIMIZE.load(Ordering::Relaxed)
        {
            obs_platform::show_window(hwnd, false);
        }
        refresh_label(hwnd);
    }

    /// `ToggleShowHide`
    fn toggle(hwnd: isize, ctx: &egui::Context) {
        obs_platform::show_window(hwnd, !shown(hwnd));
        refresh_label(hwnd);
        ctx.request_repaint();
    }

    pub struct Tray {
        icon: TrayIcon,
        outputs: [MenuItem; 4],
        hwnd: isize,
        shown: bool,
        /// `SysTrayWhenStarted` appliqué (une seule fois).
        started: bool,
    }

    impl Tray {
        /// `SystemTrayInit` : icône, info-bulle et menu.
        pub fn create(ctx: &egui::Context, hwnd: isize) -> Option<Self> {
            let img = image::load_from_memory(OBS_PNG).ok()?.into_rgba8();
            let (w, h) = img.dimensions();
            let icon = Icon::from_rgba(img.into_raw(), w, h).ok()?;
            let menu = Menu::new();
            let show_hide = MenuItem::new(show_hide_label(true), true, None);
            let exit = MenuItem::new("Quitter OBS", true, None);
            let outputs = [
                "Commencer le streaming",
                "Démarrer l'enregistrement",
                "Démarrer le tampon de relecture",
                "Démarrer la caméra virtuelle",
            ]
            .map(|t| MenuItem::new(t, true, None));
            let output_ids: Vec<MenuId> = outputs.iter().map(|o| o.id().clone()).collect();
            let screens = crate::projector::screens();
            let mut ids = Vec::new();
            let preview = projector_submenu(
                "Ouvrir le projecteur pour la Prévisualisation",
                ProjKind::Preview,
                &screens,
                &mut ids,
            )?;
            let program =
                projector_submenu("Ouvrir le projecteur pour le Programme", ProjKind::Program, &screens, &mut ids)?;
            menu.append(&show_hide).ok()?;
            menu.append(&PredefinedMenuItem::separator()).ok()?;
            menu.append(&preview).ok()?;
            menu.append(&program).ok()?;
            menu.append(&PredefinedMenuItem::separator()).ok()?;
            for o in &outputs {
                menu.append(o).ok()?;
            }
            menu.append(&PredefinedMenuItem::separator()).ok()?;
            menu.append(&exit).ok()?;
            let icon = TrayIconBuilder::new()
                .with_icon(icon)
                .with_tooltip("OBS Studio")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()
                .ok()?;
            let c = ctx.clone();
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    toggle(hwnd, &c);
                }
            }));
            let c = ctx.clone();
            let (sh, ex) = (show_hide.id().clone(), exit.id().clone());
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
                if e.id == sh {
                    toggle(hwnd, &c);
                } else if let Some(i) = output_ids.iter().position(|id| *id == e.id) {
                    if let Ok(mut r) = OUTPUT_REQUESTS.lock() {
                        r.push(i);
                    }
                    c.request_repaint();
                } else if let Some((_, req)) = ids.iter().find(|(id, _)| *id == e.id) {
                    if let Ok(mut r) = REQUESTS.lock() {
                        r.push(req.clone());
                    }
                    c.request_repaint();
                } else if e.id == ex {
                    // La fenêtre doit être visible pour recevoir la fermeture.
                    obs_platform::show_window(hwnd, true);
                    c.send_viewport_cmd(egui::ViewportCommand::Close);
                    c.request_repaint();
                }
            }));
            SHOW_HIDE.with(|m| *m.borrow_mut() = Some(show_hide));
            obs_platform::watch_window(hwnd, on_change);
            log::info!("System tray icon created");
            Some(Self { icon, outputs, hwnd, shown: true, started: false })
        }

        /// Bulle de la zone de notification (alertes d'obs-websocket).
        pub fn balloon(&self, title: &str, body: &str, warning: bool) -> bool {
            obs_platform::tray_balloon(self.icon.window_handle() as isize, title, body, warning)
        }

        /// À chaque image : réglages appliqués (icône affichée ou non,
        /// démarrage dans la zone de notification).
        pub fn update(&mut self, cfg: &TrayCfg, outputs: &OutputItems) {
            for (item, (text, enabled)) in self.outputs.iter().zip(outputs) {
                if item.text() != *text {
                    item.set_text(*text);
                }
                if item.is_enabled() != *enabled {
                    item.set_enabled(*enabled);
                }
            }
            ENABLED.store(cfg.enabled, Ordering::Relaxed);
            MINIMIZE.store(cfg.minimize_to_tray, Ordering::Relaxed);
            if cfg.enabled != self.shown {
                self.shown = cfg.enabled;
                let _ = self.icon.set_visible(cfg.enabled);
            }
            // eframe montre la fenêtre après sa première image : attendre
            // qu'elle soit affichée pour la cacher.
            if !self.started && obs_platform::window_visible(self.hwnd) {
                self.started = true;
                if cfg.enabled && cfg.when_started {
                    obs_platform::show_window(self.hwnd, false);
                }
                refresh_label(self.hwnd);
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
            MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
            SHOW_HIDE.with(|m| *m.borrow_mut() = None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reglages_d_obs() {
        let d = std::env::temp_dir().join(format!("obs-rs-tray-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(TrayCfg::read(Some(&d)), TrayCfg::default());
        std::fs::write(d.join("user.ini"), "[BasicWindow]\nSysTrayEnabled=false\nSysTrayMinimizeToTray=true\n")
            .unwrap();
        assert_eq!(TrayCfg::read(Some(&d)), TrayCfg { enabled: false, when_started: false, minimize_to_tray: true });
        assert_eq!((show_hide_label(true), show_hide_label(false)), ("Réduire", "Restaurer"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn icone_d_obs_lisible() {
        #[cfg(windows)]
        {
            let img = image::load_from_memory(include_bytes!("../../../../frontend/forms/images/obs.png")).unwrap();
            assert!(img.width() >= 16 && img.width() == img.height());
        }
    }
}
