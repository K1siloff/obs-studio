//! Raccourcis de l'interface (`CreateHotkeys` : ceux qui ont une action
//! ici, le mode studio et « Transition », lus et écrits dans [Hotkeys] de
//! basic.ini), puis ceux des scènes et des groupes : « Passer à la scène », que
//! l'interface d'OBS enregistre pour chaque scène (`OBSBasic::AddScene`),
//! puis la paire « Afficher » / « Cacher » de chaque élément
//! (`init_hotkeys` de scene.c, `libobs.show_scene_item.<id>`). Leurs
//! touches sont dans « hotkeys » de la scène ou du groupe.

use obs_config::Config;
use obs_data::{Data, DataArray};
use obs_hotkey::{ContextId, HotkeyId, Hotkeys, PairFn, PairId, RegistererType};
use obs_scene::{Scene, Source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// `Basic.Hotkeys.SelectScene`
pub(crate) const SELECT_SCENE: &str = "Passer à la scène";
/// `SceneItemShow` et `SceneItemHide` (`%1` : nom de la source).
const SHOW: &str = "Afficher '%1'";
const HIDE: &str = "Cacher '%1'";

/// Ce qu'un raccourci demande à l'interface, appliqué à l'image suivante.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// `SetCurrentScene(source, false)` : programme hors mode studio,
    /// aperçu en mode studio.
    Select(String),
    /// `obs_sceneitem_set_visible` d'un élément (scène par identifiant).
    Visible { scene: String, id: i64, visible: bool },
    /// `EnablePreviewProgram` / `DisablePreviewProgram`.
    Studio(bool),
    /// `TransitionClicked` : en mode studio, l'aperçu passe au programme.
    Transition,
    /// `TriggerQuickTransition` : transition rapide par son identifiant.
    Quick(i64),
    /// Raccourci d'un filtre de Move : « Démarrer » (`hold` faux) ou
    /// « Maintenir ».
    MoveFilter { filter: String, hold: bool, pressed: bool },
    /// Raccourci média d'une source (diaporama).
    Media { uuid: String, op: MediaOp },
    /// Capture de jeu en mode raccourci : la fenêtre au premier plan à
    /// l'appui, ou l'arrêt.
    Game { uuid: String, start: bool, foreground: isize },
    /// « Rafraîchir le cache de cette page » d'une source navigateur.
    BrowserRefresh(String),
    /// `StartStreaming` / `StopStreaming`.
    Stream(bool),
    /// `ForceStopStreaming`.
    ForceStopStream,
    /// `StartRecording` / `StopRecording`.
    Record(bool),
    /// `PauseRecording` / `UnpauseRecording`.
    Pause(bool),
    /// `obs_frontend_recording_split_file`.
    SplitFile,
    /// `obs_frontend_recording_add_chapter`, ou le repère nommé de ce rang.
    Marker(Option<usize>),
    /// Affichage en jeu montré ou caché.
    GameOverlay,
    /// `StartReplayBuffer` / `StopReplayBuffer`.
    Replay(bool),
    /// `ReplayBufferSave`.
    SaveReplay,
    /// `StartVirtualCam` / `StopVirtualCam`.
    VirtualCam(bool),
    /// `Screenshot` (sortie) ou `ScreenshotSelectedSource` (vrai).
    Screenshot(bool),
    /// `ResetStatsHotkey`.
    ResetStats,
    /// « Transition Table Enable » / « … Disable ».
    TransitionTable(bool),
    /// Raccourci d'un keyer de Downstream Keyer.
    Dsk { keyer: u64, op: crate::downstream_keyer::Op },
    /// Raccourci d'un filtre « Freeze » (`freeze_enable_hotkey`,
    /// `freeze_disable_hotkey`, `freeze_screenshot_hotkey`).
    Freeze { filter: String, op: FreezeOp },
    /// Paire d'un filtre « Composite Blur » (`composite_blur_enable_hotkey`,
    /// `_disable_hotkey`).
    CompositeBlur { filter: String, on: bool },
    /// Paire « activer / désactiver » d'un filtre (`tws_enable_hotkey`,
    /// `recursion_effect_enable_hotkey`…).
    FilterToggle { filter: String, on: bool },
    /// Raccourci simple d'un filtre (`FilterKind::Singles`) : son rang
    /// dans la liste de son type.
    FilterSingle { filter: String, index: usize },
    /// Raccourci simple d'une source (« Replay Source ») : son rang dans
    /// la liste de son type.
    SourceSingle { uuid: String, index: usize },
    /// Raccourci d'un filtre « Source Record ».
    SourceRecord { filter: String, op: RecordOp },
}

/// Raccourcis du filtre « Source Record ».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordOp {
    Enable,
    Disable,
    Pause,
    Unpause,
    Split,
    SaveReplay,
}

/// Filtre dont les raccourcis vivent sur sa source.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FilterKind {
    Freeze,
    /// « Composite Blur » : son nom, dans ses descriptions.
    Blur(String),
    /// Filtre dont la seule paire l'active et le désactive : son type.
    Toggle(&'static str),
    /// Filtre qui inscrit des raccourcis simples sur sa source (Directory
    /// watch media, Dynamic Delay) : leurs noms et descriptions.
    Singles(&'static [(&'static str, &'static str)]),
    /// « Source Record » : enregistre, en pause.
    Record {
        recording: bool,
        paused: bool,
    },
}

/// Raccourcis du filtre « Freeze ».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FreezeOp {
    Enable,
    Disable,
    Screenshot,
}

/// Actions média (`obs_source_media_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaOp {
    PlayPause,
    Play,
    Pause,
    Restart,
    Stop,
    Next,
    Previous,
}

/// Raccourcis propres à une source (`obs_hotkey_register_source` dans
/// `ss_create`) : touches lues dans « hotkeys » de la source.
pub(crate) struct SourceHotkeys {
    hotkeys: Arc<Hotkeys>,
    queue: Queue,
    pub ctx: ContextId,
    pub uuid: String,
    pub name: String,
    pub ids: Vec<HotkeyId>,
    /// Filtres de Move posés sur la source.
    moves: Vec<MoveHotkeys>,
    /// Filtres « Freeze » posés sur la source.
    freezes: Vec<FreezeHotkeys>,
}

impl SourceHotkeys {
    /// Source sans raccourci propre, qui porte des filtres de Move.
    pub fn plain(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            ids: Vec::new(),
            moves: Vec::new(),
            freezes: Vec::new(),
        }
    }

    /// Filtres de Move de la source (uuid, nom).
    pub fn sync_moves(&mut self, list: &[(String, String)]) {
        let before: Vec<HotkeyId> = self.moves.iter().flat_map(|m| [m.start, m.hold]).collect();
        sync_move_hotkeys(&self.hotkeys, &self.queue, self.ctx, &mut self.moves, list);
        self.ids.retain(|i| !before.contains(i));
        self.ids.extend(self.moves.iter().flat_map(|m| [m.start, m.hold]));
        self.ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
    }

    /// Filtres « Freeze » et « Composite Blur » de la source (uuid, activé,
    /// nom d'un Composite Blur).
    pub fn sync_freezes(&mut self, list: &[FilterToggle]) {
        let before: Vec<HotkeyId> = self.freezes.iter().flat_map(|f| f.ids(&self.hotkeys)).collect();
        sync_freeze_hotkeys(&self.hotkeys, &self.queue, self.ctx, &mut self.freezes, list);
        self.ids.retain(|i| !before.contains(i));
        self.ids.extend(self.freezes.iter().flat_map(|f| f.ids(&self.hotkeys)));
        self.ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
    }

    /// Diaporama : Lecture/Pause, Relancer, Arrêter, Diapo suivante, Diapo
    /// précédente.
    pub fn slideshow(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source) -> Self {
        Self::media_ops(
            hk,
            queue,
            src,
            [
                ("SlideShow.PlayPause", "Lecture/Pause", MediaOp::PlayPause),
                ("SlideShow.Restart", "Relancer", MediaOp::Restart),
                ("SlideShow.Stop", "Arrêter", MediaOp::Stop),
                ("SlideShow.NextSlide", "Diapo suivante", MediaOp::Next),
                ("SlideShow.PreviousSlide", "Diapo précédente", MediaOp::Previous),
            ],
        )
    }

    /// Vidéo VLC (`vlcs_create`) : Lecture/Pause, Redémarrer, Arrêter,
    /// Suivant, Précédent.
    pub fn vlc(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source) -> Self {
        Self::media_ops(
            hk,
            queue,
            src,
            [
                ("VLCSource.PlayPause", "Lecture/Pause", MediaOp::PlayPause),
                ("VLCSource.Restart", "Redémarrer", MediaOp::Restart),
                ("VLCSource.Stop", "Arrêter", MediaOp::Stop),
                ("VLCSource.PlaylistNext", "Suivant", MediaOp::Next),
                ("VLCSource.PlaylistPrev", "Précédent", MediaOp::Previous),
            ],
        )
    }

    /// Raccourcis simples d'une source (`replay_source_create` en inscrit
    /// 37) : `Action::SourceSingle` avec leur rang.
    pub fn singles(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source, list: &[(&str, &str)]) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        let mut ids = Vec::new();
        for (index, &(name, desc)) in list.iter().enumerate() {
            let (q, uuid) = (queue.clone(), src.uuid.clone());
            ids.push(hk.register(
                Some(ctx),
                RegistererType::Source,
                None,
                name,
                desc,
                Arc::new(move |_, _, pressed| {
                    if pressed {
                        push(&q, Action::SourceSingle { uuid: uuid.clone(), index });
                    }
                }),
            ));
        }
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            ids,
            moves: Vec::new(),
            freezes: Vec::new(),
        }
    }

    fn media_ops(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source, list: [(&str, &str, MediaOp); 5]) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        let mut ids = Vec::new();
        for (name, desc, op) in list {
            let (q, uuid) = (queue.clone(), src.uuid.clone());
            ids.push(hk.register(
                Some(ctx),
                RegistererType::Source,
                None,
                name,
                desc,
                Arc::new(move |_, _, pressed| {
                    if pressed {
                        push(&q, Action::Media { uuid: uuid.clone(), op });
                    }
                }),
            ));
        }
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            ids,
            moves: Vec::new(),
            freezes: Vec::new(),
        }
    }

    /// Média (`ffmpeg_source_create`) : Relancer, la paire Lecture /
    /// Pause, Arrêter.
    pub fn media(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        let state = crate::media::hotkey_state(&src.uuid);
        let send = |op: MediaOp| {
            let (q, uuid) = (queue.clone(), src.uuid.clone());
            move || push(&q, Action::Media { uuid: uuid.clone(), op })
        };
        let mut ids = Vec::new();
        let restart = send(MediaOp::Restart);
        ids.push(hk.register(
            Some(ctx),
            RegistererType::Source,
            None,
            "MediaSource.Restart",
            "Relancer",
            Arc::new(move |_, _, pressed| {
                if pressed {
                    restart();
                }
            }),
        ));
        // `ffmpeg_source_play_hotkey` / `_pause_hotkey` : rien si la
        // source est déjà dans cet état ou n'est pas affichée.
        let pair_fn = |play: bool| -> PairFn {
            let (st, go) = (state.clone(), send(if play { MediaOp::Play } else { MediaOp::Pause }));
            Arc::new(move |_, _, pressed| {
                if !pressed || st.playing.load(Ordering::SeqCst) == play || !st.showing.load(Ordering::SeqCst) {
                    return false;
                }
                go();
                true
            })
        };
        let pair = hk.register_pair(
            Some(ctx),
            RegistererType::Source,
            None,
            ["MediaSource.Play", "MediaSource.Pause"],
            ["Lecture", "Pause"],
            [pair_fn(true), pair_fn(false)],
        );
        if let Some(p) = hk.pair(pair) {
            ids.extend(p.id);
        }
        let stop = send(MediaOp::Stop);
        ids.push(hk.register(
            Some(ctx),
            RegistererType::Source,
            None,
            "MediaSource.Stop",
            "Arrêter",
            Arc::new(move |_, _, pressed| {
                if pressed {
                    stop();
                }
            }),
        ));
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            ids,
            moves: Vec::new(),
            freezes: Vec::new(),
        }
    }

    /// Source navigateur : « ObsBrowser.Refresh » (`BrowserSource`).
    pub fn browser(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        let (q, uuid) = (queue.clone(), src.uuid.clone());
        let mut ids = vec![hk.register(
            Some(ctx),
            RegistererType::Source,
            None,
            "ObsBrowser.Refresh",
            "Rafraîchir le cache de cette page",
            Arc::new(move |_, _, pressed| {
                if pressed {
                    push(&q, Action::BrowserRefresh(uuid.clone()));
                }
            }),
        )];
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            ids,
            moves: Vec::new(),
            freezes: Vec::new(),
        }
    }

    /// Capture de jeu (`game_capture_create`) : la paire « Capturer la
    /// fenêtre au premier plan » / « Arrêter la capture ».
    pub fn game(hk: &Arc<Hotkeys>, queue: &Queue, src: &Source) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        let f = |start: bool| -> PairFn {
            let (q, uuid) = (queue.clone(), src.uuid.clone());
            Arc::new(move |_, _, pressed| {
                if pressed {
                    let foreground = if start { obs_platform::gamecap::foreground_window() } else { 0 };
                    push(&q, Action::Game { uuid: uuid.clone(), start, foreground });
                }
                true
            })
        };
        let pair = hk.register_pair(
            Some(ctx),
            RegistererType::Source,
            None,
            ["hotkey_start", "hotkey_stop"],
            ["Capturer la fenêtre au premier plan", "Arrêter la capture"],
            [f(true), f(false)],
        );
        let mut ids = Vec::new();
        if let Some(p) = hk.pair(pair) {
            ids.extend(p.id);
        }
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            ids,
            moves: Vec::new(),
            freezes: Vec::new(),
        }
    }

    /// Ce que `obs_save_source` écrit dans « hotkeys ».
    pub fn data(&self) -> Data {
        self.hotkeys.save_context_data(self.ctx)
    }
}

impl Drop for SourceHotkeys {
    fn drop(&mut self) {
        self.hotkeys.release_context(self.ctx);
    }
}

pub(crate) type Queue = Arc<Mutex<Vec<Action>>>;

pub(crate) fn push(q: &Queue, a: Action) {
    q.lock().unwrap_or_else(|e| e.into_inner()).push(a);
}

/// `FreezeEnable`, `FreezeDisable`, `Screenshot` du plugin.
const FREEZE_ENABLE: &str = "Activer le gel";
const FREEZE_DISABLE: &str = "Désactiver le gel";
const FREEZE_SCREENSHOT: &str = "Capture d'écran du filtre de gel";

/// Noms et descriptions de la paire d'un filtre [`FilterKind::Toggle`].
fn toggle_names(id: &str) -> ([&'static str; 2], [&'static str; 2]) {
    if id == crate::recursion_effect::ID {
        (
            ["RecursionEffect.Enable", "RecursionEffect.Disable"],
            ["Activer Recursion Effect", "Désactiver Recursion Effect"],
        )
    } else {
        (["tws.Enable", "tws.Disable"], ["Activer Time Warp Scan", "Désactiver Time Warp Scan"])
    }
}

/// `CompositeBlurFilter.Enable`, `.Disable` suivis du nom du filtre.
fn blur_descriptions(name: &str) -> [String; 2] {
    [format!("Activer {name}"), format!("Désactiver {name}")]
}

/// Filtre dont les raccourcis vivent sur sa source : uuid, activé, genre.
pub(crate) type FilterToggle = (String, bool, FilterKind);

/// Raccourcis d'un filtre « Freeze », inscrits sur sa source
/// (`freeze_tick`) : la paire « Freeze.Enable » / « Freeze.Disable », et
/// « Freeze.Screenshot » ; ou d'un filtre « Composite Blur »
/// (`composite_blur_video_tick`) : la paire « CompositeBlur.Enable » /
/// « CompositeBlur.Disable », décrite avec le nom du filtre.
struct FreezeHotkeys {
    filter: String,
    pair: PairId,
    shot: HotkeyId,
    /// Nom d'un « Composite Blur » (descriptions de sa paire).
    blur: Option<String>,
    /// `obs_source_enabled` du filtre vu par le fil des raccourcis.
    enabled: Arc<AtomicBool>,
    record: Option<RecordHotkeys>,
    /// Raccourcis simples de plus (Directory watch media).
    extra: Vec<HotkeyId>,
}

/// Ce qu'un filtre « Source Record » ajoute : pause et reprise,
/// fractionnement, relecture.
struct RecordHotkeys {
    pause: PairId,
    singles: [HotkeyId; 2],
    recording: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
}

impl FreezeHotkeys {
    fn ids(&self, hk: &Hotkeys) -> Vec<HotkeyId> {
        let mut v = hk.pair(self.pair).map(|p| p.id.to_vec()).unwrap_or_default();
        if self.shot != obs_hotkey::INVALID_HOTKEY_ID {
            v.push(self.shot);
        }
        if let Some(r) = &self.record {
            v.extend(hk.pair(r.pause).map(|p| p.id.to_vec()).unwrap_or_default());
            v.extend(r.singles);
        }
        v.extend(&self.extra);
        v
    }
}

/// Les raccourcis suivent les filtres « Freeze » (uuid, activé) de la
/// source `ctx`.
fn sync_freeze_hotkeys(
    hk: &Arc<Hotkeys>,
    queue: &Queue,
    ctx: ContextId,
    freezes: &mut Vec<FreezeHotkeys>,
    list: &[FilterToggle],
) {
    freezes.retain(|f| {
        let keep = list.iter().any(|(u, _, _)| *u == f.filter);
        if !keep {
            hk.unregister_pair(f.pair);
            if f.shot != obs_hotkey::INVALID_HOTKEY_ID {
                hk.unregister(f.shot);
            }
            if let Some(r) = &f.record {
                hk.unregister_pair(r.pause);
                for id in r.singles {
                    hk.unregister(id);
                }
            }
            for id in &f.extra {
                hk.unregister(*id);
            }
        }
        keep
    });
    for (uuid, enabled, kind) in list {
        let blur = match kind {
            FilterKind::Blur(name) => Some(name),
            _ => None,
        };
        if let Some(f) = freezes.iter_mut().find(|f| f.filter == *uuid) {
            f.enabled.store(*enabled, Ordering::SeqCst);
            // `composite_blur_rename` : descriptions reprises du nom.
            if let Some(name) = blur
                && f.blur.as_ref() != Some(name)
            {
                let [a, b] = blur_descriptions(name);
                hk.pair_set_descriptions(f.pair, [&a, &b]);
                f.blur = Some(name.clone());
            }
            if let (Some(r), FilterKind::Record { recording, paused }) = (&f.record, kind) {
                r.recording.store(*recording, Ordering::SeqCst);
                r.paused.store(*paused, Ordering::SeqCst);
            }
            continue;
        }
        let flag = Arc::new(AtomicBool::new(*enabled));
        // `dir_watch_media_source_tick`, `dynamic_delay_load_hotkeys` :
        // raccourcis simples sur la source.
        if let FilterKind::Singles(list) = kind {
            let extra = list
                .iter()
                .enumerate()
                .map(|(index, &(name, text))| {
                    let (q, filter) = (queue.clone(), uuid.clone());
                    let f: obs_hotkey::HotkeyFn = Arc::new(move |_, _, pressed| {
                        if pressed {
                            push(&q, Action::FilterSingle { filter: filter.clone(), index });
                        }
                    });
                    hk.register(Some(ctx), RegistererType::Source, None, name, text, f)
                })
                .collect();
            freezes.push(FreezeHotkeys {
                filter: uuid.clone(),
                pair: obs_hotkey::INVALID_PAIR_ID,
                shot: obs_hotkey::INVALID_HOTKEY_ID,
                blur: None,
                enabled: flag,
                record: None,
                extra,
            });
            continue;
        }
        // `tws_tick`, `recursion_effect_update` : la paire du module.
        if let FilterKind::Toggle(id) = kind {
            let (names, descriptions) = toggle_names(id);
            let f = |on: bool| -> PairFn {
                let (q, flag, filter) = (queue.clone(), flag.clone(), uuid.clone());
                Arc::new(move |_, _, pressed| {
                    if !pressed || flag.load(Ordering::SeqCst) == on {
                        return false;
                    }
                    push(&q, Action::FilterToggle { filter: filter.clone(), on });
                    true
                })
            };
            let pair =
                hk.register_pair(Some(ctx), RegistererType::Source, None, names, descriptions, [f(true), f(false)]);
            freezes.push(FreezeHotkeys {
                filter: uuid.clone(),
                pair,
                shot: obs_hotkey::INVALID_HOTKEY_ID,
                blur: None,
                enabled: flag,
                record: None,
                extra: Vec::new(),
            });
            continue;
        }
        if let Some(name) = blur {
            let f = |on: bool| -> PairFn {
                let (q, flag, filter) = (queue.clone(), flag.clone(), uuid.clone());
                Arc::new(move |_, _, pressed| {
                    if !pressed || flag.load(Ordering::SeqCst) == on {
                        return false;
                    }
                    push(&q, Action::CompositeBlur { filter: filter.clone(), on });
                    true
                })
            };
            let [a, b] = blur_descriptions(name);
            let pair = hk.register_pair(
                Some(ctx),
                RegistererType::Source,
                None,
                ["CompositeBlur.Enable", "CompositeBlur.Disable"],
                [&a, &b],
                [f(true), f(false)],
            );
            freezes.push(FreezeHotkeys {
                filter: uuid.clone(),
                pair,
                shot: obs_hotkey::INVALID_HOTKEY_ID,
                blur: Some(name.clone()),
                enabled: flag,
                record: None,
                extra: Vec::new(),
            });
            continue;
        }
        if let FilterKind::Record { recording, paused } = kind {
            freezes.push(register_record(hk, queue, ctx, uuid, flag, (*recording, *paused)));
            continue;
        }
        let f = |on: bool| -> PairFn {
            let (q, flag, filter) = (queue.clone(), flag.clone(), uuid.clone());
            Arc::new(move |_, _, pressed| {
                // Déjà dans l'état demandé : rien (`return false`).
                if !pressed || flag.load(Ordering::SeqCst) == on {
                    return false;
                }
                let op = if on { FreezeOp::Enable } else { FreezeOp::Disable };
                push(&q, Action::Freeze { filter: filter.clone(), op });
                true
            })
        };
        let pair = hk.register_pair(
            Some(ctx),
            RegistererType::Source,
            None,
            ["Freeze.Enable", "Freeze.Disable"],
            [FREEZE_ENABLE, FREEZE_DISABLE],
            [f(true), f(false)],
        );
        let shot_fn: obs_hotkey::HotkeyFn = {
            let (q, filter) = (queue.clone(), uuid.clone());
            Arc::new(move |_, _, pressed| {
                if pressed {
                    push(&q, Action::Freeze { filter: filter.clone(), op: FreezeOp::Screenshot });
                }
            })
        };
        let shot =
            hk.register(Some(ctx), RegistererType::Source, None, "Freeze.Screenshot", FREEZE_SCREENSHOT, shot_fn);
        freezes.push(FreezeHotkeys {
            filter: uuid.clone(),
            pair,
            shot,
            blur: None,
            enabled: flag,
            record: None,
            extra: Vec::new(),
        });
    }
}

/// `source_record_filter_tick` : raccourcis inscrits sur la source.
fn register_record(
    hk: &Arc<Hotkeys>,
    queue: &Queue,
    ctx: ContextId,
    uuid: &str,
    enabled: Arc<AtomicBool>,
    (recording, paused): (bool, bool),
) -> FreezeHotkeys {
    let (recording, paused) = (Arc::new(AtomicBool::new(recording)), Arc::new(AtomicBool::new(paused)));
    let act = |op: RecordOp| {
        let (q, filter) = (queue.clone(), uuid.to_owned());
        move || push(&q, Action::SourceRecord { filter: filter.clone(), op })
    };
    let toggle = |on: bool| -> PairFn {
        let (flag, act) = (enabled.clone(), act(if on { RecordOp::Enable } else { RecordOp::Disable }));
        Arc::new(move |_, _, pressed| {
            let go = pressed && flag.load(Ordering::SeqCst) != on;
            if go {
                act();
            }
            go
        })
    };
    let pause = |on: bool| -> PairFn {
        let (rec, flag) = (recording.clone(), paused.clone());
        let act = act(if on { RecordOp::Pause } else { RecordOp::Unpause });
        Arc::new(move |_, _, pressed| {
            let go = pressed && rec.load(Ordering::SeqCst) && flag.load(Ordering::SeqCst) != on;
            if go {
                act();
            }
            go
        })
    };
    let single = |name: &str, text: &str, op: RecordOp| {
        let act = act(op);
        let f: obs_hotkey::HotkeyFn = Arc::new(move |_, _, pressed| {
            if pressed {
                act();
            }
        });
        hk.register(Some(ctx), RegistererType::Source, None, name, text, f)
    };
    let pair = hk.register_pair(
        Some(ctx),
        RegistererType::Source,
        None,
        ["source_record.enable", "source_record.disable"],
        ["Activer Source Record", "Désactiver Source Record"],
        [toggle(true), toggle(false)],
    );
    let pause_pair = hk.register_pair(
        Some(ctx),
        RegistererType::Source,
        None,
        ["source_record.PauseRecording", "source_record.UnpauseRecording"],
        ["Mettre en pause l'enregistrement", "Reprendre l'enregistrement"],
        [pause(true), pause(false)],
    );
    let singles = [
        single("source_record.SplitRecording", "Fractionner le fichier d'enregistrement", RecordOp::Split),
        single("source_record.SaveReplay", "Sauvegarder la relecture", RecordOp::SaveReplay),
    ];
    FreezeHotkeys {
        filter: uuid.to_owned(),
        pair,
        shot: obs_hotkey::INVALID_HOTKEY_ID,
        blur: None,
        enabled,
        record: Some(RecordHotkeys { pause: pause_pair, singles, recording, paused }),
        extra: Vec::new(),
    }
}

/// Raccourcis d'un filtre de Move, inscrits sur sa source
/// (`move_filter_update`) : le nom du filtre, et « <nom> Hold ».
struct MoveHotkeys {
    filter: String,
    name: String,
    start: HotkeyId,
    hold: HotkeyId,
}

/// Les raccourcis suivent les filtres de Move (uuid, nom) de la source
/// `ctx` : un filtre renommé reprend les siens sous le nouveau nom.
fn sync_move_hotkeys(
    hk: &Arc<Hotkeys>,
    queue: &Queue,
    ctx: ContextId,
    moves: &mut Vec<MoveHotkeys>,
    list: &[(String, String)],
) {
    moves.retain(|m| {
        let keep = list.iter().any(|(u, n)| *u == m.filter && *n == m.name);
        if !keep {
            hk.unregister(m.start);
            hk.unregister(m.hold);
        }
        keep
    });
    for (uuid, name) in list {
        if moves.iter().any(|m| m.filter == *uuid) {
            continue;
        }
        let f = |hold: bool| -> obs_hotkey::HotkeyFn {
            let (q, filter) = (queue.clone(), uuid.clone());
            Arc::new(move |_, _, pressed| {
                if hold || pressed {
                    push(&q, Action::MoveFilter { filter: filter.clone(), hold, pressed });
                }
            })
        };
        let hold_name = format!("{name} Hold");
        let start = hk.register(Some(ctx), RegistererType::Source, None, name, name, f(false));
        let hold = hk.register(Some(ctx), RegistererType::Source, None, &hold_name, &hold_name, f(true));
        moves.push(MoveHotkeys { filter: uuid.clone(), name: name.clone(), start, hold });
    }
}

struct ItemHotkeys {
    id: i64,
    pair: PairId,
    name: String,
    /// État vu par le fil des raccourcis (`hotkey_show_sceneitem` ne fait
    /// rien si l'élément est déjà affiché).
    visible: Arc<AtomicBool>,
}

/// Raccourcis d'une scène ou d'un groupe ; retirés avec elle.
pub(crate) struct SceneHotkeys {
    hotkeys: Arc<Hotkeys>,
    queue: Queue,
    pub ctx: ContextId,
    pub uuid: String,
    pub name: String,
    /// Scène (et non groupe) : rangée avec les scènes dans les paramètres.
    pub is_scene: bool,
    select: Option<HotkeyId>,
    items: Vec<ItemHotkeys>,
    moves: Vec<MoveHotkeys>,
    freezes: Vec<FreezeHotkeys>,
}

impl SceneHotkeys {
    /// `names` : nom actuel d'une source d'après son identifiant.
    pub fn new(
        hk: &Arc<Hotkeys>,
        queue: &Queue,
        src: &Source,
        scene: &Scene,
        names: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let ctx = hk.create_context(src.hotkeys.clone());
        let select = src.is_scene().then(|| {
            let (q, uuid) = (queue.clone(), src.uuid.clone());
            hk.register(
                Some(ctx),
                RegistererType::Source,
                None,
                "OBSBasic.SelectScene",
                SELECT_SCENE,
                Arc::new(move |_, _, pressed| {
                    if pressed {
                        push(&q, Action::Select(uuid.clone()));
                    }
                }),
            )
        });
        let mut s = Self {
            hotkeys: hk.clone(),
            queue: queue.clone(),
            ctx,
            uuid: src.uuid.clone(),
            name: src.name.clone(),
            is_scene: src.is_scene(),
            select,
            items: Vec::new(),
            moves: Vec::new(),
            freezes: Vec::new(),
        };
        s.sync(src, scene, names);
        s
    }

    fn register_item(&self, id: i64, name: &str, visible: bool) -> ItemHotkeys {
        let flag = Arc::new(AtomicBool::new(visible));
        let f = |on: bool| -> PairFn {
            let (q, flag, scene) = (self.queue.clone(), flag.clone(), self.uuid.clone());
            Arc::new(move |_, _, pressed| {
                if !pressed || flag.load(Ordering::SeqCst) == on {
                    return false;
                }
                flag.store(on, Ordering::SeqCst);
                push(&q, Action::Visible { scene: scene.clone(), id, visible: on });
                true
            })
        };
        let pair = self.hotkeys.register_pair(
            Some(self.ctx),
            RegistererType::Source,
            None,
            [&format!("libobs.show_scene_item.{id}"), &format!("libobs.hide_scene_item.{id}")],
            [&SHOW.replace("%1", name), &HIDE.replace("%1", name)],
            [f(true), f(false)],
        );
        ItemHotkeys { id, pair, name: name.to_owned(), visible: flag }
    }

    /// Suit la collection : nom, éléments ajoutés ou retirés, visibilité,
    /// source renommée (`sceneitem_rename_hotkey`).
    pub fn sync(&mut self, src: &Source, scene: &Scene, names: impl Fn(&str) -> Option<String>) {
        self.name = src.name.clone();
        let hk = self.hotkeys.clone();
        self.items.retain(|it| {
            let keep = scene.items.iter().any(|i| i.id == it.id);
            if !keep {
                hk.unregister_pair(it.pair);
            }
            keep
        });
        for item in &scene.items {
            let name = names(&item.source_uuid).unwrap_or_else(|| item.name.clone());
            match self.items.iter_mut().find(|it| it.id == item.id) {
                Some(it) => {
                    it.visible.store(item.visible, Ordering::SeqCst);
                    if it.name != name {
                        hk.pair_set_descriptions(it.pair, [&SHOW.replace("%1", &name), &HIDE.replace("%1", &name)]);
                        it.name = name;
                    }
                }
                None => {
                    let it = self.register_item(item.id, &name, item.visible);
                    self.items.push(it);
                }
            }
        }
    }

    /// Filtres de Move de la scène (uuid, nom) : un filtre renommé
    /// reprend ses raccourcis sous le nouveau nom.
    pub fn sync_moves(&mut self, list: &[(String, String)]) {
        sync_move_hotkeys(&self.hotkeys, &self.queue, self.ctx, &mut self.moves, list);
    }

    /// Filtres « Freeze » et « Composite Blur » de la scène.
    pub fn sync_freezes(&mut self, list: &[FilterToggle]) {
        sync_freeze_hotkeys(&self.hotkeys, &self.queue, self.ctx, &mut self.freezes, list);
    }

    /// Raccourcis dans l'ordre d'enregistrement.
    pub fn ids(&self) -> Vec<HotkeyId> {
        let mut ids: Vec<HotkeyId> = self.select.into_iter().collect();
        for it in &self.items {
            ids.extend(self.hotkeys.pair(it.pair).map(|p| p.id).unwrap_or_default());
        }
        for m in &self.moves {
            ids.extend([m.start, m.hold]);
        }
        for f in &self.freezes {
            ids.extend(f.ids(&self.hotkeys));
        }
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        ids.sort_unstable();
        ids
    }

    /// Ce que `obs_save_source` écrit dans « hotkeys ».
    pub fn data(&self) -> Data {
        self.hotkeys.save_context_data(self.ctx)
    }
}

impl Drop for SceneHotkeys {
    fn drop(&mut self) {
        self.hotkeys.release_context(self.ctx);
    }
}

const STUDIO: [&str; 2] = ["OBSBasic.EnablePreviewProgram", "OBSBasic.DisablePreviewProgram"];
/// Ancien nom, repris pour les deux membres de la paire (`LoadHotkeyPair`).
const STUDIO_OLD: &str = "OBSBasic.TogglePreviewProgram";
const TRANSITION: &str = "OBSBasic.Transition";
const STREAM: [&str; 2] = ["OBSBasic.StartStreaming", "OBSBasic.StopStreaming"];
const FORCE_STOP: &str = "OBSBasic.ForceStopStreaming";
const REC: [&str; 2] = ["OBSBasic.StartRecording", "OBSBasic.StopRecording"];
const PAUSE: [&str; 2] = ["OBSBasic.PauseRecording", "OBSBasic.UnpauseRecording"];
const SPLIT: &str = "OBSBasic.SplitFile";
const CHAPTER: &str = "OBSBasic.AddChapterMarker";
/// Repères nommés, propres à ce logiciel.
const MARKERS: [(&str, &str); 4] = [
    ("ObsRs.Marker1", "Ajouter le repère 1"),
    ("ObsRs.Marker2", "Ajouter le repère 2"),
    ("ObsRs.Marker3", "Ajouter le repère 3"),
    ("ObsRs.Marker4", "Ajouter le repère 4"),
];
/// Affichage en jeu.
const GAME: (&str, &str) = ("ObsRs.GameOverlay", "Afficher ou cacher l'affichage en jeu");
const REPLAY: [&str; 2] = ["OBSBasic.StartReplayBuffer", "OBSBasic.StopReplayBuffer"];
const SAVE_REPLAY: &str = "OBSBasic.SaveReplayBuffer";
const VCAM: [&str; 2] = ["OBSBasic.StartVirtualCam", "OBSBasic.StopVirtualCam"];
const RESET_STATS: &str = "OBSBasic.ResetStats";
const SCREENSHOT: &str = "OBSBasic.Screenshot";
const SOURCE_SCREENSHOT: &str = "OBSBasic.SelectedSourceScreenshot";
/// `QuickTransitions.HotkeyName` (`%1` : texte du bouton).
const QUICK: &str = "Transition rapide : %1";

/// `LoadHotkeyData` : « bindings » du JSON rangé sous [Hotkeys].
fn ini_bindings(ini: Option<&Config>, name: &str) -> Option<DataArray> {
    let json = ini?.get_string("Hotkeys", name)?;
    Data::from_json(json).ok()?.get_array("bindings").cloned()
}

/// Raccourcis de l'interface (`InitHotkeys`) : diffusion, enregistrement,
/// tampon de relecture, caméra virtuelle (quand elle existe), mode studio,
/// transitions.
pub(crate) struct FrontendHotkeys {
    hotkeys: Arc<Hotkeys>,
    studio: PairId,
    transition: HotkeyId,
    reset_stats: HotkeyId,
    /// « Capture d'écran de la sortie », « … de la source sélectionnée ».
    screenshot: [HotkeyId; 2],
    stream: PairId,
    force_stop: HotkeyId,
    /// État de la diffusion vu par le fil des raccourcis : active, en
    /// cours de démarrage (`streamingStarting`).
    pub stream_state: Arc<[AtomicBool; 2]>,
    record: PairId,
    pause: PairId,
    split: HotkeyId,
    /// « Ajouter un marqueur de chapitre », les quatre repères nommés, puis
    /// l'affichage en jeu.
    markers: [HotkeyId; 6],
    replay: PairId,
    save_replay: HotkeyId,
    /// Tampon de relecture actif, vu par le fil des raccourcis.
    pub replay_state: Arc<AtomicBool>,
    /// Paire de la caméra virtuelle (`vcamEnabled` seulement).
    vcam: Option<PairId>,
    /// Caméra virtuelle active, vue par le fil des raccourcis.
    pub vcam_state: Arc<AtomicBool>,
    /// État de l'enregistrement vu par le fil des raccourcis : actif,
    /// pausable, en pause (conditions de `MAKE_CALLBACK`).
    pub rec_state: Arc<[AtomicBool; 3]>,
    /// Mode studio vu par le fil des raccourcis (le bouton le change aussi).
    pub studio_on: Arc<AtomicBool>,
    queue: Queue,
    /// `OBSBasic.QuickTransition.%d` de chaque transition rapide
    /// (`AddQuickTransitionHotkey`), par identifiant.
    quick: Vec<(i64, HotkeyId)>,
}

impl FrontendHotkeys {
    pub fn new(hk: &Arc<Hotkeys>, queue: &Queue, studio_on: bool, vcam_on: bool, ini: Option<&Config>) -> Self {
        // Ordre d'`InitHotkeys` : diffusion, arrêt immédiat, enregistrement,
        // pause, fractionnement, puis mode studio et transition.
        let stream_state: Arc<[AtomicBool; 2]> = Arc::new(Default::default());
        let on_stream = |check: fn(&[AtomicBool; 2]) -> bool, action: Action| -> PairFn {
            let (q, st) = (queue.clone(), stream_state.clone());
            Arc::new(move |_, _, pressed| {
                if !pressed || !check(&st) {
                    return false;
                }
                push(&q, action.clone());
                true
            })
        };
        let stream = hk.register_pair_frontend(
            STREAM,
            ["Commencer le streaming", "Arrêter le streaming"],
            [
                on_stream(|s| !s[0].load(Ordering::SeqCst) && !s[1].load(Ordering::SeqCst), Action::Stream(true)),
                on_stream(|s| s[0].load(Ordering::SeqCst) && !s[1].load(Ordering::SeqCst), Action::Stream(false)),
            ],
        );
        hk.pair_load(stream, ini_bindings(ini, STREAM[0]).as_ref(), ini_bindings(ini, STREAM[1]).as_ref());
        let (q, st) = (queue.clone(), stream_state.clone());
        let force_stop =
            hk.register_frontend(FORCE_STOP, "Arrêter le streaming (immédiatement)", move |_, _, pressed| {
                if pressed && st[0].load(Ordering::SeqCst) {
                    push(&q, Action::ForceStopStream);
                }
            });
        if let Some(a) = ini_bindings(ini, FORCE_STOP) {
            hk.load(force_stop, &a);
        }
        let rec_state: Arc<[AtomicBool; 3]> = Arc::new(Default::default());
        // `MAKE_CALLBACK(condition, action)` : vrai si l'action part.
        let when = |check: fn(&[AtomicBool; 3]) -> bool, action: Action| -> PairFn {
            let (q, st) = (queue.clone(), rec_state.clone());
            Arc::new(move |_, _, pressed| {
                if !pressed || !check(&st) {
                    return false;
                }
                push(&q, action.clone());
                true
            })
        };
        let record = hk.register_pair_frontend(
            REC,
            ["Démarrer l'enregistrement", "Arrêter l'enregistrement"],
            [
                when(|s| !s[0].load(Ordering::SeqCst), Action::Record(true)),
                when(|s| s[0].load(Ordering::SeqCst), Action::Record(false)),
            ],
        );
        hk.pair_load(record, ini_bindings(ini, REC[0]).as_ref(), ini_bindings(ini, REC[1]).as_ref());
        let pause = hk.register_pair_frontend(
            PAUSE,
            ["Mettre en pause l'enregistrement", "Reprendre l'enregistrement"],
            [
                when(|s| s[1].load(Ordering::SeqCst) && !s[2].load(Ordering::SeqCst), Action::Pause(true)),
                when(|s| s[1].load(Ordering::SeqCst) && s[2].load(Ordering::SeqCst), Action::Pause(false)),
            ],
        );
        hk.pair_load(pause, ini_bindings(ini, PAUSE[0]).as_ref(), ini_bindings(ini, PAUSE[1]).as_ref());
        let q = queue.clone();
        let split = hk.register_frontend(SPLIT, "Fractionner le fichier cible", move |_, _, pressed| {
            if pressed {
                push(&q, Action::SplitFile);
            }
        });
        if let Some(a) = ini_bindings(ini, SPLIT) {
            hk.load(split, &a);
        }
        let markers = std::array::from_fn(|i| {
            let (name, text) = match i {
                0 => (CHAPTER, "Ajouter un marqueur de chapitre à l'enregistrement"),
                5 => GAME,
                _ => MARKERS[i - 1],
            };
            let q = queue.clone();
            let id = hk.register_frontend(name, text, move |_, _, pressed| {
                if pressed {
                    push(&q, if i == 5 { Action::GameOverlay } else { Action::Marker(i.checked_sub(1)) });
                }
            });
            if let Some(a) = ini_bindings(ini, name) {
                hk.load(id, &a);
            }
            id
        });
        let replay_state = Arc::new(AtomicBool::new(false));
        let on_replay = |want: bool| -> PairFn {
            let (q, st) = (queue.clone(), replay_state.clone());
            Arc::new(move |_, _, pressed| {
                if !pressed || st.load(Ordering::SeqCst) == want {
                    return false;
                }
                push(&q, Action::Replay(want));
                true
            })
        };
        let replay = hk.register_pair_frontend(
            REPLAY,
            ["Démarrer le tampon de relecture", "Arrêter le tampon de relecture"],
            [on_replay(true), on_replay(false)],
        );
        hk.pair_load(replay, ini_bindings(ini, REPLAY[0]).as_ref(), ini_bindings(ini, REPLAY[1]).as_ref());
        let (q, st) = (queue.clone(), replay_state.clone());
        let save_replay = hk.register_frontend(SAVE_REPLAY, "Sauvegarder la relecture", move |_, _, pressed| {
            if pressed && st.load(Ordering::SeqCst) {
                log::info!("Saving replay buffer due to hotkey");
                push(&q, Action::SaveReplay);
            }
        });
        // Ancien emplacement : « ReplayBuffer.Save » de l'objet « ReplayBuffer ».
        let legacy = || {
            let json = ini?.get_string("Hotkeys", "ReplayBuffer")?;
            Data::from_json(json).ok()?.get_array("ReplayBuffer.Save").cloned()
        };
        if let Some(a) = ini_bindings(ini, SAVE_REPLAY).or_else(legacy) {
            hk.load(save_replay, &a);
        }
        let vcam_state = Arc::new(AtomicBool::new(false));
        let vcam = vcam_on.then(|| {
            let on_vcam = |want: bool| -> PairFn {
                let (q, st) = (queue.clone(), vcam_state.clone());
                Arc::new(move |_, _, pressed| {
                    if !pressed || st.load(Ordering::SeqCst) == want {
                        return false;
                    }
                    push(&q, Action::VirtualCam(want));
                    true
                })
            };
            let p = hk.register_pair_frontend(
                VCAM,
                ["Démarrer la caméra virtuelle", "Arrêter la caméra virtuelle"],
                [on_vcam(true), on_vcam(false)],
            );
            hk.pair_load(p, ini_bindings(ini, VCAM[0]).as_ref(), ini_bindings(ini, VCAM[1]).as_ref());
            p
        });
        let flag = Arc::new(AtomicBool::new(studio_on));
        let f = |on: bool| -> PairFn {
            let (q, flag) = (queue.clone(), flag.clone());
            Arc::new(move |_, _, pressed| {
                if !pressed || flag.load(Ordering::SeqCst) == on {
                    return false;
                }
                flag.store(on, Ordering::SeqCst);
                push(&q, Action::Studio(on));
                true
            })
        };
        let studio = hk.register_pair_frontend(
            STUDIO,
            ["Activer le mode studio", "Désactiver le mode studio"],
            [f(true), f(false)],
        );
        let (a0, a1) = match ini_bindings(ini, STUDIO_OLD) {
            Some(old) => (Some(old.clone()), Some(old)),
            None => (ini_bindings(ini, STUDIO[0]), ini_bindings(ini, STUDIO[1])),
        };
        hk.pair_load(studio, a0.as_ref(), a1.as_ref());
        let q = queue.clone();
        let transition = hk.register_frontend(TRANSITION, "Transition", move |_, _, pressed| {
            if pressed {
                push(&q, Action::Transition);
            }
        });
        if let Some(a) = ini_bindings(ini, TRANSITION) {
            hk.load(transition, &a);
        }
        let q = queue.clone();
        let reset_stats = hk.register_frontend(RESET_STATS, "Réinitialiser les statistiques", move |_, _, pressed| {
            if pressed {
                push(&q, Action::ResetStats);
            }
        });
        if let Some(a) = ini_bindings(ini, RESET_STATS) {
            hk.load(reset_stats, &a);
        }
        let screenshot = [
            (SCREENSHOT, "Capture d'écran de la sortie", false),
            (SOURCE_SCREENSHOT, "Capture d'écran de la source sélectionnée", true),
        ]
        .map(|(name, text, source)| {
            let q = queue.clone();
            let id = hk.register_frontend(name, text, move |_, _, pressed| {
                if pressed {
                    push(&q, Action::Screenshot(source));
                }
            });
            if let Some(a) = ini_bindings(ini, name) {
                hk.load(id, &a);
            }
            id
        });
        Self {
            hotkeys: hk.clone(),
            studio,
            transition,
            reset_stats,
            screenshot,
            stream,
            force_stop,
            stream_state,
            record,
            pause,
            split,
            markers,
            replay,
            save_replay,
            replay_state,
            vcam,
            vcam_state,
            rec_state,
            studio_on: flag,
            queue: queue.clone(),
            quick: Vec::new(),
        }
    }

    /// Suit les transitions rapides : (identifiant, texte du bouton,
    /// touches de la collection). Le nom affiché est fixé à
    /// l'enregistrement, comme dans OBS ; les touches viennent de
    /// « hotkeys » de l'entrée (`LoadQuickTransitions`).
    pub fn sync_quick(&mut self, list: &[(i64, String, Option<DataArray>)]) {
        let hk = self.hotkeys.clone();
        self.quick.retain(|(q, id)| {
            let keep = list.iter().any(|(l, _, _)| l == q);
            if !keep {
                hk.unregister(*id);
            }
            keep
        });
        for (q, text, bindings) in list {
            if self.quick.iter().any(|(x, _)| x == q) {
                continue;
            }
            let (queue, qid) = (self.queue.clone(), *q);
            let id = hk.register_frontend(
                &format!("OBSBasic.QuickTransition.{q}"),
                &QUICK.replace("%1", text),
                move |_, _, pressed| {
                    if pressed {
                        push(&queue, Action::Quick(qid));
                    }
                },
            );
            if let Some(b) = bindings {
                hk.load(id, b);
            }
            self.quick.push((qid, id));
        }
    }

    /// `obs_hotkey_save` du raccourci d'une transition rapide.
    pub fn quick_bindings(&self, q: i64) -> Option<DataArray> {
        let (_, id) = self.quick.iter().find(|(x, _)| *x == q)?;
        self.hotkeys.save(*id)
    }

    /// Raccourci d'une transition rapide ?
    pub fn is_quick(&self, id: HotkeyId) -> bool {
        self.quick.iter().any(|(_, i)| *i == id)
    }

    /// Dans l'ordre d'enregistrement.
    pub fn ids(&self) -> Vec<HotkeyId> {
        let mut ids: Vec<HotkeyId> = Vec::new();
        ids.extend(self.hotkeys.pair(self.stream).map(|p| p.id.to_vec()).unwrap_or_default());
        ids.push(self.force_stop);
        for p in [self.record, self.pause] {
            ids.extend(self.hotkeys.pair(p).map(|p| p.id.to_vec()).unwrap_or_default());
        }
        ids.push(self.split);
        ids.extend(self.markers);
        ids.extend(self.hotkeys.pair(self.replay).map(|p| p.id.to_vec()).unwrap_or_default());
        ids.push(self.save_replay);
        if let Some(v) = self.vcam {
            ids.extend(self.hotkeys.pair(v).map(|p| p.id.to_vec()).unwrap_or_default());
        }
        ids.extend(self.hotkeys.pair(self.studio).map(|p| p.id.to_vec()).unwrap_or_default());
        ids.push(self.transition);
        ids.push(self.reset_stats);
        ids.extend(self.screenshot);
        ids.extend(self.quick.iter().map(|(_, i)| *i));
        ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
        ids
    }

    /// `SaveHotkeySettings` : `{"bindings":[…]}` sous [Hotkeys] pour chaque
    /// raccourci modifié ; l'ancien nom du mode studio disparaît.
    pub fn save(&self, c: &mut Config, changed: &[HotkeyId]) {
        for &id in changed {
            let Some(info) = self.hotkeys.info(id) else { continue };
            if !self.ids().contains(&id) {
                continue;
            }
            let mut d = Data::new();
            d.set_array("bindings", self.hotkeys.save(id).unwrap_or_default());
            c.set_string("Hotkeys", &info.name, &d.to_json());
            if STUDIO.contains(&info.name.as_str()) {
                c.remove_value("Hotkeys", STUDIO_OLD);
            }
        }
    }
}

impl Drop for FrontendHotkeys {
    fn drop(&mut self) {
        self.hotkeys.unregister_pair(self.studio);
        self.hotkeys.unregister(self.transition);
        self.hotkeys.unregister(self.reset_stats);
        for id in self.screenshot {
            self.hotkeys.unregister(id);
        }
        self.hotkeys.unregister_pair(self.stream);
        self.hotkeys.unregister(self.force_stop);
        self.hotkeys.unregister_pair(self.record);
        self.hotkeys.unregister_pair(self.pause);
        self.hotkeys.unregister(self.split);
        for id in self.markers {
            self.hotkeys.unregister(id);
        }
        self.hotkeys.unregister_pair(self.replay);
        self.hotkeys.unregister(self.save_replay);
        if let Some(v) = self.vcam {
            self.hotkeys.unregister_pair(v);
        }
        for (_, id) in &self.quick {
            self.hotkeys.unregister(*id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_hotkey::{Key, KeyCombination, modifiers};

    fn scene_json() -> (Source, Scene) {
        let d = Data::from_json(
            r#"{"name":"Jeu","uuid":"s1","id":"scene","versioned_id":"scene","settings":{"items":[
                {"name":"Cam","source_uuid":"c1","id":4,"visible":true},
                {"name":"Titre","source_uuid":"t1","id":7,"visible":false}]},
                "hotkeys":{"OBSBasic.SelectScene":[{"key":"OBS_KEY_F1"}],
                           "libobs.hide_scene_item.4":[{"key":"OBS_KEY_H","shift":true}]}}"#,
        )
        .unwrap();
        let src = Source::from_data(&d);
        let scene = Scene::from_settings_kinds(&src.settings, obs_scene::Canvas::new(1920, 1080), false, |_, _| {
            Some((false, false))
        });
        (src, scene)
    }

    #[test]
    fn scene_et_elements_comme_obs() {
        let hk = Arc::new(Hotkeys::new(None));
        let q: Queue = Arc::default();
        let (src, scene) = scene_json();
        let names = |u: &str| (u == "c1").then(|| "Webcam".to_owned());
        let mut s = SceneHotkeys::new(&hk, &q, &src, &scene, names);
        let desc: Vec<String> = s.ids().iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
        assert_eq!(
            desc,
            ["Passer à la scène", "Afficher 'Webcam'", "Cacher 'Webcam'", "Afficher 'Titre'", "Cacher 'Titre'"]
        );
        // Touches lues dans « hotkeys » de la scène.
        let b = hk.bindings();
        assert!(b.iter().any(|b| b.key == KeyCombination::new(0, Key::F1)));
        assert!(b.iter().any(|b| b.key == KeyCombination::new(modifiers::SHIFT, Key::H)));
        // Passe d'armement (modificateurs stricts), puis F1 puis Maj+H.
        hk.query(|_| false);
        hk.query(|k| k == Key::F1);
        hk.query(|_| false);
        hk.query(|k| k == Key::SHIFT);
        hk.query(|k| k == Key::H || k == Key::SHIFT);
        hk.query(|_| false);
        let got = std::mem::take(&mut *q.lock().unwrap());
        assert_eq!(got, [Action::Select("s1".into()), Action::Visible { scene: "s1".into(), id: 4, visible: false }]);
        // Déjà caché : rien de plus.
        hk.query(|k| k == Key::H || k == Key::SHIFT);
        assert!(q.lock().unwrap().is_empty());
        // Élément retiré, source renommée.
        let mut scene2 = scene.clone();
        scene2.items.retain(|i| i.id == 4);
        s.sync(&src, &scene2, |_| Some("Caméra".to_owned()));
        let desc: Vec<String> = s.ids().iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
        assert_eq!(desc, ["Passer à la scène", "Afficher 'Caméra'", "Cacher 'Caméra'"]);
        let data = s.data();
        assert_eq!(data.get_array("OBSBasic.SelectScene").unwrap().len(), 1);
        drop(s);
        assert!(hk.hotkeys().is_empty());
    }
}

#[cfg(test)]
mod frontend_tests {
    use super::*;
    use obs_hotkey::{Key, KeyCombination};

    #[test]
    fn mode_studio_et_transition_depuis_basic_ini() {
        let ini = Config::parse(
            "[Hotkeys]
OBSBasic.TogglePreviewProgram={\"bindings\":[{\"key\":\"OBS_KEY_F5\"}]}
OBSBasic.Transition={\"bindings\":[{\"key\":\"OBS_KEY_F6\"}]}
",
        );
        let hk = Arc::new(Hotkeys::new(None));
        let q: Queue = Arc::default();
        let f = FrontendHotkeys::new(&hk, &q, false, false, Some(&ini));
        let desc: Vec<String> = f.ids().iter().map(|&i| hk.info(i).unwrap().description.to_string()).collect();
        assert_eq!(
            desc,
            [
                "Commencer le streaming",
                "Arrêter le streaming",
                "Arrêter le streaming (immédiatement)",
                "Démarrer l'enregistrement",
                "Arrêter l'enregistrement",
                "Mettre en pause l'enregistrement",
                "Reprendre l'enregistrement",
                "Fractionner le fichier cible",
                "Ajouter un marqueur de chapitre à l'enregistrement",
                "Ajouter le repère 1",
                "Ajouter le repère 2",
                "Ajouter le repère 3",
                "Ajouter le repère 4",
                "Afficher ou cacher l'affichage en jeu",
                "Démarrer le tampon de relecture",
                "Arrêter le tampon de relecture",
                "Sauvegarder la relecture",
                "Activer le mode studio",
                "Désactiver le mode studio",
                "Transition",
                "Réinitialiser les statistiques",
                "Capture d'écran de la sortie",
                "Capture d'écran de la source sélectionnée"
            ]
        );
        // Caméra virtuelle installée : sa paire suit la sauvegarde de la
        // relecture (`vcamHotkeys`).
        let hk2 = Arc::new(Hotkeys::new(None));
        let f2 = FrontendHotkeys::new(&hk2, &q, false, true, Some(&ini));
        let names: Vec<String> = f2.ids().iter().map(|&i| hk2.info(i).unwrap().name.to_string()).collect();
        let at = names.iter().position(|n| n == "OBSBasic.SaveReplayBuffer").unwrap();
        assert_eq!(names[at + 1..at + 3], ["OBSBasic.StartVirtualCam", "OBSBasic.StopVirtualCam"]);
        drop(f2);
        assert!(hk2.hotkeys().is_empty());
        // L'ancien nom vaut pour les deux membres : F5 alterne.
        let press = |k: Key| {
            hk.query(|_| false);
            hk.query(|x| x == k);
            hk.query(|_| false);
        };
        press(Key::F5);
        press(Key::F6);
        press(Key::F5);
        let got = std::mem::take(&mut *q.lock().unwrap());
        assert_eq!(got, [Action::Studio(true), Action::Transition, Action::Studio(false)]);
        // Écriture : nouveau nom, JSON compact, ancien nom retiré.
        // Après diffusion (2), arrêt immédiat (1), enregistrement (2), pause
        // (2), fractionnement (1), repères (5), affichage en jeu (1) et tampon de relecture (3) :
        // le mode studio (17, 18) puis la transition (19).
        let id = f.ids()[19];
        hk.load_bindings(id, &[KeyCombination::new(0, Key::F7)]);
        let mut out = ini.clone();
        f.save(&mut out, &[f.ids()[17], id]);
        assert_eq!(out.get_string("Hotkeys", "OBSBasic.Transition"), Some(r#"{"bindings":[{"key":"OBS_KEY_F7"}]}"#));
        assert_eq!(
            out.get_string("Hotkeys", "OBSBasic.EnablePreviewProgram"),
            Some(r#"{"bindings":[{"key":"OBS_KEY_F5"}]}"#)
        );
        assert_eq!(out.get_string("Hotkeys", "OBSBasic.TogglePreviewProgram"), None);
        drop(f);
        assert!(hk.hotkeys().is_empty());
    }
}
