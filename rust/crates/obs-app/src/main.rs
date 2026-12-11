//! `obs-rs-studio` : la fenêtre du moteur Rust d'OBS.
//!
//! Elle ouvre tes fichiers d'OBS (collections de scènes, profil) avec le
//! moteur Rust, affiche les scènes, leurs sources, leurs groupes et leurs
//! filtres, place les éléments dans l'aperçu avec la transformation d'OBS,
//! et mesure les entrées et sorties audio avec le fader et le vumètre
//! portés au bit près. Rien n'est enregistré dans les fichiers d'OBS.
//!
//! Disposition : une barre latérale repliable (éditeur, mode studio,
//! statistiques, réglages), un grand aperçu, puis trois blocs (scènes,
//! sources, mixeur) et un pied de page avec les mesures et les commandes de
//! sortie.
//!
//! Variables : `OBS_RS_CONFIG` (autre dossier de configuration) ;
//! `OBS_RS_SCREENSHOT` (capture PNG puis fermeture), avec `OBS_RS_SELECT`
//! (numéro de la source à choisir), `OBS_RS_PAGE` (`stats`, `reglages`),
//! `OBS_RS_STUDIO`, `OBS_RS_NAV` (`ouverte`), `OBS_RS_MIXER` (`vertical`),
//! `OBS_RS_TRANSFORM` (fenêtre Transformer ouverte), `OBS_RS_PROPS`
//! (propriétés de la source choisie ouvertes).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod a11y;
mod account;
mod accueil;
mod alerts_ui;
mod async_video;
mod audio;
mod autoconfig;
mod autoconfig_calc;
mod bot;
mod bpm;
mod browser_docks;
mod browser_source;
mod caption_sei;
mod captions;
mod chat;
mod chat_actions;
mod chat_pages;
mod collab;
mod composite_blur;
mod context_bar;
mod dashboard;
mod doc;
mod docks;
mod downstream_keyer;
mod dshow_source;
mod edit;
mod editor;
mod encoder_props;
mod encoders;
mod fenetre;
mod filters_dialog;
mod filters_ui;
mod first_run;
mod freeze_filter;
mod golive;
mod help;
mod highlights;
mod importers;
mod interaction;
mod item_color;
mod item_render;
mod item_transition;
mod journal;
mod langue;
mod layout;
mod list_motion;
mod manage;
mod media;
mod media_ui;
mod missing;
mod mixbus;
mod model;
mod monitor;
mod motion;
mod move_filter;
mod move_filter_app;
mod move_transition;
mod multistream;
mod multitrack;
mod multiview;
mod music;
mod output_timer;
mod outputs;
mod overlay;
mod overlay_themes;
mod overlay_widgets;
mod pages;
mod plugin_manager;
mod preview;
mod preview_guides;
mod preview_zoom;
mod projector;
mod props;
mod props_filters;
mod props_transitions;
mod rec_names;
mod recording_ui;
mod remux;
mod replay;
mod replay_ui;
mod safe_mode;
mod scene_hotkeys;
mod scene_mix;
mod scene_switcher;
mod scene_transition;
mod screenshot;
mod scripting;
mod scripting_lua;
mod scripting_python;
mod scripting_sources;
mod scripts_ui;
mod selective;
mod services;
mod settings;
mod settings_advanced;
mod settings_appearance;
mod settings_audio;
mod settings_general;
mod settings_hotkeys;
mod settings_output;
mod settings_stream;
mod shader_convert;
mod shader_filter;
mod site_live;
mod slideshow;
mod source_clone;
mod source_record;
mod source_select;
mod stinger;
mod stream_checks;
mod stream_tracks;
mod streaming;
mod streaming_ui;
mod stroke_glow;
mod studio_options;
mod subtitles;
mod switch;
mod theme;
mod themes;
mod transition_table;
mod transitions_dock;
mod tray;
#[cfg(test)]
mod ui_tests;
mod updates;
mod vcam;
mod vcam_ui;
mod vertical;
mod video;
mod view;
mod vlc_source;
mod vst_filter;
mod widgets;
mod ws_dialog;
mod ws_requests;
mod ws_server;
mod xform;
mod youtube;
mod youtube_ui;

use audio::{DECAY_FAST, Strip};
use eframe::egui::{self, Align, Align2, FontId, Layout, Margin, Rect, RichText, Sense, Stroke};
use egui_phosphor::regular as icon;
use model::{Loaded, Profile};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use theme::*;
use widgets::nav_item;

/// Collection de départ, comme OBS : celle nommée dans `user.ini`, sinon
/// son fichier (avec ou sans `.json`), sinon la première.
fn pick_collection(collections: &[(String, PathBuf)], current: &model::Current) -> Option<PathBuf> {
    let by_file = |f: &str| {
        collections.iter().find(|(_, p)| {
            p.file_name().is_some_and(|n| n.to_string_lossy() == f)
                || p.file_stem().is_some_and(|n| n.to_string_lossy() == f)
        })
    };
    current
        .collection_name
        .as_deref()
        .and_then(|n| collections.iter().find(|(c, _)| c == n))
        .or_else(|| current.collection_file.as_deref().and_then(by_file))
        .or(collections.first())
        .map(|(_, p)| p.clone())
}

fn main() -> eframe::Result {
    // Journal de ce lancement et rapports de plantage (`create_log_file`,
    // `main_crash_handler`).
    if let Some(base) = journal::data_dir()
        && journal::init(base).is_some()
    {
        journal::install_crash_handlers();
    }
    langue::startup();
    // Mode sans échec : ligne de commande, ou question après une fermeture
    // anormale (`checkForUncleanShutdown`).
    safe_mode::startup(journal::data_dir().as_deref());
    updates::cleanup_old();
    // Ordinateur où OBS n'a jamais tourné : profil et collection de départ.
    first_run::startup();
    // Paramètres > Avancé > Rendu (`[Video] Renderer` de global.ini) :
    // « OpenGL » dessine l'interface en OpenGL, « Direct3D 11 » garde le
    // rendu wgpu par défaut (Direct3D 12 sous Windows).
    let opengl = model::config_dir()
        .and_then(|d| obs_config::Config::open(d.join("global.ini"), obs_config::OpenType::Existing).ok())
        .is_some_and(|c| c.get_string("Video", "Renderer") == Some("OpenGL"));
    let options = eframe::NativeOptions {
        viewport: fenetre::builder(langue::tr(if safe_mode::enabled() {
            "OBS Studio — moteur Rust (MODE SANS ECHEC)"
        } else {
            "OBS Studio — moteur Rust"
        }))
        .with_inner_size([1500.0, 920.0])
        .with_min_inner_size([1100.0, 700.0]),
        renderer: if opengl { eframe::Renderer::Glow } else { eframe::Renderer::Wgpu },
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    eframe::run_native("obs-rs-studio", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Périphérique wgpu de la fenêtre : celui d'egui, avec les fonctions que
/// le moteur vidéo demande (`Engine::wanted_features`).
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    let mut o = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut o.wgpu_setup {
        let base = c.device_descriptor.clone();
        c.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut d = base(adapter);
            d.required_features |= obs_video::Engine::wanted_features(adapter);
            d
        });
    }
    o
}

struct Shot {
    path: PathBuf,
    select: Option<usize>,
    requested: bool,
    /// Attente avant la capture (`OBS_RS_SHOT_DELAY`, en ms ; 4500 par défaut).
    delay: Duration,
    /// Captures encore attendues (fenêtre principale et blocs détachés).
    pending: Arc<AtomicUsize>,
}

/// Espace d'un disque : libre, total, point de montage.
struct DiskSpace {
    free: u64,
    total: u64,
    mount: String,
}

/// Mesures réelles : processeur et mémoire du programme, images par
/// seconde et temps de construction de l'interface, place sur le disque
/// d'enregistrement.
struct Metrics {
    system: sysinfo::System,
    pid: Option<sysinfo::Pid>,
    cpu: Option<f32>,
    memory: Option<u64>,
    disk: Option<DiskSpace>,
    last: Instant,
    last_disk: Option<Instant>,
    /// Passes de l'interface depuis la dernière mesure. Chaque fenêtre
    /// ouverte (bloc détaché, filtres) en ajoute : elle se dessine pendant
    /// la passe de la fenêtre principale.
    frames: u32,
    fps: f32,
    /// Temps moyen de construction d'une image de l'interface (ms).
    ui_ms: f32,
    ui_sum: f32,
}

impl Metrics {
    fn new() -> Self {
        // Le calcul par processus a besoin de la liste des cœurs.
        let mut system = sysinfo::System::new();
        system.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
        Self {
            system,
            pid: sysinfo::get_current_pid().ok(),
            cpu: None,
            memory: None,
            disk: None,
            last: Instant::now(),
            last_disk: None,
            frames: 0,
            fps: 0.0,
            ui_ms: 0.0,
            ui_sum: 0.0,
        }
    }

    fn frame(&mut self, ui_ms: f32, rec_path: Option<&Path>) {
        self.frames += 1;
        self.ui_sum += ui_ms;
        let dt = self.last.elapsed().as_secs_f32();
        if dt >= 1.0 {
            self.fps = self.frames as f32 / dt;
            self.ui_ms = self.ui_sum / self.frames.max(1) as f32;
            self.frames = 0;
            self.ui_sum = 0.0;
            self.last = Instant::now();
            if let Some(pid) = self.pid {
                self.system.refresh_processes_specifics(
                    sysinfo::ProcessesToUpdate::Some(&[pid]),
                    false,
                    sysinfo::ProcessRefreshKind::nothing().with_cpu().with_memory(),
                );
                let cores = self.system.cpus().len().max(1) as f32;
                let p = self.system.process(pid);
                self.cpu = p.map(|p| p.cpu_usage() / cores);
                self.memory = p.map(|p| p.memory());
            }
        }
        // Le disque change lentement : toutes les cinq secondes.
        if self.last_disk.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.last_disk = Some(Instant::now());
            self.disk = rec_path.and_then(disk_of);
        }
    }
}

/// Le disque qui contient `path` (point de montage le plus long).
fn disk_of(path: &Path) -> Option<DiskSpace> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let path = path.to_string_lossy().to_lowercase().replace('/', "\\");
    disks
        .list()
        .iter()
        .filter(|d| {
            let m = d.mount_point().to_string_lossy().to_lowercase();
            !m.is_empty() && path.starts_with(&m)
        })
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| DiskSpace {
            free: d.available_space(),
            total: d.total_space(),
            mount: d.mount_point().to_string_lossy().into_owned(),
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Editor,
    Stats,
    Settings,
    /// Compte du site (liaison des chaînes).
    Account,
    /// Tableau de bord du direct.
    Dashboard,
    /// Moments forts (clips du tampon de relecture).
    Highlights,
}

struct App {
    dir: Option<PathBuf>,
    collections: Vec<(String, PathBuf)>,
    /// Profils de `basic/profiles` (nom de `basic.ini`, dossier).
    profiles: Vec<manage::Entry>,
    /// Fenêtre des menus Profil et Collection de scènes.
    manage: Option<manage::Dialog>,
    manage_at: Instant,
    collection: Option<PathBuf>,
    profile: Option<Profile>,
    profile_dir: Option<String>,
    /// Page Paramètres chargée depuis le profil (valeurs en cours d'édition).
    settings: Option<settings::SettingsState>,
    loaded: Result<Loaded, String>,
    load_time: Duration,
    /// Scène affichée (l'aperçu en mode studio).
    scene: String,
    /// Scène au programme.
    program: String,
    studio: bool,
    page: Page,
    nav_open: bool,
    selected: Option<String>,
    /// Groupes repliés ou dépliés à la main (identifiant de l'élément).
    group_toggled: HashSet<(String, i64)>,
    mixer_vertical: bool,
    strips: Vec<Strip>,
    /// Génération du son actif des périphériques de capture vue par le
    /// mixeur.
    dshow_audio: u64,
    /// `audio::game_audio_generation` vue à la dernière image.
    game_audio: u64,
    /// Scène et transitions vues par les pages à l'image précédente.
    browser_seen: Option<browser_source::Seen>,
    /// Fenêtre « Intéragir avec '…' ».
    interaction: Option<interaction::Interaction>,
    textures: preview::Textures,
    output_channels: usize,
    last_frame: Instant,
    started: Instant,
    metrics: Metrics,
    shot: Option<Shot>,
    layout: layout::Layout,
    /// Fenêtres « Filtres » ouvertes, une par source.
    filter_dialogs: Vec<filters_dialog::Dialog>,
    /// Filtre copié (clic droit d'une fenêtre Filtres > Copier).
    copied_filter: Option<String>,
    /// Fenêtre « Propriétés audio avancées » ouverte.
    advanced_open: bool,
    /// Fenêtre déjà ouverte à ramener devant.
    focus_request: Option<egui::ViewportId>,
    /// Fenêtre Filtres à ouvrir pour la source de ce nom (`OBS_RS_FILTERS`).
    open_filters_for: Option<String>,
    /// Multi-chat et activité.
    chat: chat::Chat,
    /// Compte du site (liaison des chaînes).
    account: account::Account,
    /// Fenêtre « Passer en direct » ouverte.
    golive: Option<golive::GoLive>,
    youtube: youtube::Youtube,
    /// Propriétaire des filtres VST de cette application.
    vst_owner: u64,
    /// Collection en cours de modification (`None` si illisible).
    doc: Option<doc::Doc>,
    renaming: Option<edit::Rename>,
    /// Ligne en train d'être glissée dans une liste.
    drag: Option<edit::Drag>,
    /// Scène à renommer dès qu'elle s'affiche (juste créée).
    start_rename_scene: Option<String>,
    confirm: Option<edit::Confirm>,
    /// Fenêtre « Couleur personnalisée » d'un élément.
    color_dialog: Option<item_color::ColorDialog>,
    /// Transition d'affichage ou de masquage copiée.
    copied_transition: Option<obs_scene::ItemTransition>,
    /// Propriétés d'une transition d'élément : fenêtre ouverte, et
    /// ouverture demandée (scène, élément, affichage).
    trans_props: Option<item_transition::TransProps>,
    open_trans_props: Option<(String, i64, bool)>,
    /// Dock des transitions : question en cours et fenêtre Propriétés.
    tr_ask: Option<transitions_dock::TrAsk>,
    /// Mode studio (`OBSBasic` : `prevFTBSource`, `lastProgramScene`,
    /// `swapScene`, barre en T, options, transitions rapides).
    ftb: Option<String>,
    last_program: String,
    swap_scene: Option<String>,
    tbar: i32,
    tbar_active: bool,
    dup_mode: bool,
    swap_mode: bool,
    edit_props_mode: bool,
    quick: Vec<studio_options::QuickDef>,
    tr_props: Option<transitions_dock::SceneTransProps>,
    /// Ouverture de la confirmation, pour son fondu.
    confirm_at: Instant,
    /// Page affichée à l'image précédente, et moment du changement (fondu).
    shown_page: Page,
    page_at: Instant,
    /// Fenêtre « Paramètres » ouverte, et sa question avant de fermer.
    settings_open: bool,
    settings_ask: bool,
    /// Message bref de la barre d'état.
    notice: Option<(String, Instant)>,
    /// OBS est ouvert (vérifié toutes les trois secondes).
    obs_open: bool,
    /// « Fermer OBS et continuer ici » demandé (attente de sa fermeture).
    closing_obs: Option<Instant>,
    /// Arguments du dernier « Ouvrir dans OBS » (tests : OBS n'est pas lancé).
    obs_launch: Option<Vec<String>>,
    /// Docks Internet personnalisés (`ExtraBrowserDocks`).
    browser_docks: Vec<browser_docks::BrowserDock>,
    browser_dialog: Option<browser_docks::Dialog>,
    /// Commutateur de scène automatique (Outils).
    switcher: scene_switcher::Switcher,
    /// Outils > Minuteur de sortie.
    output_timer: output_timer::OutputTimer,
    /// Outils > Table des transitions (Transition Table d'Exeldro).
    ttable: transition_table::TransitionTable,
    /// Downstream Keyer : keyers, canaux, vue montrée dans son dock, scènes
    /// des canaux du canevas principal (mixeur).
    dsk: downstream_keyer::Dsk,
    dsk_view: usize,
    dsk_strips: Vec<String>,
    switcher_dialog: Option<scene_switcher::Dialog>,
    /// Outils > Sous-titres (expérimental).
    captions: captions::Captions,
    captions_dialog: Option<captions::Dialog>,
    /// Outils > Scripts : scripts chargés, fenêtre, journal.
    scripts: scripting::Scripts,
    scripts_dialog: Option<scripts_ui::Dialog>,
    scripts_log_open: bool,
    /// Dernier dossier du sélecteur de scripts.
    scripts_last_dir: Option<String>,
    captions_error: Option<String>,
    #[cfg(windows)]
    browser_views: browser_docks::Views,
    /// Fenêtre principale (HWND), parente des pages des docks Internet.
    #[allow(dead_code)]
    main_hwnd: isize,
    /// Projecteurs ouverts (fenêtres à part).
    projectors: Vec<projector::Projector>,
    next_projector: u64,
    /// Projecteurs tels que rangés dans la collection (`saved_projectors`).
    projector_sig: String,
    /// Serveur WebSocket (obs-websocket 5) et ses réglages.
    ws: Option<ws_server::Server>,
    ws_cfg: ws_server::Config,
    /// État de l'image précédente, pour les événements.
    ws_prev: Option<ws_requests::WsState>,
    /// Événements des sorties en attente (`OnEvent` → obs-websocket).
    ws_out: Vec<(u64, &'static str, serde_json::Value)>,
    /// Suivi des sorties pour leurs événements : diffusion en direct, en
    /// reconnexion ; fichiers d'enregistrement déjà annoncés.
    ws_track: ws_requests::OutputTrack,
    /// Images rendues depuis le démarrage (`GetStats`).
    ws_frames: u64,
    /// Dernier envoi d'`InputVolumeMeters` (toutes les 50 ms).
    ws_meter_at: Option<Instant>,
    /// UUID de Fondu et Coupure pour cette session.
    ws_builtin_uuids: Option<[String; 2]>,
    ws_dialog: Option<ws_dialog::Dialog>,
    /// Moteur vidéo (rendu des scènes sur le GPU).
    video: Option<video::Video>,
    /// Réglages de la vue multiple.
    mv_cfg: multiview::MvCfg,
    obs_check: Option<Instant>,
    obs_sys: sysinfo::System,
    /// Tests d'interface : pas de copie de sauvegarde dans `%APPDATA%`.
    test: bool,
    /// Mode sans échec (`safe_mode`) : ni scripts ni serveur WebSocket.
    safe_mode: bool,
    /// `_serverOffBySafeMode` d'obs-websocket : levé par « OK » ou
    /// « Appliquer » dans ses paramètres.
    ws_off_safe: bool,
    /// Question « Redémarrage » d'Aide > Redémarrer… ouverte.
    restart_ask: bool,
    /// Relance à la fermeture (`restart` / `restart_safe`) : avec ou sans
    /// `--safe-mode`.
    relaunch: Option<bool>,
    /// Raccourcis clavier (`obs->hotkeys`) et fil qui lit le clavier.
    hotkeys: std::sync::Arc<obs_hotkey::Hotkeys>,
    hotkey_thread: Option<obs_hotkey::HotkeyThread>,
    /// `HotkeyFocusType` de user.ini et dernier état donné au fil des
    /// raccourcis (`ResetHotkeyState`).
    hotkey_focus: String,
    hotkeys_on: Option<bool>,
    /// `DisableAudioDucking` appliqué au démarrage, rétabli à la fermeture.
    ducking_off: bool,
    /// Contrôle audio (état partagé et raccourcis) de chaque source audio
    /// de la collection.
    audio_ctl: Vec<audio::AudioCtl>,
    /// Raccourcis de chaque scène et groupe, et ce qu'ils demandent.
    scene_hk: Vec<scene_hotkeys::SceneHotkeys>,
    /// Filtres de Move de la collection et ce qui les attend.
    move_filters: move_filter::MoveFilters,
    move_pending: move_filter_app::Pending,
    /// Filtres « Freeze » : état entre deux images, raccourcis pressés.
    freezes: freeze_filter::Freezes,
    /// Filtres « Source Record ».
    records: source_record::Records,
    /// Raccourcis propres aux sources (diaporamas).
    source_hk: Vec<scene_hotkeys::SourceHotkeys>,
    hk_queue: scene_hotkeys::Queue,
    /// Raccourcis déclenchés, joués par le fil de l'interface
    /// (`OBSBasic::HotkeyTriggered`, `ProcessHotkey`).
    hk_routed: std::sync::Arc<std::sync::Mutex<Vec<(obs_hotkey::HotkeyId, bool)>>>,
    /// Capture d'écran en cours d'écriture, et la dernière enregistrée
    /// (`lastScreenshot`).
    shot_job: Option<screenshot::ShotJob>,
    last_screenshot: Option<String>,
    /// Points de départ des statistiques (« Réinitialiser »).
    stats_base: crate::pages::StatsBase,
    /// Raccourcis de l'interface, lus dans le profil.
    frontend_hk: Option<scene_hotkeys::FrontendHotkeys>,
    /// Fondus du mixeur lié à la scène, et scène au programme qu'ils suivent.
    fades: Vec<scene_mix::Fade>,
    mix_program: String,
    /// Aperçu : ce que la souris tient (déplacer, étirer, rogner, tourner).
    pdrag: Option<xform::PreviewDrag>,
    /// Guides de magnétisme à dessiner, dans le canevas principal.
    guides: Vec<obs_scene::ops::Guide>,
    /// Tailles connues des sources (relevées au dessin de l'aperçu).
    sizes: std::collections::HashMap<String, (u32, u32)>,
    /// Magnétisme de l'aperçu (`user.ini`).
    snapping: obs_scene::ops::Snapping,
    /// Page Général (user.ini) : mode studio, fenêtres masquées aux captures.
    general: settings_general::General,
    /// Apparence appliquée (`[Appearance]` de user.ini).
    appearance: themes::Appearance,
    /// Menu « Afficher » (user.ini).
    view: view::ViewOptions,
    egui_ctx: egui::Context,
    /// Dernier masquage des fenêtres aux captures (les fenêtres ouvertes
    /// ensuite sont masquées au passage suivant).
    capture_hidden: Option<Instant>,
    /// Transformation copiée (Ctrl+Maj+C).
    copied_transform: Option<obs_scene::ops::CopiedTransform>,
    /// Fenêtre « Modification de la transformation » ouverte.
    transform_open: bool,
    /// Canevas principal vers l'écran, pour l'aperçu de la dernière image.
    last_screen: Option<obs_scene::Affine2>,
    /// Mise à l'échelle et zoom de l'aperçu.
    zoom: preview_zoom::PreviewZoom,
    /// Texte de la barre d'état qui change en fondu.
    status_fade: motion::Crossfade<(egui::Color32, String, String)>,
    /// Réglages propres au logiciel (réduire les animations).
    interface: a11y::Interface,
    /// Motif de débordement d'OBS, chargé au premier besoin.
    overflow_tex: Option<eframe::egui::TextureHandle>,
    /// Sources copiées (Ctrl+C).
    clipboard: Vec<doc::Copied>,
    /// Source dont les filtres ont été copiés.
    copied_filters: Option<String>,
    /// Fenêtre « Propriétés » ouverte.
    props_win: Option<props::PropsWindow>,
    /// Ouvrir les propriétés de la source choisie (captures).
    props_auto: bool,
    /// Fenêtre « À propos » ouverte (onglet affiché).
    about: Option<help::AboutTab>,
    /// Fenêtre « Voir les logs » ouverte.
    log_view: Option<help::LogView>,
    /// Envoi d'un journal ou du dernier rapport de plantage.
    log_upload: Option<help::UploadDialog>,
    /// Journaux et rapports de ce lancement (aucun pendant les tests).
    journal: Option<journal::Journal>,
    /// Mises à jour (menu Aide, vérification au démarrage).
    updater: updates::Updater,
    /// Réglages et icône de la zone de notification.
    tray_cfg: tray::TrayCfg,
    #[cfg(windows)]
    tray: Option<tray::Tray>,
    /// Fenêtre « Convertir des enregistrements ».
    remux: Option<remux::RemuxDialog>,
    /// Outils > Gestionnaire de plugins ouvert.
    plugins: Option<plugin_manager::PluginWindow>,
    /// Emplacements des plugins (ceux de l'ordinateur si `None` ; un dossier
    /// de test dans les tests).
    plugin_locations: Option<plugin_manager::Locations>,
    /// OBS à relancer dès qu'il sera fermé (plugins changés).
    restart_obs: bool,
    /// « Ajouter une Source » ouvert.
    add_source: Option<source_select::SourceSelect>,
    /// Outils > Assistant de configuration automatique.
    autoconfig: Option<autoconfig::Wizard>,
    site_feed: site_live::SiteFeed,
    /// Parcours de première ouverture, puis visite du logiciel.
    accueil: Option<accueil::Accueil>,
    tour: Option<usize>,
    /// Place de chaque bloc dans la fenêtre principale, à cette image.
    dock_rects: std::collections::HashMap<layout::Dock, egui::Rect>,
    /// Durées de ses essais : encodage, début ignoré et mesure de la bande
    /// passante (5 s, 2,5 s, 10 s comme OBS ; raccourcies par les tests).
    autoconfig_durations: (Duration, Duration, Duration),
    /// Vignettes des sources (`ThumbnailManager`).
    thumbs: source_select::Thumbs,
    /// Fenêtre « Fichiers manquants » ouverte.
    missing: Option<missing::Dialog>,
    /// Barre d'outils Sources : propriétés de la source choisie, boîte ouverte.
    ctx_cache: Option<context_bar::Cache>,
    ctx_dialog: Option<context_bar::Dialog>,
    /// Enregistrement en cours et ses boîtes.
    rec_ui: recording_ui::RecUi,
    stream_ui: streaming_ui::StreamUi,
    /// Sorties du canevas vertical.
    vertical: vertical::VerticalUi,
    /// Boîte d'alertes et son serveur local d'overlays.
    alerts_ui: alerts_ui::AlertsUi,
    /// Bot de chat et lecteur des musiques demandées.
    bot: bot::Bot,
    music: music::Player,
    /// Moments forts.
    highlights: highlights::Highlights,
    /// Invités à distance (Collab Cam).
    collab: collab::CollabUi,
    replay_ui: replay_ui::ReplayUi,
    vcam_ui: vcam_ui::VcamUi,
    media_ctl: media_ui::MediaCtl,
    monitor: monitor::Monitor,
}

fn channels_of(setup: &str) -> usize {
    match setup {
        "Mono" => 1,
        "2.1" => 3,
        "4.0" => 4,
        "4.1" => 5,
        "5.1" => 6,
        "7.1" => 8,
        _ => 2,
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        #[allow(unused_mut)]
        let mut app = Self::build(&cc.egui_ctx, model::config_dir(), false);
        // `SystemTray(true)` : icône créée au démarrage (pas en capture).
        #[cfg(windows)]
        if app.shot.is_none() {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = cc.window_handle()
                && let RawWindowHandle::Win32(w) = h.as_raw()
            {
                app.main_hwnd = w.hwnd.get();
                fenetre::set_main(w.hwnd.get());
                app.tray = tray::Tray::create(&cc.egui_ctx, w.hwnd.get());
            }
        }
        app.video = video::Video::new(cc.wgpu_render_state.clone());
        if app.video.is_none() {
            log::warn!("Video engine unavailable: no GPU device");
        }
        // obs-websocket : réglages partagés avec OBS, serveur s'il est activé.
        if app.shot.is_none() {
            app.ws_load();
            // Overlays (boîte d'alertes) servis en local.
            app.alerts_ui = alerts_ui::AlertsUi::new(true);
            app.highlights = highlights::Highlights::new(true);
            app.collab = collab::CollabUi::new(true);
            // Première ouverture : le parcours d'accueil.
            if app.can_manage()
                && let Some(d) = app.dir.clone()
            {
                // OBS ne montre pas non plus son propre assistant.
                first_run::wants_wizard(&d);
            }
            if accueil::wanted() {
                app.open_accueil(accueil::resume());
            }
        }
        app
    }

    /// `test` : dossier de configuration de test, rien n'est lu ni écrit
    /// dans `%APPDATA%\obs-rs-studio` (disposition, chat, sauvegardes).
    fn build(egui_ctx: &egui::Context, dir: Option<PathBuf>, test: bool) -> Self {
        setup_fonts(egui_ctx);
        // Thème, taille de police et densité enregistrés (`InitTheme`).
        let found = themes::find(dir.as_ref().map(|d| d.join("themes")).as_deref());
        let appearance =
            dir.as_ref().map(|d| themes::Appearance::read(&found, &d.join("user.ini"))).unwrap_or_default();
        if themes::activate(egui_ctx, &found, &appearance).is_none() {
            setup_style(egui_ctx);
        }
        let (collections, current, profile) = match &dir {
            Some(d) => {
                let mut cur = model::current(d);
                // `--collection` et `--profile`, comme OBS.
                if !test {
                    let a = switch::parse_args(&std::env::args().collect::<Vec<_>>());
                    if let Some(c) = a.collection {
                        cur.collection_name = Some(c);
                        cur.collection_file = None;
                    }
                    if let Some(p) = a.profile
                        && let Some(e) = manage::scan_profiles(d).into_iter().find(|e| e.name == p)
                    {
                        cur.profile_dir = e.path.file_name().map(|f| f.to_string_lossy().into_owned());
                    }
                }
                let profile = cur.profile_dir.as_deref().and_then(|p| model::profile(d, p));
                let list: Vec<(String, PathBuf)> =
                    manage::scan_collections(d).into_iter().map(|e| (e.name, e.path)).collect();
                (list, cur, profile)
            }
            None => {
                (Vec::new(), model::Current { collection_name: None, collection_file: None, profile_dir: None }, None)
            }
        };
        // Comme OBS : la collection nommée dans `user.ini`, sinon son
        // fichier (avec ou sans `.json`), sinon la première.
        let collection = pick_collection(&collections, &current);
        let profiles = dir.as_deref().map(manage::scan_profiles).unwrap_or_default();
        let output_channels = profile.as_ref().map_or(2, |p| channels_of(&p.channels));
        audio::set_output_rate(profile.as_ref().map_or(48000, |p| p.sample_rate));
        let env = |k: &str| std::env::var(k).ok();
        let shot = std::env::var_os("OBS_RS_SCREENSHOT").map(|p| Shot {
            path: PathBuf::from(p),
            select: env("OBS_RS_SELECT").and_then(|v| v.parse().ok()),
            requested: false,
            delay: Duration::from_millis(env("OBS_RS_SHOT_DELAY").and_then(|v| v.parse().ok()).unwrap_or(4500)),
            pending: Arc::new(AtomicUsize::new(0)),
        });
        let page = match env("OBS_RS_PAGE").as_deref() {
            Some("stats") => Page::Stats,
            Some("tableau") => Page::Dashboard,
            Some("reglages") => Page::Settings,
            _ => Page::Editor,
        };
        // Disposition : celle de la dernière fois, ou celle demandée pour une
        // capture de vérification (`OBS_RS_LAYOUT` : streamlabs, mixeur, ou
        // enregistree pour capturer la disposition gardée sans la modifier).
        let preset = match env("OBS_RS_LAYOUT").as_deref() {
            Some("streamlabs") => layout::Preset::Streamlabs,
            Some("mixeur") => layout::Preset::BigMixer,
            // Par défaut, la disposition d'OBS.
            _ => layout::Preset::Classic,
        };
        let ephemeral = shot.is_some() || test;
        let keep_saved = env("OBS_RS_LAYOUT").as_deref() == Some("enregistree");
        let file = if ephemeral && !keep_saved { None } else { layout::load() };
        let (mut layout, saved) = layout::Layout::new(file, preset, ephemeral);
        if let Some(d) = env("OBS_RS_DETACH") {
            for dock in layout::Dock::ALL {
                if dock.title().eq_ignore_ascii_case(&d) {
                    layout.detach(dock, None);
                }
            }
        }
        // Sans disposition gardée : mixeur vertical dans celle d'OBS.
        let (saved_mixer, saved_nav) = saved.unwrap_or((preset == layout::Preset::Classic, false));
        let mut app = App {
            dir,
            collections,
            profiles,
            manage: None,
            manage_at: Instant::now(),
            collection: None,
            profile,
            profile_dir: current.profile_dir,
            settings: None,
            loaded: Err("aucune collection".into()),
            load_time: Duration::ZERO,
            scene: String::new(),
            program: String::new(),
            studio: env("OBS_RS_STUDIO").is_some(),
            page,
            nav_open: env("OBS_RS_NAV").as_deref() == Some("ouverte") || saved_nav,
            selected: None,
            group_toggled: HashSet::new(),
            mixer_vertical: env("OBS_RS_MIXER").as_deref() == Some("vertical") || saved_mixer,
            strips: Vec::new(),
            dshow_audio: 0,
            game_audio: 0,
            browser_seen: None,
            interaction: None,
            textures: preview::Textures::default(),
            output_channels,
            last_frame: Instant::now(),
            started: Instant::now(),
            metrics: Metrics::new(),
            shot,
            layout,
            filter_dialogs: Vec::new(),
            copied_filter: None,
            advanced_open: env("OBS_RS_ADVANCED").is_some(),
            focus_request: None,
            open_filters_for: env("OBS_RS_FILTERS"),
            chat: chat::Chat::new(ephemeral, env("OBS_RS_CHAT")),
            account: account::Account::new(ephemeral),
            golive: None,
            youtube: youtube::Youtube::default(),
            vst_owner: vst_filter::new_owner(),
            doc: None,
            renaming: None,
            drag: None,
            start_rename_scene: None,
            confirm: None,
            color_dialog: None,
            copied_transition: None,
            trans_props: None,
            open_trans_props: None,
            tr_ask: None,
            ftb: None,
            last_program: String::new(),
            swap_scene: None,
            tbar: 0,
            tbar_active: false,
            dup_mode: true,
            swap_mode: true,
            edit_props_mode: false,
            quick: Vec::new(),
            tr_props: None,
            confirm_at: Instant::now(),
            shown_page: page,
            page_at: Instant::now(),
            settings_open: false,
            settings_ask: false,
            notice: None,
            obs_open: false,
            ws: None,
            ws_cfg: ws_server::Config::default(),
            ws_prev: None,
            ws_out: Vec::new(),
            ws_track: ws_requests::OutputTrack::default(),
            ws_frames: 0,
            ws_meter_at: None,
            ws_builtin_uuids: None,
            ws_dialog: None,
            video: None,
            closing_obs: None,
            obs_launch: None,
            browser_docks: Vec::new(),
            browser_dialog: None,
            switcher: scene_switcher::Switcher::default(),
            output_timer: output_timer::OutputTimer::new(output_timer::Settings::default()),
            ttable: Default::default(),
            dsk: downstream_keyer::Dsk::new(std::sync::Arc::new(obs_hotkey::Hotkeys::new(None)), Default::default()),
            dsk_view: 0,
            dsk_strips: Vec::new(),
            switcher_dialog: None,
            captions: captions::Captions::default(),
            captions_dialog: None,
            scripts: scripting::Scripts::default(),
            scripts_dialog: None,
            scripts_log_open: false,
            scripts_last_dir: None,
            captions_error: None,
            #[cfg(windows)]
            browser_views: browser_docks::Views::default(),
            main_hwnd: 0,
            projectors: Vec::new(),
            next_projector: 0,
            projector_sig: String::new(),
            mv_cfg: multiview::MvCfg::default(),
            obs_check: None,
            obs_sys: sysinfo::System::new(),
            test,
            safe_mode: !test && safe_mode::enabled(),
            ws_off_safe: !test && safe_mode::enabled(),
            restart_ask: false,
            relaunch: None,
            hotkeys: std::sync::Arc::new(obs_hotkey::Hotkeys::new(None)),
            hotkey_thread: None,
            hotkey_focus: "NeverDisableHotkeys".to_owned(),
            hotkeys_on: None,
            ducking_off: false,
            audio_ctl: Vec::new(),
            scene_hk: Vec::new(),
            move_filters: Default::default(),
            move_pending: Default::default(),
            freezes: Default::default(),
            records: Default::default(),
            source_hk: Vec::new(),
            hk_queue: Default::default(),
            hk_routed: Default::default(),
            shot_job: None,
            last_screenshot: None,
            stats_base: Default::default(),
            frontend_hk: None,
            fades: Vec::new(),
            mix_program: String::new(),
            pdrag: None,
            guides: Vec::new(),
            sizes: std::collections::HashMap::new(),
            snapping: obs_scene::ops::Snapping::default(),
            general: settings_general::General::default(),
            appearance,
            view: view::ViewOptions::default(),
            egui_ctx: egui_ctx.clone(),
            capture_hidden: None,
            copied_transform: None,
            transform_open: env("OBS_RS_TRANSFORM").is_some(),
            last_screen: None,
            zoom: Default::default(),
            status_fade: Default::default(),
            interface: Default::default(),
            overflow_tex: None,
            clipboard: Vec::new(),
            copied_filters: None,
            props_win: None,
            props_auto: env("OBS_RS_PROPS").is_some(),
            about: None,
            log_view: None,
            log_upload: None,
            journal: if test { None } else { journal::get().cloned() },
            tray_cfg: tray::TrayCfg::default(),
            #[cfg(windows)]
            tray: None,
            updater: if test {
                updates::Updater::new(None, "http://127.0.0.1:9/", None, false)
            } else {
                updates::Updater::for_app(journal::data_dir())
            },
            remux: None,
            add_source: None,
            autoconfig: None,
            site_feed: Default::default(),
            accueil: None,
            tour: None,
            dock_rects: std::collections::HashMap::new(),
            autoconfig_durations: (Duration::from_secs(5), Duration::from_millis(2500), Duration::from_secs(10)),
            plugins: None,
            plugin_locations: None,
            restart_obs: false,
            thumbs: source_select::Thumbs::default(),
            missing: None,
            ctx_cache: None,
            ctx_dialog: None,
            rec_ui: recording_ui::RecUi::default(),
            stream_ui: streaming_ui::StreamUi::default(),
            vertical: vertical::VerticalUi::default(),
            alerts_ui: alerts_ui::AlertsUi::new(false),
            bot: bot::Bot::new(!ephemeral),
            music: music::Player::default(),
            highlights: highlights::Highlights::new(false),
            collab: collab::CollabUi::new(false),
            replay_ui: replay_ui::ReplayUi::default(),
            vcam_ui: vcam_ui::VcamUi::default(),
            media_ctl: media_ui::MediaCtl::default(),
            monitor: monitor::Monitor::default(),
        };
        app.dsk = downstream_keyer::Dsk::new(app.hotkeys.clone(), app.hk_queue.clone());
        app.snapping = xform::snapping(app.dir.as_deref());
        app.general = settings_general::General::read(app.dir.as_deref());
        app.tray_cfg = tray::TrayCfg::read(app.dir.as_deref());
        app.mv_cfg = multiview::MvCfg::read(app.dir.as_deref());
        app.read_studio_modes();
        app.browser_docks = browser_docks::read(app.dir.as_deref());
        app.sync_browser_layout();
        app.interface = a11y::startup(egui_ctx, app.dir.as_deref(), app.layout.ephemeral);
        app.view = view::ViewOptions::read(app.dir.as_deref());
        // Paramètres > Général : « Ouvrir la boîte de dialogue des
        // statistiques au démarrage » (`OpenStatsOnStartup` du profil).
        if !app.test
            && app.shot.is_none()
            && app
                .profile_ini()
                .and_then(|p| obs_config::Config::open(p, obs_config::OpenType::Existing).ok())
                .is_some_and(|c| c.get_bool("General", "OpenStatsOnStartup"))
        {
            app.page = Page::Stats;
        }
        if app.view.always_on_top {
            egui_ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(view::window_level(true)));
        }
        // Noms de touches d'OBS en français (`obs_hotkeys_set_translations`) ;
        // les autres viennent de Windows, dans la langue du système.
        app.hotkeys.set_key_translation(obs_hotkey::Key::PAUSE, Some("Pause"));
        app.hotkeys.set_key_translation(obs_hotkey::Key::META, Some("Windows"));
        for n in 0..29 {
            let key = obs_hotkey::Key(obs_hotkey::Key::MOUSE1.0 + n);
            app.hotkeys.set_key_translation(key, Some(&format!("Souris {}", n + 1)));
        }
        // `OBSBasic::InitHotkeys` : les rappels des raccourcis passent par le
        // fil de l'interface.
        let routed = app.hk_routed.clone();
        app.hotkeys.set_callback_routing_func(Some(std::sync::Arc::new(move |id, pressed| {
            routed.lock().unwrap_or_else(|e| e.into_inner()).push((id, pressed));
        })));
        app.hotkeys.enable_callback_rerouting(true);
        app.load_frontend_hotkeys();
        // Le clavier est lu toutes les 25 ms (pas pendant une capture ni un
        // test : les touches de la machine ne doivent pas s'en mêler).
        if !app.test && app.shot.is_none() {
            app.hotkey_thread = Some(obs_hotkey::HotkeyThread::spawn(app.hotkeys.clone(), obs_platform::is_pressed));
            let open = |f: &str| {
                app.dir.as_ref().and_then(|d| obs_config::Config::open(d.join(f), obs_config::OpenType::Existing).ok())
            };
            if let Some(u) = open("user.ini") {
                app.hotkey_focus = settings_advanced::hotkey_focus(&u);
            }
            // `OBSApp::AppInit` : atténuation de Windows refusée si demandé
            // (vrai par défaut).
            let off = open("global.ini").is_none_or(|a| {
                !a.has_user_value("Audio", "DisableAudioDucking") || a.get_bool("Audio", "DisableAudioDucking")
            });
            if off {
                obs_platform::system::disable_audio_ducking(true);
            }
            app.ducking_off = off;
        }
        // `TimedCheckForUpdates` et nouveautés après une mise à jour.
        if !test && app.shot.is_none() {
            app.updater.on_startup(updates::auto_updates_enabled());
        }
        if let Some(p) = collection {
            app.open(p);
        }
        // `--scene` : scène de départ.
        if !test
            && let Some(s) = switch::parse_args(&std::env::args().collect::<Vec<_>>()).scene
            && app.loaded.as_ref().is_ok_and(|l| l.scene(&s).is_some())
        {
            app.pick_scene(s);
        }
        app
    }

    fn open(&mut self, path: PathBuf) {
        let t = Instant::now();
        // `OBS_FRONTEND_EVENT_SCENE_COLLECTION_CHANGING`, enregistrement des
        // scripts puis `CLEANUP` : ils sont détruits avec l'ancienne collection.
        self.scripts_collection_leaving();
        // Les modifications en attente de l'ancienne collection partent
        // d'abord, avec l'état des plug-ins VST.
        self.vst_save();
        if let Some(d) = self.doc.as_mut() {
            d.save_now();
        }
        let read_only = self.shot.is_some();
        match doc::Doc::open(&path, read_only) {
            Ok(mut d) => {
                if self.test {
                    d.skip_backup();
                }
                d.video_base = self.video_base();
                let l = Loaded::from_collection(&d.coll, d.base());
                for line in l.log_scenes() {
                    log::info!("{line}");
                }
                self.quick = studio_options::load_quick(&d.coll.data, &scene_transition::names(&l));
                vst_filter::sync(self.vst_owner, Some(&l));
                shader_filter::sync_sources(&l);
                move_transition::sync_transitions(&l);
                self.loaded = Ok(l);
                self.doc = Some(d);
            }
            Err(e) => {
                log::error!("Failed to load scene collection '{}': {e}", path.display());
                self.loaded = Err(e);
                self.doc = None;
                vst_filter::sync(self.vst_owner, None);
            }
        }
        self.load_time = t.elapsed();
        self.renaming = None;
        self.confirm = None;
        self.collection = Some(path);
        self.textures.clear();
        if let Some(v) = self.video.as_mut() {
            v.forget_images();
            v.retain_scenes(|_| false);
            v.reset_program();
        }
        self.ftb = None;
        self.swap_scene = None;
        self.tbar = 0;
        self.tbar_active = false;
        self.sizes.clear();
        self.pdrag = None;
        self.props_win = None;
        self.selected = None;
        self.group_toggled.clear();
        self.strips.clear();
        // Nouvelle collection : raccourcis relus depuis ses sources.
        self.audio_ctl.clear();
        self.scene_hk.clear();
        self.source_hk.clear();
        self.move_filters = Default::default();
        self.move_pending = Default::default();
        self.freezes = Default::default();
        self.source_record_stop();
        self.scene = match &self.loaded {
            Ok(l) if l.scene(&l.current_scene).is_some() => l.current_scene.clone(),
            Ok(l) => l.order.first().cloned().unwrap_or_default(),
            Err(_) => String::new(),
        };
        self.program = self.scene.clone();
        // La scène ouverte ne lance pas de fondu.
        self.mix_program = self.program.clone();
        self.fades.clear();
        self.rebuild_strips();
        self.sync_scene_hotkeys();
        self.move_filters_sync();
        // `LoadQuickTransitions` : raccourcis repris de zéro.
        if let Some(f) = self.frontend_hk.as_mut() {
            f.sync_quick(&[]);
        }
        self.sync_quick_hotkeys();
        // Comme OBS au chargement : fichiers manquants, sauf captures et
        // `--disable-missing-files-check`.
        self.missing = None;
        if self.shot.is_none() && !std::env::args().any(|a| a == "--disable-missing-files-check") {
            self.check_missing_files(false);
        }
        // `ClearSceneData` puis `SaveProjectors` coché : projecteurs rouverts.
        self.load_saved_projectors();
        self.load_captions();
        self.load_scene_switcher();
        self.load_output_timer();
        self.load_transition_table();
        self.load_downstream_keyers();
        // `obs_frontend_add_preload_callback` des scripts, puis événements
        // de fin de chargement.
        self.scripts_collection_loaded();
    }

    /// Canevas vidéo : résolution de base du profil.
    pub(crate) fn video_base(&self) -> Option<obs_scene::Canvas> {
        self.profile.as_ref().map(|p| obs_scene::Canvas::new(p.base.0, p.base.1))
    }

    /// Relit la vue de l'interface après une modification de la collection.
    fn refresh(&mut self) {
        let base = self.video_base();
        if let Some(d) = self.doc.as_mut() {
            d.video_base = base;
        }
        let Some(d) = &self.doc else { return };
        let l = Loaded::from_collection(&d.coll, d.base());
        if l.scene(&self.scene).is_none() {
            self.scene = if l.order.contains(&l.current_scene) {
                l.current_scene.clone()
            } else {
                l.order.first().cloned().unwrap_or_default()
            };
        }
        if l.scene(&self.program).is_none() || l.canvas_of(&self.program).is_some() {
            self.program = if l.canvas_of(&self.scene).is_none() {
                self.scene.clone()
            } else {
                l.order.iter().find(|n| **n == l.current_scene).or(l.order.first()).cloned().unwrap_or_default()
            };
        }
        if let Some(u) = &self.selected
            && l.source(u).is_none()
        {
            self.selected = None;
        }
        for s in &mut self.strips {
            let src = l.source(&s.uuid).or_else(|| l.globals.iter().map(|(_, g)| g).find(|g| g.uuid == s.uuid));
            if let Some(src) = src {
                s.apply_saved(src.volume, src.muted);
                let props = audio::AudioProps::of(src);
                if props != s.props {
                    s.apply_props(props);
                }
                s.follow_device(src, self.output_channels);
                s.chain.lock().unwrap_or_else(|e| e.into_inner()).sync(src);
            }
        }
        if let Some(d) = &self.doc {
            self.quick = studio_options::load_quick(&d.coll.data, &scene_transition::names(&l));
        }
        vst_filter::sync(self.vst_owner, Some(&l));
        shader_filter::sync_sources(&l);
        move_transition::sync_transitions(&l);
        self.loaded = Ok(l);
        if let Some(d) = self.doc.as_mut() {
            d.set_current(&self.scene, &self.program);
        }
        self.rebuild_strips();
        self.sync_scene_hotkeys();
        self.sync_quick_hotkeys();
        self.move_filters_sync();
    }

    /// `ClearHotkeys` puis `CreateHotkeys` : raccourcis de l'interface,
    /// touches lues dans [Hotkeys] du profil.
    pub(crate) fn load_frontend_hotkeys(&mut self) {
        self.frontend_hk = None;
        let ini = self.profile_ini().and_then(|p| obs_config::Config::open(p, obs_config::OpenType::Existing).ok());
        self.frontend_hk = Some(scene_hotkeys::FrontendHotkeys::new(
            &self.hotkeys,
            &self.hk_queue,
            self.studio,
            vcam::enabled(),
            ini.as_ref(),
        ));
        self.sync_quick_hotkeys();
    }

    /// Raccourcis de chaque scène et groupe de la collection, comme libobs
    /// et l'interface d'OBS les enregistrent.
    fn sync_scene_hotkeys(&mut self) {
        let Ok(l) = &self.loaded else { return };
        self.scene_hk.retain(|h| l.scenes.iter().any(|(s, _)| s.uuid == h.uuid));
        // Diaporamas et médias : leurs raccourcis vivent avec la source.
        // Et toute source qui porte un filtre de Move (`move_filter_update`
        // inscrit ses raccourcis sur elle).
        let moves = |s: &obs_scene::Source| {
            !matches!(s.id.as_str(), "scene" | "group")
                && s.filters.iter().any(|f| {
                    move_filter::is_ported(&f.id)
                        || matches!(f.id.as_str(), freeze_filter::ID | composite_blur::ID | source_record::ID)
                })
        };
        let shows: Vec<&obs_scene::Source> = l
            .sources
            .iter()
            .chain(l.globals.iter().map(|(_, g)| g))
            .filter(|s| {
                matches!(
                    s.id.as_str(),
                    "slideshow" | "ffmpeg_source" | "vlc_source" | "game_capture" | "browser_source"
                ) || moves(s)
            })
            .collect();
        self.source_hk.retain(|h| shows.iter().any(|s| s.uuid == h.uuid));
        for s in &shows {
            match self.source_hk.iter_mut().find(|h| h.uuid == s.uuid) {
                Some(h) => h.name = s.name.clone(),
                None if s.id == "slideshow" => {
                    self.source_hk.push(scene_hotkeys::SourceHotkeys::slideshow(&self.hotkeys, &self.hk_queue, s))
                }
                None if s.id == "vlc_source" => {
                    self.source_hk.push(scene_hotkeys::SourceHotkeys::vlc(&self.hotkeys, &self.hk_queue, s))
                }
                None if s.id == "game_capture" => {
                    self.source_hk.push(scene_hotkeys::SourceHotkeys::game(&self.hotkeys, &self.hk_queue, s))
                }
                None if s.id == "browser_source" => {
                    self.source_hk.push(scene_hotkeys::SourceHotkeys::browser(&self.hotkeys, &self.hk_queue, s))
                }
                None if s.id == "ffmpeg_source" => {
                    self.source_hk.push(scene_hotkeys::SourceHotkeys::media(&self.hotkeys, &self.hk_queue, s))
                }
                None => self.source_hk.push(scene_hotkeys::SourceHotkeys::plain(&self.hotkeys, &self.hk_queue, s)),
            }
        }
        let names = |u: &str| l.source(u).map(|s| s.name.clone());
        for (src, scene) in &l.scenes {
            match self.scene_hk.iter_mut().find(|h| h.uuid == src.uuid) {
                Some(h) => h.sync(src, scene, names),
                None => {
                    let h = scene_hotkeys::SceneHotkeys::new(&self.hotkeys, &self.hk_queue, src, scene, names);
                    self.scene_hk.push(h);
                }
            }
        }
        self.move_filters_hotkeys();
        self.freeze_hotkeys();
    }

    fn true_peak(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| p.true_peak)
    }

    /// Les tranches du mixeur : périphériques globaux, puis les sources
    /// audio de la scène affichée et, en mode studio, du programme (une
    /// tranche déjà ouverte est gardée).
    /// Le son des captures de jeu suit la fenêtre accrochée.
    fn follow_game_audio(&mut self) {
        let Ok(l) = &self.loaded else { return };
        for s in &mut self.strips {
            if s.kind == "game_capture"
                && let Some(src) = l.source(&s.uuid)
            {
                s.follow_device(src, self.output_channels);
            }
        }
    }

    fn rebuild_strips(&mut self) {
        let Ok(l) = &self.loaded else { return };
        let true_peak = self.true_peak();
        let mut wanted: Vec<(&obs_scene::Source, bool)> = l.globals.iter().map(|(_, s)| (s, true)).collect();
        // Scènes des canaux des keyers : actives, comme dans OBS.
        let keyed = self.keyer_scene_names();
        let mut scenes = vec![self.scene.as_str()];
        if self.studio && self.program != self.scene {
            scenes.push(self.program.as_str());
        }
        for n in &keyed {
            if !scenes.contains(&n.as_str()) {
                scenes.push(n.as_str());
            }
        }
        for name in scenes {
            wanted.extend(
                l.sources_in_scene(name)
                    .into_iter()
                    .filter(|s| model::has_audio(s))
                    .filter(|s| s.id != source_clone::ID || self.clone_audio_target(&s.uuid).is_some())
                    .map(|s| (s, false)),
            );
        }
        // Sources d'un « Source Record » en marche, hors du programme ou non.
        let heard = self.source_record_heard();
        wanted.extend(l.sources.iter().filter(|s| heard.contains(&s.uuid) && model::has_audio(s)).map(|s| (s, false)));
        // Toutes les sources audio ont leurs raccourcis, comme dans libobs.
        let all: Vec<&obs_scene::Source> =
            l.globals.iter().map(|(_, s)| s).chain(l.sources.iter().filter(|s| model::has_audio(s))).collect();
        self.audio_ctl.retain(|c| all.iter().any(|s| s.uuid == c.uuid));
        for s in &all {
            match self.audio_ctl.iter_mut().find(|c| c.uuid == s.uuid) {
                Some(c) => c.apply_push(s),
                None => self.audio_ctl.push(audio::AudioCtl::new(s, true_peak, Some(&self.hotkeys))),
            }
        }
        let mut old = std::mem::take(&mut self.strips);
        for (src, global) in wanted {
            if self.strips.iter().any(|s| s.uuid == src.uuid) {
                continue;
            }
            match old.iter().position(|s| s.uuid == src.uuid) {
                Some(i) => self.strips.push(old.swap_remove(i)),
                None => {
                    let meter = match self.audio_ctl.iter().find(|c| c.uuid == src.uuid) {
                        Some(c) => c.meter.clone(),
                        None => audio::Meter::for_source(src, true_peak),
                    };
                    self.strips.push(Strip::new(src, global, self.output_channels, meter))
                }
            }
        }
    }

    /// `obs_source_active` des captures audio d'application : canal global,
    /// ou montrée au programme (élément visible, scènes imbriquées
    /// comprises).
    fn audio_activity(&mut self) {
        if !self.strips.iter().any(Strip::has_process) {
            return;
        }
        let Ok(l) = &self.loaded else { return };
        let mut active = std::collections::HashSet::new();
        let mut stack = vec![self.program.clone()];
        let mut seen = Vec::new();
        while let Some(name) = stack.pop() {
            if seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            let Some((_, sc)) = l.scene_or_group(&name) else { continue };
            for item in sc.items.iter().filter(|i| i.visible) {
                let Some(src) = l.source(&item.source_uuid) else { continue };
                if active.insert(src.uuid.clone()) && (src.is_scene() || src.is_group()) {
                    stack.push(src.name.clone());
                }
            }
        }
        for s in &self.strips {
            s.set_active(s.global || active.contains(&s.uuid));
        }
    }

    /// Choisit une scène : hors mode studio, elle passe aussi au programme.
    fn pick_scene(&mut self, name: String) {
        // Scène du canevas vertical : elle passe en sortie de celui-ci (en
        // coupure) et s'édite dans l'aperçu ; le programme principal ne
        // bouge pas.
        if let Some(canvas) = self.doc.as_ref().and_then(|d| d.canvas_of_scene(&name)) {
            self.scene = name;
            self.selected = None;
            if let Some(d) = self.doc.as_mut() {
                d.set_canvas_scene(&canvas, &self.scene);
            }
            self.refresh();
            return;
        }
        if !self.studio {
            self.program = name.clone();
        }
        self.scene = name;
        self.selected = None;
        if let Some(d) = self.doc.as_mut() {
            d.set_current(&self.scene, &self.program);
        }
        self.rebuild_strips();
    }

    /// Transition du mode studio : l'aperçu passe au programme. Pendant
    /// une transition, une autre ne peut pas commencer
    /// (`TransitionToScene` : « block new transitions from starting »).
    fn transition(&mut self) {
        let scene = self.scene.clone();
        self.studio_transition_to(scene, None, false);
    }

    /// Chaque image : les transitions avancent (une transition finie
    /// échange les scènes en mode studio, `TransitionStopped`), les
    /// visibilités des éléments sont suivies, et une scène au programme
    /// changée ailleurs (clic hors mode studio, WebSocket, raccourci,
    /// commutateur…) y passe avec la transition choisie (`TransitionToScene`).
    fn follow_program_video(&mut self) {
        let levels = self.profile.as_ref().map(|p| (p.fps_frac, p.sdr_white, p.hdr_peak));
        let channels = self.output_channels;
        let browser_init = browser_source::init_config(self.dir.as_deref());
        if browser_init.is_some() {
            obs_platform::cef::set_audio_output(
                channels as u32,
                self.profile.as_ref().map_or(48000, |p| p.sample_rate),
            );
        }
        let Some(v) = self.video.as_mut() else { return };
        if let Some((fps, sdr_white, hdr_peak)) = levels {
            v.fps = fps;
            v.sdr_white = sdr_white;
            v.hdr_peak = hdr_peak;
        }
        if v.tick_program() {
            self.transition_stopped();
        }
        let (Ok(l), Some(v)) = (&self.loaded, self.video.as_mut()) else { return };
        v.watch_items(l);
        v.tick_slideshows(l);
        v.tick_clones(l, &self.program);
        v.tick_media(l);
        v.tick_screens(l);
        v.tick_windows(l);
        v.tick_games(l);
        v.tick_dshow(l);
        if let Some(init) = browser_init {
            v.tick_browsers(l, init);
        }
        v.tick_stingers(l, channels);
        // Fondu vers le noir : le programme reste noir.
        if self.ftb.is_some() {
            return;
        }
        let Some((src, _)) = l.scene(&self.program) else { return };
        if v.program_target() == Some(Some(src.uuid.as_str())) {
            return;
        }
        let first = v.program_target().is_none();
        let name = src.name.clone();
        if first {
            if let Some(v) = self.video.as_mut() {
                v.set_program(Some(crate::video::ProgSrc::live(&src.uuid)), None);
            }
            return;
        }
        self.start_program_transition(Some(name), None);
    }

    /// `HideOBSWindowsFromCapture` : chaque seconde, les fenêtres du
    /// logiciel (fenêtres détachées comprises) sont masquées aux captures ;
    /// le réglage retiré, elles redeviennent visibles.
    fn hide_from_capture(&mut self, now: Instant) {
        if self.test {
            return;
        }
        match (self.general.hide_capture, self.capture_hidden) {
            (true, Some(t)) if now.duration_since(t) < Duration::from_secs(1) => {}
            (true, _) => {
                obs_platform::hide_own_windows_from_capture(true);
                self.capture_hidden = Some(now);
            }
            (false, Some(_)) => {
                obs_platform::hide_own_windows_from_capture(false);
                self.capture_hidden = None;
            }
            (false, None) => {}
        }
    }

    fn set_studio(&mut self, on: bool) {
        self.studio = on;
        log::info!("{}", if on { "Switched to Preview/Program mode" } else { "Switched to regular Preview mode" });
        if let Some(f) = &self.frontend_hk {
            f.studio_on.store(on, std::sync::atomic::Ordering::SeqCst);
        }
        // Entrer ou sortir du mode studio montre la scène au programme.
        self.scene = self.program.clone();
        self.page = Page::Editor;
        self.rebuild_strips();
    }

    // ------------------------------------------------------- barre latérale

    fn nav(&mut self, ui: &mut egui::Ui, open: f32) {
        ui.add_space(10.0);
        if nav_item(ui, open, icon::SQUARES_FOUR, "Éditeur", self.page == Page::Editor && !self.studio, "Éditeur")
            .clicked()
        {
            self.page = Page::Editor;
            if self.studio {
                self.set_studio(false);
            }
        }
        if nav_item(
            ui,
            open,
            icon::COLUMNS,
            "Mode studio",
            self.studio && self.page == Page::Editor,
            "Mode studio : aperçu et programme côte à côte",
        )
        .clicked()
        {
            let on = !(self.studio && self.page == Page::Editor);
            self.set_studio(on);
        }
        if nav_item(ui, open, icon::GAUGE, "Tableau de bord", self.page == Page::Dashboard, "Tableau de bord").clicked()
        {
            self.page = Page::Dashboard;
        }
        if nav_item(ui, open, icon::FILM_STRIP, "Moments forts", self.page == Page::Highlights, "Moments forts")
            .clicked()
        {
            self.page = Page::Highlights;
        }
        if nav_item(ui, open, icon::CHART_LINE, "Statistiques", self.page == Page::Stats, "Statistiques").clicked() {
            self.page = Page::Stats;
        }
        let resp = nav_item(
            ui,
            open,
            icon::LAYOUT,
            "Disposition",
            false,
            "Disposition : blocs affichés, dispositions prêtes, verrou",
        );
        egui::Popup::menu(&resp).show(|ui| self.layout_menu(ui));

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(8.0);
            let link = "https://github.com/K1siloff/obs-studio/tree/rust/rust";
            if nav_item(ui, open, icon::GITHUB_LOGO, "Code source", false, "Code source du moteur Rust (GitHub)")
                .clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(link));
            }
            if let Some(dir) = self.dir.clone()
                && nav_item(
                    ui,
                    open,
                    icon::FOLDER_OPEN,
                    "Dossier d'OBS",
                    false,
                    "Ouvrir le dossier de configuration d'OBS",
                )
                .clicked()
            {
                let _ = std::process::Command::new("explorer").arg(&dir).spawn();
            }
            if nav_item(
                ui,
                open,
                icon::GEAR_SIX,
                "Réglages",
                self.settings_open || self.page == Page::Settings,
                "Réglages du profil",
            )
            .clicked()
            {
                self.page = Page::Settings;
            }
            let who = match self.account.profile() {
                Some(p) => format!("Compte : {}", p.name),
                None => "Compte : connexion au site et chaînes liées".to_owned(),
            };
            if nav_item(ui, open, icon::USER_CIRCLE, "Compte", self.page == Page::Account, &who).clicked() {
                self.page = Page::Account;
            }
            // Séparateur de 2 px au-dessus des outils.
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.0), Sense::hover());
            ui.painter().rect_filled(
                Rect::from_center_size(r.center(), egui::vec2(r.width() - 20.0, 2.0)),
                1.0,
                BORDER(),
            );
        });
    }

    // ----------------------------------------------------------- pied de page

    /// Barre d'état d'OBS : petites mesures alignées à droite. Les
    /// commandes de diffusion et d'enregistrement sont dans le bloc
    /// Commandes, comme dans OBS.
    fn footer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(6.0);
            if let Ok(l) = &self.loaded {
                let ms = format!("{:.1}", self.load_time.as_secs_f64() * 1000.0).replace('.', ",");
                ui.label(RichText::new(format!("« {} » lue en {ms} ms", l.name)).small().color(ICON()))
                    .on_hover_text("Collection lue par le moteur Rust");
            }
            // L'état d'enregistrement (ou une notification) change en
            // fondu : le nouveau monte en place, l'ancien s'efface.
            let state = self.save_state();
            let (enter, leave) = self.status_fade.update(state);
            if let Some(((c, text, tip), t)) = enter {
                ui.add_space(10.0);
                let r = crate::motion::shifted(ui, egui::vec2(0.0, 6.0 * (1.0 - t)), t, |ui| {
                    ui.label(RichText::new(text).small().color(c))
                });
                if !tip.is_empty() {
                    r.on_hover_text(tip);
                }
            } else if let Some(((c, text, _), t)) = leave {
                ui.add_space(10.0);
                crate::motion::shifted(ui, egui::Vec2::ZERO, t, |ui| ui.label(RichText::new(text).small().color(c)));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                if self.recording_active() {
                    self.recording_status(ui);
                    ui.add_space(14.0);
                }
                if self.streaming_active() {
                    self.streaming_status(ui);
                    ui.add_space(14.0);
                }
                let metric = |ui: &mut egui::Ui, glyph: &str, text: String, tip: &str| {
                    ui.label(RichText::new(text).small().color(PARAGRAPH())).on_hover_text(tip);
                    ui.label(RichText::new(glyph).font(FontId::proportional(13.0)).color(ICON())).on_hover_text(tip);
                    ui.add_space(14.0);
                };
                if let Some(p) = &self.profile {
                    let rate = format!("{} kHz", p.sample_rate as f32 / 1000.0).replace('.', ",");
                    metric(
                        ui,
                        icon::FRAME_CORNERS,
                        format!("{}×{} · {} · {rate}", p.base.0, p.base.1, p.fps),
                        &format!(
                            "Profil « {} » : canevas {}×{}, sortie {}×{}",
                            p.name, p.base.0, p.base.1, p.output.0, p.output.1
                        ),
                    );
                }
                metric(
                    ui,
                    icon::MONITOR,
                    format!("Interface : {:.0} passes/s", self.metrics.fps),
                    "Passes de l'interface par seconde (chaque fenêtre ouverte en ajoute)",
                );
                if let Some(m) = self.metrics.memory {
                    metric(ui, icon::MEMORY, format!("{} Mo", m / (1024 * 1024)), "Mémoire utilisée par ce programme");
                }
                let cpu = self.metrics.cpu.map_or("…".into(), |c| format!("{c:.1} %").replace('.', ","));
                metric(
                    ui,
                    icon::CPU,
                    format!("Processeur : {cpu}"),
                    "Processeur utilisé par ce programme (tous les cœurs)",
                );
            });
        });
    }
}

impl App {
    /// Le logiciel : menus, barre latérale, page, barre d'état.
    fn main_area(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("menus")
            .exact_size(26.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::symmetric(6, 0)))
            .show(ui, |ui| self.menu_bar(ui));
        if self.obs_open {
            egui::Panel::top("obs-ouvert")
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(SECTION()).inner_margin(Margin::symmetric(10, 5)))
                .show(ui, |ui| self.obs_banner(ui));
        }
        // Barre latérale repliable (50 px fermée, 200 px ouverte), avec son
        // bouton de bascule sur toute la hauteur.
        let open = ctx.animate_bool_with_time(egui::Id::unique("nav-ouverte"), self.nav_open, motion_time(0.3));
        egui::Panel::left("navigation")
            .exact_size(50.0 + 150.0 * open)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(SECTION()))
            .show(ui, |ui| self.nav(ui, open));
        egui::Panel::left("bascule")
            .exact_size(12.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(SECTION()))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let resp = ui.interact(rect, ui.scope_id().with("bascule"), Sense::click());
                let p = ui.painter();
                p.line_segment([rect.left_top(), rect.left_bottom()], Stroke::new(1.0, BORDER()));
                p.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, BORDER()));
                let g = if self.nav_open { icon::CARET_LEFT } else { icon::CARET_RIGHT };
                let c = if resp.hovered() { TITLE() } else { ICON() };
                p.text(rect.center(), Align2::CENTER_CENTER, g, FontId::proportional(12.0), c);
                let tip = if self.nav_open { "Replier le menu" } else { "Déplier le menu" };
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                    self.nav_open = !self.nav_open;
                }
            });
        if self.view.status_bar {
            egui::Panel::bottom("pied")
                .exact_size(26.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::symmetric(4, 0)))
                .show(ui, |ui| self.footer(ui));
        }

        // Les paramètres s'ouvrent dans leur propre fenêtre, comme dans OBS.
        if self.page == Page::Settings && fenetre::real(&ctx) {
            self.page = if self.shown_page == Page::Settings { Page::Editor } else { self.shown_page };
            self.open_settings();
        }
        // Changement de page : le contenu apparaît en fondu.
        if self.page != self.shown_page {
            self.shown_page = self.page;
            self.page_at = Instant::now();
        }
        let appear = appear(self.page_at.elapsed().as_secs_f32());
        ui.multiply_opacity(appear);
        match self.page {
            Page::Editor => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(BACKGROUND()))
                    .show(ui, |ui| self.dock_area(ui));
            }
            Page::Stats => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::same(24)))
                    .show(ui, |ui| self.stats_page(ui));
            }
            Page::Settings => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::same(24)))
                    .show(ui, |ui| self.settings_page(ui));
            }
            Page::Highlights => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::same(24)))
                    .show(ui, |ui| self.highlights_page(ui));
            }
            Page::Dashboard => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::same(24)))
                    .show(ui, |ui| self.dashboard_page(ui));
            }
            Page::Account => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(Margin::same(24)))
                    .show(ui, |ui| self.account.page(ui, self.chat.site_status.as_ref()));
            }
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.scripts_exit();
        self.ws_exit();
        self.browser_exit();
        log::info!("==== Shutting down ==================================================");
        log::logger().flush();
        // Fermeture normale : plus de témoin de lancement.
        if !self.test {
            safe_mode::clean_shutdown();
        }
        // Aide > Redémarrer… : nouveau lancement, avec ou sans `--safe-mode`.
        if let Some(safe) = self.relaunch.take()
            && let Ok(exe) = std::env::current_exe()
        {
            let args = safe_mode::restart_args(&std::env::args().collect::<Vec<_>>(), safe);
            if let Err(e) = std::process::Command::new(exe).args(args).spawn() {
                log::error!("Failed to restart: {e}");
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let started = Instant::now();
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.25);
        self.last_frame = now;
        if let Some(v) = self.video.as_mut() {
            v.begin_frame();
        }
        self.follow_program_video();
        self.browser_tick();
        // Scripts : minuteurs, rappels d'image, sources de scripts (avant
        // le rendu des sorties de cette image).
        self.scripts_tick(&ctx);
        // Son d'un périphérique de capture activé ou coupé : le mixeur suit
        // (`source_audio_activate` / `source_audio_deactivate`).
        let g = dshow_source::audio_generation();
        if g != self.dshow_audio {
            self.dshow_audio = g;
            self.rebuild_strips();
        }
        // Capture de jeu accrochée ou décrochée : son de la fenêtre du jeu.
        let g = audio::game_audio_generation();
        if g != self.game_audio {
            self.game_audio = g;
            self.follow_game_audio();
        }
        self.follow_clone_audio();
        self.transition_table_tick();
        self.downstream_keyer_tick();
        self.composite_blur_tick();
        let decay = self.profile.as_ref().map_or(DECAY_FAST, |p| p.meter_decay);
        self.follow_program_mix();
        self.audio_activity();
        self.audio_filters_tick();
        self.monitor_tick();
        if self.recording_active() || self.streaming_active() || self.replay_active() || self.source_record_active() {
            self.sync_output_inputs();
        }
        self.recording_tick(&ctx);
        self.streaming_tick(&ctx);
        self.vertical_tick(&ctx);
        self.source_record_tick(&ctx);
        self.alerts_tick();
        self.highlights_tick(&ctx);
        self.replay_tick(&ctx);
        self.vcam_tick(&ctx);
        self.media_tick();
        self.move_filters_tick(dt);
        self.freeze_tick(dt);
        self.run_fades(now);
        self.hide_from_capture(now);
        self.scene_switcher_tick(&ctx, now);
        self.output_timer_tick(&ctx, now);
        #[cfg(windows)]
        if self.tray.is_some() {
            let outs = self.tray_outputs();
            for i in tray::take_output_requests() {
                match i {
                    0 => self.stream_clicked(),
                    1 => self.record_clicked(),
                    2 => self.replay_clicked(),
                    _ => self.vcam_clicked(),
                }
            }
            if let Some(t) = self.tray.as_mut() {
                t.update(&self.tray_cfg, &outs);
            }
        }
        for s in &mut self.strips {
            s.tick(now, dt, decay);
        }
        // Les vumètres et les mesures se rafraîchissent en continu.
        ctx.request_repaint_after(Duration::from_millis(16));

        // Raccourcis selon le focus (Paramètres > Avancé).
        if self.hotkey_thread.is_some() {
            // « Ajouter une Source » ouvert : raccourcis coupés (`DisableHotkeys`).
            let on = settings_advanced::hotkeys_enabled(&self.hotkey_focus, obs_platform::system::app_in_focus())
                && self.add_source.is_none();
            if self.hotkeys_on != Some(on) {
                self.hotkeys.enable_background_press(on);
                self.hotkeys_on = Some(on);
            }
        }
        self.view_shortcuts(&ctx);
        // Saisie d'un raccourci (Paramètres > Raccourcis) : les touches vont
        // au champ et à rien d'autre (Ctrl+Z ne doit pas annuler).
        if !self.settings_open {
            self.capture_hotkey(&ctx);
        }
        self.shortcuts(&ctx);
        if self.accueil.is_some() {
            // Première ouverture : le parcours prend toute la fenêtre.
            self.accueil_ui(ui);
        } else {
            self.dock_rects.clear();
            self.main_area(ui);
            self.tour_ui(&ctx);
        }

        self.chat.poll(&ctx);
        self.chat.windows(&ctx, if self.test { 0 } else { self.main_hwnd });
        self.account.poll(&ctx);
        self.chat_actions_tick(&ctx);
        self.confirm_modal(&ctx);
        self.color_modal(&ctx);
        self.manage_window(&ctx);
        self.settings_window(&ctx);
        self.transform_window(&ctx);
        if let Some(name) = self.open_filters_for.clone()
            && let Some(uuid) = self.loaded.as_ref().ok().and_then(|l| {
                l.sources
                    .iter()
                    .chain(l.globals.iter().map(|(_, g)| g))
                    .find(|s| s.name == name)
                    .map(|s| s.uuid.clone())
            })
        {
            self.open_filters_for = None;
            self.open_filters(&uuid);
        }
        self.filter_dialogs(&ctx);
        self.props_window(&ctx);
        self.transition_props_window(&ctx);
        self.transitions_windows(&ctx);
        self.help_windows(&ctx);
        if let Some(r) = self.remux.as_mut()
            && !r.show(&ctx)
        {
            self.remux = None;
        }
        self.missing_window(&ctx);
        self.add_source_window(&ctx);
        self.plugin_manager_window(&ctx);
        self.autoconfig_window(&ctx);
        self.context_dialogs(&ctx);
        self.recording_dialogs(&ctx);
        self.streaming_dialogs(&ctx);
        self.golive_window(&ctx);
        self.youtube_window(&ctx);
        self.alerts_window(&ctx);
        self.bot_window(&ctx);
        self.collab_window(&ctx);
        self.replay_dialogs(&ctx);
        self.vcam_dialogs(&ctx);
        self.sync_audio();
        self.run_hotkey_actions();
        self.poll_screenshot();
        // Requêtes et événements d'obs-websocket.
        self.ws_frame();
        // `save_script_data` avant chaque enregistrement de la collection.
        if self.doc.as_ref().is_some_and(|d| d.is_dirty()) && !self.scripts.list.is_empty() {
            self.save_scripts();
        }
        self.vst_frame();
        if let Some(d) = self.doc.as_mut() {
            d.save_if_due();
        }
        if self.obs_check.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.obs_check = Some(Instant::now());
            // Un dossier de test n'est pas celui d'OBS.
            let was = self.obs_open;
            self.obs_open = !self.test && doc::obs_running(&mut self.obs_sys);
            // OBS fermé : il a réécrit ses fichiers, tout est relu.
            if was && !self.obs_open {
                self.reload_from_disk();
                // Gestionnaire de plugins : OBS redémarre avec ses plugins.
                if std::mem::take(&mut self.restart_obs) {
                    match switch::launch_obs(&[]) {
                        Ok(()) => log::info!("OBS restarted to apply plugin changes"),
                        Err(e) => self.notify(format!("OBS n'a pas pu être relancé : {e}")),
                    }
                }
            }
        }
        // Blocs détachés : chacun dans sa fenêtre, quelle que soit la page.
        self.detached_windows(&ctx);
        // Projecteurs et vue multiple.
        #[cfg(windows)]
        for (kind, monitor) in tray::take_projector_requests() {
            self.open_projector(kind, monitor);
        }
        self.projector_windows(&ctx);
        self.browser_dialog_window(&ctx);
        self.captions_window(&ctx);
        self.scene_switcher_window(&ctx);
        self.output_timer_window(&ctx);
        self.transition_table_window(&ctx);
        self.scripts_window(&ctx);
        self.ws_dialog_window(&ctx);
        // Pages des docks Internet : cachées si leur bloc n'est plus dessiné.
        self.browser_end_frame(&ctx);
        // Propriétés audio avancées (roue du mixeur).
        self.advanced_window(&ctx);
        self.interaction_window(&ctx);
        self.layout.save_if_changed(self.mixer_vertical, self.nav_open);

        // Capture de vérification (OBS_RS_SCREENSHOT).
        if let Some(shot) = &mut self.shot {
            if shot.requested && shot.pending.load(Ordering::Acquire) == 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if !shot.requested && self.started.elapsed() > shot.delay {
                shot.requested = true;
                // La fenêtre principale, puis chaque bloc détaché dans un
                // fichier à part (« capture_Mixeur audio.png »).
                let mut targets = vec![(egui::ViewportId::ROOT, shot.path.clone())];
                let stem = shot.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let mut others: Vec<(egui::ViewportId, String)> = self
                    .layout
                    .detached
                    .iter()
                    .map(|d| (layout::viewport_id(d.dock), d.dock.title().to_owned()))
                    .collect();
                if self.advanced_open {
                    others.push((filters_ui::advanced_viewport(), "Propriétés avancées".to_owned()));
                }
                for (id, what) in others {
                    targets.push((id, shot.path.with_file_name(format!("{stem}_{what}.png"))));
                }
                shot.pending.store(targets.len(), Ordering::Release);
                for (id, path) in targets {
                    let (pending, c2) = (shot.pending.clone(), ctx.clone());
                    let cb = egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
                        let [w, h] = img.resolution();
                        let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                        if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                            let _ = buf.save(&path);
                        }
                        pending.fetch_sub(1, Ordering::AcqRel);
                        c2.request_repaint();
                    });
                    ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Screenshot(cb));
                }
            }
        }

        // Menus, listes et fenêtres qui viennent de s'ouvrir glissent en place.
        motion::slide_in_layers(&ctx);
        fenetre::end_frame();
        let ui_ms = started.elapsed().as_secs_f32() * 1000.0;
        let rec = self.profile.as_ref().and_then(|p| p.rec_path.clone());
        self.metrics.frame(ui_ms, rec.as_deref());
    }
}

impl Drop for App {
    /// Les modifications en attente sont écrites avant de fermer.
    fn drop(&mut self) {
        self.stop_vertical_recording();
        self.source_record_stop();
        self.vst_save();
        if let Some(d) = self.doc.as_mut() {
            d.save_now();
        }
        // `vst_destroy` : interfaces fermées, plug-ins déchargés.
        vst_filter::sync(self.vst_owner, None);
        // `applicationShutdown` : l'atténuation de Windows est rendue.
        if self.ducking_off && self.hotkey_thread.is_some() {
            obs_platform::system::disable_audio_ducking(false);
        }
    }
}
