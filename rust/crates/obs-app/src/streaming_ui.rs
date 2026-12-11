//! Commandes de diffusion de la fenêtre principale (`OBSBasic_Streaming.cpp`,
//! `OBSBasicControls`, `OBSBasicStatusBar`) : questions d'OBS avant de
//! commencer (`NoSourcesConfirmation`, `StreamSettingsConfirmation`,
//! `ConfirmBWTest`, `WarnBeforeStartingStream`) et avant d'arrêter
//! (`WarnBeforeStoppingStream`), préparation hors de l'interface
//! (« Préparation... »), arrêt immédiat quand un délai retient le flux, et
//! barre d'état : durée, paquets perdus, débit, congestion, reconnexion,
//! délai.

use crate::App;
use crate::streaming::{self, PrepError, State, StreamPlan, Streaming};
use eframe::egui;
use egui_phosphor::regular as icon;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// `STREAMING_START`, `STREAMING_STOP`.
const STREAMING_START: &str = "==== Streaming Start ===============================================";
const STREAMING_STOP: &str = "==== Streaming Stop ================================================";
/// `bitrateUpdateSeconds`, `congestionUpdateSeconds`.
const BITRATE_SECS: u32 = 2;
const CONGESTION_SECS: usize = 4;
/// `goodThreshold`, `mediocreThreshold`.
const GOOD: f32 = 0.3333;
const MEDIOCRE: f32 = 0.6667;

/// Question d'OBS en attente d'une réponse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// « Aucune source ».
    NoSources,
    /// « Configuration du Stream manquante » et son message.
    Missing(&'static str),
    /// « Démarrer le test de bande passante ? »
    BwTest,
    /// « Démarrer le stream ? »
    Start,
    /// « Arrêter le stream ? »
    Stop,
    /// Arrêt d'une diffusion YouTube à l'arrêt automatique.
    StopYoutube,
}

/// Question de la vidéo multipiste.
pub(crate) enum MtAsk {
    /// `MultitrackVideoError::warning` : continuer sans elle ?
    Without { name: String, msg: String },
    /// Avertissement du service : continuer quand même ?
    Anyway { msg: String, plan: Box<StreamPlan> },
}

/// État des commandes de diffusion.
#[derive(Default)]
pub(crate) struct StreamUi {
    pub stream: Option<Streaming>,
    /// Boîte d'erreur : titre et message.
    pub error: Option<(String, String)>,
    pub ask: Option<Ask>,
    /// Préparation en cours (`StreamingPreparing`) : plan calculé à part,
    /// l'adresse d'ingestion pouvant venir du réseau.
    pub(crate) preparing: Option<Receiver<Result<StreamPlan, PrepError>>>,
    pub(crate) mt_ask: Option<MtAsk>,
    /// Débit affiché (`UpdateBandwidth`, toutes les deux secondes).
    pub kbps: Option<f64>,
    mark: Option<(u64, Instant)>,
    /// Secondes de direct (barre d'état).
    pub(crate) seconds: u32,
    last_second: Option<Instant>,
    /// Couleur de congestion (`UpdateDroppedFrames`) : 0 excellente à 3
    /// mauvaise ; `None` avant la première mesure.
    pub level: Option<u8>,
    last_congestion: f32,
    congestion: Vec<f32>,
}

/// Nombre de secondes entières restantes (le compte à rebours d'OBS).
fn secs_left(d: Duration) -> u64 {
    d.as_secs() + u64::from(d.subsec_nanos() > 0)
}

impl App {
    pub(crate) fn streaming_active(&self) -> bool {
        self.stream_ui.stream.is_some()
    }

    /// `streamingStarting` : préparation ou connexion pas encore établie.
    fn streaming_starting(&self) -> bool {
        self.stream_ui.preparing.is_some()
            || self
                .stream_ui
                .stream
                .as_ref()
                .is_some_and(|s| s.plan.delay.is_zero() && !s.stopping && !s.stats.was_live.load(Ordering::Acquire))
    }

    /// Booléen de `user.ini` [BasicWindow].
    fn user_flag(&self, key: &str) -> bool {
        self.dir
            .as_ref()
            .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
            .is_some_and(|c| c.has_user_value("BasicWindow", key) && c.get_bool("BasicWindow", key))
    }

    /// `CountVideoSources` : sources (et groupes) qui ont de l'image.
    pub(crate) fn video_source_count(&self) -> usize {
        let Ok(l) = &self.loaded else { return 0 };
        l.sources
            .iter()
            .chain(l.globals.iter().map(|(_, s)| s))
            .filter(|s| s.id == "group" || crate::ws_requests::output_flags(&s.versioned_id) & 1 != 0)
            .count()
    }

    /// `StreamActionTriggered`.
    pub(crate) fn stream_clicked(&mut self) {
        if let Some(s) = &self.stream_ui.stream {
            // Arrêt déjà demandé (fin du délai attendue).
            if s.stopping {
                return;
            }
            if self.youtube_final_stop() {
                self.stream_ui.ask = Some(Ask::StopYoutube);
            } else if self.user_flag("WarnBeforeStoppingStream") {
                self.stream_ui.ask = Some(Ask::Stop);
            } else {
                self.stop_streaming(false);
            }
            return;
        }
        if self.stream_ui.preparing.is_none() {
            self.stream_steps(0);
        }
    }

    /// Questions d'OBS avant de commencer, à partir de l'étape `step` :
    /// sources, réglages du service, confirmation, puis démarrage.
    pub(crate) fn stream_steps(&mut self, mut step: u8) {
        loop {
            match step {
                0 if self.video_source_count() == 0 => {
                    self.stream_ui.ask = Some(Ask::NoSources);
                    return;
                }
                // Diffusion YouTube à choisir (`broadcastFlow`).
                1 if self.youtube_missing() => {
                    self.open_youtube();
                    return;
                }
                1 | 2 => {
                    let check = self.profile_ini().and_then(|ini| {
                        let c = obs_config::Config::open(&ini, obs_config::OpenType::Existing).ok()?;
                        let dir = ini.parent()?.to_path_buf();
                        Some(streaming::precheck(&c, &dir, self.dir.as_deref()))
                    });
                    let (missing, bwtest) = check.unwrap_or((None, false));
                    if step == 1 {
                        if let Some(msg) = missing {
                            self.stream_ui.ask = Some(Ask::Missing(msg));
                            return;
                        }
                    } else if bwtest {
                        self.stream_ui.ask = Some(Ask::BwTest);
                        return;
                    } else if self.user_flag("WarnBeforeStartingStream") {
                        self.stream_ui.ask = Some(Ask::Start);
                        return;
                    }
                }
                // « Passer en direct » : destinations, titre, catégorie.
                3 if self.golive_wanted() => {
                    self.open_golive();
                    return;
                }
                4.. => {
                    self.start_streaming();
                    return;
                }
                _ => {}
            }
            step += 1;
        }
    }

    fn stream_fail(&mut self, msg: String) {
        log::warn!("Stream output failed to start: {msg}");
        self.stream_ui.error = Some(("Impossible de démarrer le streaming".into(), msg));
    }

    /// `StartStreaming` : le plan se calcule à part (« Préparation... »),
    /// puis les encodeurs et la connexion partent.
    pub(crate) fn start_streaming(&mut self) {
        self.prepare_stream(true);
    }

    /// `multitrack` faux : sans la vidéo multipiste, même cochée.
    fn prepare_stream(&mut self, multitrack: bool) {
        // `disableOutputsRef` : rien pendant l'assistant de configuration.
        if self.streaming_active() || self.stream_ui.preparing.is_some() || self.autoconfig.is_some() {
            return;
        }
        let Some(ini) = self.profile_ini() else {
            return self.stream_fail("aucun profil chargé".into());
        };
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        let obs_dir = self.dir.clone();
        let canvases: Vec<(String, (u32, u32))> = self
            .loaded
            .as_ref()
            .map(|l| l.canvases.iter().map(|(c, _)| (c.uuid.clone(), (c.size.width, c.size.height))).collect())
            .unwrap_or_default();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("obs-rs préparation diffusion".into()).spawn(move || {
            let r = obs_config::Config::open(&ini, obs_config::OpenType::Existing)
                .map_err(|e| PrepError::Fail(format!("profil illisible : {e}")))
                .and_then(|c| {
                    let dir = ini.parent().unwrap_or(std::path::Path::new("."));
                    streaming::prepare(&c, dir, obs_dir.as_deref(), fps, &canvases, multitrack)
                });
            let _ = tx.send(r);
        });
        match spawned {
            Ok(_) => self.stream_ui.preparing = Some(rx),
            Err(e) => self.stream_fail(e.to_string()),
        }
    }

    fn launch_stream(&mut self, plan: Result<StreamPlan, PrepError>) {
        use crate::multitrack::Error;
        let mut plan = match plan {
            Ok(p) => p,
            Err(PrepError::Fail(e) | PrepError::Multitrack(_, Error::Critical(e))) => return self.stream_fail(e),
            Err(PrepError::Multitrack(name, Error::Warning(msg))) => {
                log::warn!("Multitrack video: {msg}");
                self.stream_ui.mt_ask = Some(MtAsk::Without { name, msg });
                return;
            }
        };
        if let Some(msg) = plan.multitrack.as_mut().and_then(|m| m.confirm.take()) {
            self.stream_ui.mt_ask = Some(MtAsk::Anyway { msg, plan: Box::new(plan) });
            return;
        }
        let multitrack = plan.multitrack.as_ref().map(|m| m.name.clone());
        let Some(bin) = crate::outputs::bin_dir() else {
            return self.stream_fail("OBS Studio introuvable : ses DLL FFmpeg servent à encoder".into());
        };
        // `OBS_FRONTEND_EVENT_STREAMING_STARTING`.
        self.ws_output_state("StreamStateChanged", crate::ws_requests::out_state::STARTING);
        match Streaming::start(plan, &bin) {
            Ok(s) => {
                log::info!("{STREAMING_START}");
                self.youtube_started();
                self.ws_track.live = false;
                self.ws_track.reconnecting = false;
                // `RecordWhenStreaming`, `ReplayBufferWhileStreaming`.
                let (rec, replay) =
                    (self.user_flag("RecordWhenStreaming"), self.user_flag("ReplayBufferWhileStreaming"));
                log::info!("Streaming to {} ({})", s.plan.service, s.plan.target.protocol);
                for x in &s.extras {
                    if !x.protocol.is_empty() {
                        log::info!("Multistream to {} ({})", x.name, x.protocol);
                    }
                }
                let vplan = (!s.plan.vertical.is_empty()).then(|| s.plan.clone());
                let ui = &mut self.stream_ui;
                ui.stream = Some(s);
                ui.kbps = None;
                ui.mark = Some((0, Instant::now()));
                ui.seconds = 0;
                ui.last_second = Some(Instant::now());
                ui.level = None;
                ui.last_congestion = 0.0;
                ui.congestion.clear();
                if let Some(p) = vplan {
                    self.start_vertical_stream(&p);
                }
                if rec {
                    self.start_recording();
                }
                if replay {
                    self.start_replay();
                }
            }
            Err(e) => match multitrack {
                Some(name) => self.stream_ui.mt_ask = Some(MtAsk::Without { name, msg: e }),
                None => self.stream_fail(e),
            },
        }
    }

    /// `StopStreaming` (`force` : `ForceStopStreaming`). Avant la première
    /// connexion, la tentative est abandonnée.
    pub(crate) fn stop_streaming(&mut self, force: bool) {
        let Some(s) = self.stream_ui.stream.as_mut() else { return };
        let force = force || !s.stats.was_live.load(Ordering::Acquire);
        let first = !s.stopping;
        match self.video.as_ref() {
            Some(v) => s.request_stop(|r, w| v.output_read(r, w), force),
            None => s.request_stop(|_, _| None, force),
        }
        self.stop_vertical_stream(force);
        // `StreamStopping` / `StreamDelayStopping`.
        if first {
            self.youtube_stopped();
            self.ws_output_state("StreamStateChanged", crate::ws_requests::out_state::STOPPING);
        }
        // `KeepRecordingWhenStreamStops`, `KeepReplayBufferStreamStops`.
        if self.user_flag("RecordWhenStreaming") && !self.user_flag("KeepRecordingWhenStreamStops") {
            self.stop_recording();
        }
        if self.user_flag("ReplayBufferWhileStreaming") && !self.user_flag("KeepReplayBufferStreamStops") {
            self.stop_replay();
        }
    }

    /// `StreamingStop` : fils rejoints, erreur montrée.
    fn finish_streaming(&mut self) {
        let Some(s) = self.stream_ui.stream.take() else { return };
        let user_stop = s.stopping;
        let was_live = s.stats.was_live.load(Ordering::Acquire);
        let err = s.join();
        log::info!("{STREAMING_STOP}");
        self.ws_output_state("StreamStateChanged", crate::ws_requests::out_state::STOPPED);
        self.stream_ui.kbps = None;
        // Arrêt demandé pendant la connexion : pas d'échec à signaler.
        if let Some(e) = err
            && (was_live || !user_stop)
        {
            self.stream_ui.error = Some(e);
        }
    }

    /// Chaque image : préparation, image due rendue et relue, mesures.
    pub(crate) fn streaming_tick(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.stream_ui.preparing {
            match rx.try_recv() {
                Ok(r) => {
                    self.stream_ui.preparing = None;
                    self.launch_stream(r);
                }
                Err(TryRecvError::Disconnected) => {
                    self.stream_ui.preparing = None;
                    self.stream_fail(
                        "Le démarrage de la sortie a échoué. Veuillez consulter le journal pour plus de détails."
                            .into(),
                    );
                }
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            }
        }
        if let Some(f) = &self.frontend_hk {
            let st = &f.stream_state;
            st[0].store(self.streaming_active(), Ordering::SeqCst);
            st[1].store(self.streaming_starting(), Ordering::SeqCst);
        }
        let Some(s) = self.stream_ui.stream.as_ref() else { return };
        if s.finished() {
            self.finish_streaming();
            return;
        }
        if let (Ok(l), Some(v), Some(s)) = (&self.loaded, self.video.as_mut(), self.stream_ui.stream.as_mut()) {
            if let Some(pts) = s.frame_due() {
                match s.track_wants(pts) {
                    Some(wants) => {
                        let frames = v.track_frames(l, &s.track_canvases(), &wants, &s.track_rows());
                        s.push_tracks(frames, pts);
                    }
                    None => {
                        let rows = crate::outputs::nv12_rows(s.plan.spec.video.as_ref(), s.gpu.first() == Some(&true));
                        let rb = v.output_frame(
                            l,
                            s.plan.size,
                            s.plan.scale_type,
                            crate::selective::Output::Stream,
                            rows.as_ref(),
                        );
                        s.push_frame(rb, pts);
                    }
                }
            }
            if !s.stopping {
                s.flush(|rb, w| v.output_read(rb, w), false);
            }
        }
        // Multistream : une plateforme qui échoue est signalée une fois ; les
        // autres continuent.
        let mut failed = Vec::new();
        if let Some(s) = self.stream_ui.stream.as_mut() {
            for x in s.extras.iter_mut().filter(|x| !x.reported) {
                if let Some(e) = x.failure() {
                    x.reported = true;
                    failed.push(format!("Multistream : « {} » ne diffuse pas ({e})", x.name));
                }
            }
        }
        for m in failed {
            log::warn!("{m}");
            self.notify(m);
        }
        let Some(st) = self.stream_ui.stream.as_ref().map(|s| s.stats.clone()) else { return };
        // `StreamingStart`, puis signaux `reconnect` / `reconnect_success`.
        if !self.ws_track.live && st.was_live.load(Ordering::Acquire) {
            self.ws_track.live = true;
            self.ws_output_state("StreamStateChanged", crate::ws_requests::out_state::STARTED);
        }
        let down = matches!(st.state(), Some(State::Reconnecting { .. } | State::Retrying { .. }));
        if down && !self.ws_track.reconnecting {
            self.ws_track.reconnecting = true;
            self.ws_output_state("StreamStateChanged", crate::ws_requests::out_state::RECONNECTING);
        }
        if st.reconnected.load(Ordering::Acquire) && self.ws_track.reconnecting {
            self.ws_track.reconnecting = false;
            self.ws_output_state("StreamStateChanged", crate::ws_requests::out_state::RECONNECTED);
        }
        if st.reconnected.swap(false, Ordering::AcqRel) {
            // `ReconnectSuccess`.
            self.stream_ui.level = None;
            self.stream_ui.congestion.clear();
            self.stream_ui.mark = Some((st.bytes.load(Ordering::Relaxed), Instant::now()));
            self.stream_ui.seconds = 0;
            self.notify("Reconnexion réussie");
        }
        // `UpdateStatusBar`, chaque seconde.
        let ui = &mut self.stream_ui;
        if ui.last_second.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            let s = &st;
            ui.last_second = Some(Instant::now());
            let bytes = s.bytes.load(Ordering::Relaxed);
            ui.seconds += 1;
            if ui.seconds >= BITRATE_SECS
                && let Some((b, t)) = ui.mark
            {
                let secs = t.elapsed().as_secs_f64();
                ui.kbps = Some(bytes.saturating_sub(b) as f64 * 8.0 / secs / 1000.0);
                ui.mark = Some((bytes, Instant::now()));
                ui.seconds = 0;
            }
            let disconnected = matches!(s.state(), Some(State::Reconnecting { .. } | State::Retrying { .. }));
            if s.frames.load(Ordering::Relaxed) > 0 {
                let c = *s.congestion.lock().unwrap_or_else(|e| e.into_inner());
                let avg = ((c + ui.last_congestion) * 0.5).max(c).min(1.0);
                ui.last_congestion = c;
                if disconnected {
                    ui.congestion.clear();
                } else {
                    let mut update = ui.level.is_none();
                    let mut over = avg;
                    if ui.congestion.len() >= CONGESTION_SECS {
                        over = ui.congestion.iter().sum::<f32>() / ui.congestion.len() as f32;
                        ui.congestion.clear();
                        update = true;
                    } else {
                        ui.congestion.push(avg);
                    }
                    if update {
                        ui.level = Some(if over <= f32::EPSILON {
                            0
                        } else if over <= GOOD {
                            1
                        } else if over <= MEDIOCRE {
                            2
                        } else {
                            3
                        });
                    }
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(4));
    }

    /// Bouton « Commencer le streaming » du dock Commandes, avec ses états
    /// (`OBSBasicControls::Streaming*`) ; un délai lui donne le menu
    /// démarrer / arrêter / arrêter immédiatement.
    pub(crate) fn stream_button(&mut self, ui: &mut egui::Ui, size: egui::Vec2) {
        use crate::widgets::{Tone, command, named};
        let preparing = self.stream_ui.preparing.is_some();
        let (label, enabled, active, menu) = match &self.stream_ui.stream {
            None if preparing => ("Préparation...", false, false, false),
            None => ("Commencer le streaming", true, false, false),
            Some(s) => {
                let delay = !s.plan.delay.is_zero();
                let live = s.stats.was_live.load(Ordering::Acquire);
                if s.stopping {
                    if delay {
                        ("Commencer le streaming", true, false, true)
                    } else {
                        ("Arrêt du stream...", true, true, false)
                    }
                } else if delay || live {
                    ("Arrêter le streaming", true, true, delay)
                } else {
                    ("Connexion en cours...", false, false, false)
                }
            }
        };
        let b = command(ui, label, icon::BROADCAST, if active { Tone::Live } else { Tone::Go });
        let resp = named(ui.add_enabled(enabled, b.min_size(size)), label);
        if !menu {
            if resp.clicked() {
                self.stream_clicked();
            }
            return;
        }
        let stopping = self.stream_ui.stream.as_ref().is_some_and(|s| s.stopping);
        let mut pick = None;
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(size.x);
            if stopping {
                if ui.button("Commencer le streaming").clicked() {
                    pick = Some(0);
                }
            } else if ui.button("Arrêter le streaming").clicked() {
                pick = Some(1);
            }
            if ui.button("Arrêter le streaming (immédiatement)").clicked() {
                pick = Some(2);
            }
        });
        match pick {
            // `StartStreaming` ne fait rien tant que la sortie est active.
            Some(0) => self.start_streaming(),
            Some(1) => self.stream_clicked(),
            Some(2) => self.stop_streaming(true),
            _ => {}
        }
    }

    /// Boîtes de la diffusion : erreur et questions.
    pub(crate) fn streaming_dialogs(&mut self, ctx: &egui::Context) {
        if let Some((title, msg)) = self.stream_ui.error.clone() {
            let mut close = false;
            crate::fenetre::Modal::new(egui::Id::unique("diffusion-erreur")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                crate::fenetre::heading(ui, title.clone(), 18.0);
                ui.add_space(8.0);
                ui.label(msg.clone());
                ui.add_space(12.0);
                if crate::fenetre::cancel(ui, "OK") {
                    close = true;
                }
            });
            if close {
                self.stream_ui.error = None;
            }
            return;
        }
        if self.multitrack_dialog(ctx) {
            return;
        }
        let Some(ask) = self.stream_ui.ask else { return };
        let (title, text, yes, no) = match ask {
            Ask::NoSources => (
                "Aucune source",
                "Il semble que vous n'ayez pas ajouté de source vidéo pour le moment, vous aurez donc un écran noir. \
                 Êtes-vous sûr de vouloir continuer ?\n\nVous pouvez à tout moment ajouter des sources en cliquant \
                 sur l'icone + en bas du cadre Sources de la fenêtre principale.",
                "Oui",
                "Non",
            ),
            Ask::Missing(msg) => ("Configuration du Stream manquante", msg, "Ouvrir les paramètres", "Annuler"),
            Ask::BwTest => (
                "Démarrer le test de bande passante ?",
                "Vous avez configuré OBS en mode \"test de bande passante\". Ce mode permet de tester le réseau sans \
                 que votre chaîne ne soit en direct. Une fois que vous aurez effectué les tests, vous devrez le \
                 désactiver afin que les spectateurs puissent voir votre stream.\n\nVoulez-vous continuer ?",
                "Oui",
                "Non",
            ),
            Ask::Start => ("Démarrer le stream ?", "Êtes-vous sûr de vouloir démarrer le stream ?", "Oui", "Non"),
            Ask::Stop => ("Arrêter le stream ?", "Êtes-vous sûr de vouloir arrêter le stream ?", "Oui", "Non"),
            Ask::StopYoutube => ("Arrêter le stream ?", crate::youtube::FINAL_STOP, "Oui", "Non"),
        };
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique("diffusion-question")).show(ctx, |ui| {
            ui.set_max_width(440.0);
            crate::fenetre::heading(ui, title, 18.0);
            ui.add_space(8.0);
            ui.label(text);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button(yes).clicked() {
                    answer = Some(true);
                }
                if crate::fenetre::cancel(ui, no) {
                    answer = Some(false);
                }
            });
        });
        let Some(yes) = answer else { return };
        self.stream_ui.ask = None;
        if !yes {
            return;
        }
        match ask {
            Ask::NoSources => self.stream_steps(1),
            Ask::Missing(_) => self.page = crate::Page::Settings,
            Ask::BwTest | Ask::Start => self.stream_steps(3),
            Ask::Stop | Ask::StopYoutube => self.stop_streaming(false),
        }
    }

    /// Questions de la vidéo multipiste ; vrai si l'une est ouverte.
    fn multitrack_dialog(&mut self, ctx: &egui::Context) -> bool {
        let (title, text) = match &self.stream_ui.mt_ask {
            None => return false,
            Some(MtAsk::Without { name, msg }) => (
                "Impossible de démarrer le streaming",
                format!("{msg}\n\nÊtes vous certain de vouloir continuer le flux sans {name}?"),
            ),
            Some(MtAsk::Anyway { msg, .. }) => ("Avertissement", format!("{msg}\n\nVoulez vous continuer le flux?")),
        };
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique("diffusion-multipiste")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            crate::fenetre::heading(ui, title, 18.0);
            ui.add_space(8.0);
            ui.label(&text);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Oui").clicked() {
                    answer = Some(true);
                }
                if crate::fenetre::cancel(ui, "Non") {
                    answer = Some(false);
                }
            });
        });
        let Some(yes) = answer else { return true };
        match self.stream_ui.mt_ask.take() {
            Some(MtAsk::Without { .. }) if yes => self.prepare_stream(false),
            Some(MtAsk::Anyway { plan, .. }) if yes => self.launch_stream(Ok(*plan)),
            _ => {}
        }
        true
    }

    /// Barre d'état : délai, reconnexion, paquets perdus, durée, débit et
    /// couleur de congestion.
    pub(crate) fn streaming_status(&self, ui: &mut egui::Ui) {
        use crate::theme::{ICON, PARAGRAPH};
        let Some(s) = &self.stream_ui.stream else { return };
        let small = |ui: &mut egui::Ui, t: String| ui.label(egui::RichText::new(t).small().color(PARAGRAPH()));
        // Placé de droite à gauche : débit, durée, état, puis messages.
        if let Some(k) = self.stream_ui.kbps {
            small(ui, format!("{k:.0} kbps"));
            ui.add_space(10.0);
        }
        let t = s.elapsed().as_secs();
        let state = s.stats.state();
        let disconnected = matches!(state, Some(State::Reconnecting { .. } | State::Retrying { .. }));
        small(ui, format!("{:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60));
        let live = s.stats.was_live.load(Ordering::Acquire) && !disconnected;
        let tip = format!("Diffusion vers {} ({})", s.plan.service, s.plan.target.protocol);
        // En direct : rouge qui pulse lentement, comme le point de
        // l'enregistrement (fixe si les animations sont réduites).
        let pulse = if self.interface.reduce_motion {
            1.0
        } else {
            let t = s.elapsed().as_secs_f32();
            0.55 + 0.45 * (0.5 + 0.5 * (t * std::f32::consts::TAU / 1.6).cos())
        };
        let c = if live { egui::Color32::from_rgb(0xD0, 0x2F, 0x2F).gamma_multiply(pulse) } else { ICON() };
        ui.label(egui::RichText::new(icon::BROADCAST).font(egui::FontId::proportional(13.0)).color(c))
            .on_hover_text(&tip);
        // Carré de congestion (`network-*.svg`).
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        let c = if disconnected {
            ICON()
        } else {
            match self.stream_ui.level {
                Some(0) => egui::Color32::from_rgb(0x2E, 0xB8, 0x4A),
                Some(1) => egui::Color32::from_rgb(0xA6, 0xC6, 0x2B),
                Some(2) => egui::Color32::from_rgb(0xE8, 0x9A, 0x1E),
                Some(_) => egui::Color32::from_rgb(0xD0, 0x2F, 0x2F),
                None => ICON(),
            }
        };
        ui.painter().rect_filled(rect.shrink(1.0), 2.0, c);
        resp.on_hover_text("Qualité de la connexion");
        // Multistream : une pastille par plateforme de plus.
        for x in s.extras.iter().rev() {
            let (c, what) = match (x.failure(), x.stats.state()) {
                (Some(e), _) => (egui::Color32::from_rgb(0xD0, 0x2F, 0x2F), format!("échec : {e}")),
                (None, Some(State::Live)) => (egui::Color32::from_rgb(0x2E, 0xB8, 0x4A), "en direct".to_owned()),
                (None, Some(State::Reconnecting { attempt, .. } | State::Retrying { attempt })) => {
                    (egui::Color32::from_rgb(0xE8, 0x9A, 0x1E), format!("reconnexion (tentative n° {attempt})"))
                }
                (None, _) => (ICON(), "connexion...".to_owned()),
            };
            ui.add_space(8.0);
            let r = ui.label(egui::RichText::new(&x.name).small().color(PARAGRAPH()));
            let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.5, c);
            let proto = if x.protocol.is_empty() { String::new() } else { format!(" ({})", x.protocol) };
            r.on_hover_text(format!("Multistream vers {}{proto} : {what}", x.name));
        }
        // `UpdateDroppedFrames` : seulement une fois des images envoyées.
        let total = s.stats.frames.load(Ordering::Relaxed);
        if total > 0 {
            ui.add_space(10.0);
            let dropped = s.stats.dropped.load(Ordering::Relaxed);
            let pct = dropped as f64 / total as f64 * 100.0;
            small(ui, format!("Paquets perdus (réseau) : {dropped} ({pct:.1}%)").replace('.', ","));
        }
        // Reconnexion (`UpdateStreamTime`).
        match state {
            Some(State::Reconnecting { attempt, at }) => {
                ui.add_space(10.0);
                let left = secs_left(at.saturating_duration_since(Instant::now()));
                small(ui, format!("Déconnecté, reconnexion dans {left} seconde(s) (tentative n° {attempt})"));
            }
            Some(State::Retrying { attempt }) => {
                ui.add_space(10.0);
                small(ui, format!("Tentative de reconnexion... (tentative n° {attempt})"));
            }
            _ => {}
        }
        // `UpdateDelayMsg`.
        if !s.plan.delay.is_zero() {
            ui.add_space(10.0);
            let starting = s.starting_in().map(secs_left).filter(|&n| n > 0);
            let stopping = s.stopping_in().map(secs_left).filter(|&n| n > 0);
            let msg = match (stopping, starting) {
                (None, Some(a)) => format!("Retard (commence dans {a} s)"),
                (Some(o), None) => format!("Retard (s'arrête dans {o} s)"),
                (Some(o), Some(a)) => format!("Retard (s'arrête dans {o} s, commence dans {a} s)"),
                (None, None) => format!("Retard ({} s)", s.plan.delay.as_secs()),
            };
            small(ui, msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compte_a_rebours() {
        assert_eq!(secs_left(Duration::from_millis(0)), 0);
        assert_eq!(secs_left(Duration::from_millis(1)), 1);
        assert_eq!(secs_left(Duration::from_millis(2000)), 2);
        assert_eq!(secs_left(Duration::from_millis(2001)), 3);
    }
}
