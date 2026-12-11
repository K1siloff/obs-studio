//! Commandes du tampon de relecture (`OBSBasic_ReplayBuffer.cpp`,
//! `OBSBasicControls`) : bouton « Démarrer le tampon de relecture » du dock
//! Commandes quand le profil en a un, bouton « Sauvegarder la relecture »
//! à côté pendant qu'il tourne, message « Tampon de relecture sauvegardé
//! dans… » et conversion automatique (`AutoRemux`) du fichier écrit.

use crate::App;
use crate::replay::{self, ReplayBuffer};
use eframe::egui;
use egui_phosphor::regular as icon;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// `REPLAY_BUFFER_START`, `REPLAY_BUFFER_STOP`.
const REPLAY_START: &str = "==== Replay Buffer Start ===========================================";
const REPLAY_STOP: &str = "==== Replay Buffer Stop ============================================";

/// État des commandes du tampon.
#[derive(Default)]
pub(crate) struct ReplayUi {
    pub rb: Option<ReplayBuffer>,
    /// Boîte d'erreur : titre et message.
    pub error: Option<(String, String)>,
    /// « Aucune source » avant de démarrer.
    pub ask_sources: bool,
    /// Dernier fichier écrit (`lastReplay`).
    pub last: Option<String>,
}

impl App {
    /// Le gestionnaire de sorties a un tampon (`outputHandler->replayBuffer`).
    pub(crate) fn replay_available(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| p.replay_buffer)
    }

    pub(crate) fn replay_active(&self) -> bool {
        self.replay_ui.rb.is_some()
    }

    /// `ReplayBufferActionTriggered`.
    pub(crate) fn replay_clicked(&mut self) {
        if self.replay_active() { self.stop_replay() } else { self.start_replay() }
    }

    /// `StartReplayBuffer` : `NoSourcesConfirmation`, chemin, place libre.
    pub(crate) fn start_replay(&mut self) {
        if !self.replay_available() || self.replay_active() || self.autoconfig.is_some() {
            return;
        }
        if self.video_source_count() == 0 {
            self.replay_ui.ask_sources = true;
            return;
        }
        self.start_replay_checked();
    }

    fn start_replay_checked(&mut self) {
        let fail = |me: &mut Self, title: &str, msg: String| {
            log::warn!("Replay buffer failed to start: {msg}");
            me.replay_ui.error = Some((title.to_owned(), msg));
        };
        const FAILED: &str = "Impossible de démarrer le tampon de relecture";
        let Some(ini) = self.profile_ini() else { return };
        let c = match obs_config::Config::open(&ini, obs_config::OpenType::Existing) {
            Ok(c) => c,
            Err(e) => return fail(self, FAILED, format!("profil illisible : {e}")),
        };
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        let dir = ini.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
        let plan = match replay::plan(&c, &dir, self.dir.as_deref(), fps) {
            Ok(Some(p)) => p,
            Ok(None) => return,
            // `OutputPathInvalidMessage`.
            Err(e) if e == crate::outputs::bad_path() => return fail(self, "Chemin d'accès au fichier incorrect", e),
            Err(e) => return fail(self, FAILED, e),
        };
        // `LowDiskSpace`.
        if let Some(d) = crate::disk_of(std::path::Path::new(&plan.dir))
            && d.free < crate::recording_ui::MIN_FREE
        {
            let (t, m) = crate::recording_ui::NO_SPACE;
            self.replay_ui.error = Some((t.into(), m.into()));
            return;
        }
        // `OBS_FRONTEND_EVENT_REPLAY_BUFFER_STARTING`.
        self.ws_output_state("ReplayBufferStateChanged", crate::ws_requests::out_state::STARTING);
        let Some(bin) = replay::bin_dir() else {
            return fail(self, FAILED, "OBS Studio introuvable : ses DLL FFmpeg servent à encoder".into());
        };
        match ReplayBuffer::start(plan, &bin) {
            Ok(rb) => {
                log::info!("{REPLAY_START}");
                self.ws_output_state("ReplayBufferStateChanged", crate::ws_requests::out_state::STARTED);
                self.replay_ui.rb = Some(rb);
            }
            Err(e) => fail(self, FAILED, e),
        }
    }

    /// `StopReplayBuffer` puis `ReplayBufferStop`.
    pub(crate) fn stop_replay(&mut self) {
        let Some(rb) = self.replay_ui.rb.take() else { return };
        self.ws_output_state("ReplayBufferStateChanged", crate::ws_requests::out_state::STOPPING);
        let (stats, plan) = (rb.stats.clone(), rb.plan.clone());
        let err = rb.stop();
        log::info!("{REPLAY_STOP}");
        // Fichiers écrits juste avant l'arrêt.
        let saved = std::mem::take(&mut *stats.saved.lock().unwrap_or_else(|e| e.into_inner()));
        for path in saved {
            self.announce_replay(&path, &plan);
        }
        self.ws_output_state("ReplayBufferStateChanged", crate::ws_requests::out_state::STOPPED);
        if let Some(e) = err {
            self.replay_ui.error = Some((
                "Erreur d'enregistrement".into(),
                format!("Une erreur non spécifiée s'est produite lors de l'enregistrement.\n\n{e}"),
            ));
        }
    }

    /// `ReplayBufferSave`.
    pub(crate) fn save_replay(&mut self) {
        if let Some(rb) = &self.replay_ui.rb {
            rb.save();
        }
    }

    /// `ReplayBufferSaved` : message, puis conversion du fichier écrit.
    fn announce_replay(&mut self, path: &str, p: &replay::ReplayPlan) {
        self.notify(format!("Tampon de relecture sauvegardé dans '{path}'"));
        self.replay_ui.last = Some(path.to_owned());
        // Le clip rejoint les moments forts.
        self.highlights.add(path);
        // `OBS_FRONTEND_EVENT_REPLAY_BUFFER_SAVED`.
        self.ws_output("ReplayBufferSaved", serde_json::json!({"savedReplayPath": path}));
        // `AutoRemux` : conteneur gardé pour un fMP4 / fMOV, MOV pour
        // ProRes, MP4 sinon ; rien si le fichier est déjà le résultat.
        let auto =
            self.profile_ini().and_then(|ini| obs_config::Config::open(&ini, obs_config::OpenType::Existing).ok());
        let on = auto
            .as_ref()
            .is_none_or(|c| c.get_string("Video", "AutoRemux").is_none() || c.get_bool("Video", "AutoRemux"));
        let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !on || ext == "avi" {
            return;
        }
        let fragmented = p.muxer.contains("frag_keyframe");
        let prores = p.rec.spec.video.as_ref().is_some_and(|v| v.codec.starts_with("prores"));
        let target = if fragmented {
            format!("remuxed.{ext}")
        } else if prores {
            "mov".to_owned()
        } else {
            "mp4".to_owned()
        };
        if target != ext {
            self.auto_remux(path, &target);
        }
    }

    /// Chaque image : image due rendue et relue, fichiers écrits annoncés.
    pub(crate) fn replay_tick(&mut self, ctx: &egui::Context) {
        if let Some(f) = &self.frontend_hk {
            f.replay_state.store(self.replay_active(), Ordering::SeqCst);
        }
        let Some(rb) = self.replay_ui.rb.as_ref() else { return };
        if rb.finished() {
            self.stop_replay();
            return;
        }
        let saved = std::mem::take(&mut *rb.stats.saved.lock().unwrap_or_else(|e| e.into_inner()));
        if !saved.is_empty() {
            let plan = rb.plan.clone();
            for path in saved {
                self.announce_replay(&path, &plan);
            }
        }
        if let (Ok(l), Some(v), Some(rb)) = (&self.loaded, self.video.as_mut(), self.replay_ui.rb.as_mut()) {
            if let Some(pts) = rb.frame_due() {
                let rows = crate::outputs::nv12_rows(rb.plan.rec.spec.video.as_ref(), rb.gpu);
                let r = v.output_frame(
                    l,
                    rb.plan.rec.size,
                    rb.plan.rec.scale_type,
                    crate::selective::Output::Recording,
                    rows.as_ref(),
                );
                rb.push_frame(r, pts);
            }
            rb.flush(|r, w| v.output_read(r, w), false);
        }
        ctx.request_repaint_after(Duration::from_millis(4));
    }

    /// Boîtes du tampon : erreur, « Aucune source ».
    pub(crate) fn replay_dialogs(&mut self, ctx: &egui::Context) {
        if let Some((title, msg)) = self.replay_ui.error.clone() {
            let mut close = false;
            crate::fenetre::Modal::new(egui::Id::unique("relecture-erreur")).show(ctx, |ui| {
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
                self.replay_ui.error = None;
            }
            return;
        }
        if !self.replay_ui.ask_sources {
            return;
        }
        let mut answer = None;
        crate::fenetre::Modal::new(egui::Id::unique("relecture-sources")).show(ctx, |ui| {
            ui.set_max_width(440.0);
            crate::fenetre::heading(ui, "Aucune source", 18.0);
            ui.add_space(8.0);
            ui.label(
                "Il semble que vous n'ayez pas ajouté de source vidéo pour le moment, vous aurez donc un écran noir. \
                 Êtes-vous sûr de vouloir continuer ?\n\nVous pouvez à tout moment ajouter des sources en cliquant \
                 sur l'icone + en bas du cadre Sources de la fenêtre principale.",
            );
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
        if let Some(yes) = answer {
            self.replay_ui.ask_sources = false;
            if yes {
                self.start_replay_checked();
            }
        }
    }

    /// Rangée du dock Commandes : le bouton du tampon, et « Sauvegarder la
    /// relecture » collé à droite pendant qu'il tourne.
    pub(crate) fn replay_row(&mut self, ui: &mut egui::Ui, size: egui::Vec2) {
        use crate::widgets::{Tone, command, named};
        if !self.replay_available() && !self.replay_active() {
            return;
        }
        let active = self.replay_active();
        let (row, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let save_w = if active { 32.0 } else { 0.0 };
        let gap = if active { 4.0 } else { 0.0 };
        let main = egui::Rect::from_min_size(row.min, egui::vec2(row.width() - save_w - gap, row.height()));
        let label = if active { "Arrêter le tampon de relecture" } else { "Démarrer le tampon de relecture" };
        let b = command(ui, label, icon::CLOCK_COUNTER_CLOCKWISE, if active { Tone::On } else { Tone::Idle });
        if named(ui.put(main, b), label).on_hover_text(label).clicked() {
            self.replay_clicked();
        }
        if active {
            let sr =
                egui::Rect::from_min_size(egui::pos2(main.right() + gap, row.top()), egui::vec2(save_w, row.height()));
            let busy = self.replay_ui.rb.as_ref().is_some_and(|r| r.stats.muxing.load(Ordering::Acquire));
            let resp = ui.put(sr, egui::Button::new(icon::FLOPPY_DISK)).on_hover_text(if busy {
                "Écriture de la relecture en cours"
            } else {
                "Sauvegarder la relecture"
            });
            if resp.clicked() {
                self.save_replay();
            }
        }
    }
}
