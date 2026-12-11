//! Commandes d'enregistrement de la fenêtre principale
//! (`OBSBasic_Recording.cpp`) : démarrer, arrêter (avec la confirmation
//! `WarnBeforeStoppingRecord`), pause, espace disque surveillé chaque
//! seconde (`CheckDiskSpaceRemaining`), message « Enregistrement
//! sauvegardé dans… » et conversion automatique (`AutoRemux`).

use crate::App;
use crate::outputs::{self, Recording};
use eframe::egui;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// `MBYTES_LEFT_STOP_REC`.
pub(crate) const MIN_FREE: u64 = 50 * 1024 * 1024;
/// `Output.RecordNoSpace`.
pub(crate) const NO_SPACE: (&str, &str) =
    ("Espace disque insuffisant", "Il n'y a pas suffisamment d'espace disque pour poursuivre l'enregistrement.");

/// État des commandes d'enregistrement.
#[derive(Default)]
pub(crate) struct RecUi {
    pub rec: Option<Recording>,
    /// Boîte d'erreur : titre et message.
    pub error: Option<(String, String)>,
    /// « Voulez-vous vraiment arrêter l'enregistrement ? »
    pub confirm_stop: bool,
    last_disk: Option<Instant>,
    /// Conversion automatique en cours : fichier visé, résultat.
    remux: Option<(String, Receiver<bool>)>,
    /// Débit d'écriture mesuré chaque seconde (kb/s), et dernier relevé.
    pub kbps: f64,
    mark: Option<(u64, Instant)>,
    /// Dernier fichier écrit (`obs_frontend_get_last_recording`).
    pub last_file: Option<String>,
}

impl RecUi {
    /// Octets écrits, morceaux découpés compris.
    pub fn total_bytes(&self) -> u64 {
        self.rec.as_ref().map_or(0, |r| {
            r.stats.bytes.load(std::sync::atomic::Ordering::Relaxed)
                + r.stats.closed_bytes.load(std::sync::atomic::Ordering::Relaxed)
        })
    }
}

/// Pondération du son des sources de scène vers les sorties.
pub(crate) struct ProgramFade {
    parts: Vec<(std::collections::HashSet<String>, f32)>,
}

impl ProgramFade {
    /// Coefficient d'une source : somme de ceux des scènes qui la
    /// contiennent ; 0 hors du programme.
    pub(crate) fn of(&self, uuid: &str) -> f32 {
        self.parts.iter().filter(|(set, _)| set.contains(uuid)).map(|(_, k)| *k).sum()
    }
}

impl App {
    pub(crate) fn recording_active(&self) -> bool {
        self.rec_ui.rec.is_some()
    }

    /// `RecordActionTriggered`.
    pub(crate) fn record_clicked(&mut self) {
        if self.recording_active() {
            // `WarnBeforeStoppingRecord` de `user.ini`.
            let warn = self
                .dir
                .as_ref()
                .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
                .is_some_and(|c| {
                    c.has_user_value("BasicWindow", "WarnBeforeStoppingRecord")
                        && c.get_bool("BasicWindow", "WarnBeforeStoppingRecord")
                });
            if warn {
                self.rec_ui.confirm_stop = true;
            } else {
                self.stop_recording();
            }
        } else {
            self.start_recording();
        }
    }

    /// `StartRecording` : chemin valide, place sur le disque, sortie
    /// ouverte ; sinon la boîte d'erreur d'OBS.
    pub(crate) fn start_recording(&mut self) {
        // `disableOutputsRef` : rien pendant l'assistant de configuration.
        if self.recording_active() || self.autoconfig.is_some() {
            return;
        }
        let fail = |me: &mut Self, msg: String| {
            log::warn!("Recording failed to start: {msg}");
            me.rec_ui.error = Some(("Impossible de démarrer l'enregistrement".into(), msg));
        };
        let Some(ini) = self.profile_ini() else {
            return fail(self, "aucun profil chargé".into());
        };
        let c = match obs_config::Config::open(&ini, obs_config::OpenType::Existing) {
            Ok(c) => c,
            Err(e) => return fail(self, format!("profil illisible : {e}")),
        };
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        let plan = match outputs::plan(&c, ini.parent().unwrap_or(std::path::Path::new(".")), self.dir.as_deref(), fps)
        {
            Ok(p) => p,
            Err(e) => return fail(self, e),
        };
        // `LowDiskSpace`.
        if let Some(parent) = std::path::Path::new(&plan.spec.url).parent()
            && let Some(d) = crate::disk_of(parent)
            && d.free < MIN_FREE
        {
            self.rec_ui.error = Some((NO_SPACE.0.into(), NO_SPACE.1.into()));
            return;
        }
        // `OBS_FRONTEND_EVENT_RECORDING_STARTING`.
        self.ws_record_state(crate::ws_requests::out_state::STARTING, None);
        let Some(bin) = outputs::bin_dir() else {
            return fail(self, "OBS Studio introuvable : ses DLL FFmpeg servent à encoder".into());
        };
        match Recording::start(plan, &bin) {
            Ok(r) => {
                log::info!("==== Recording Start ===============================================");
                log::info!("Writing file '{}'", r.plan.spec.url);
                let url = r.plan.spec.url.clone();
                self.ws_record_state(crate::ws_requests::out_state::STARTED, Some(&url));
                self.ws_track.files = r.stats.files.lock().map_or(0, |f| f.len()).max(1);
                self.rec_ui.rec = Some(r);
                self.rec_ui.last_disk = Some(Instant::now());
                self.rec_ui.kbps = 0.0;
                self.rec_ui.mark = Some((0, Instant::now()));
            }
            Err(e) => fail(self, e),
        }
    }

    /// `StopRecording` puis `RecordingStop` : message, conversion.
    pub(crate) fn stop_recording(&mut self) {
        let Some(rec) = self.rec_ui.rec.take() else { return };
        // `RecordStopping`.
        self.ws_record_state(crate::ws_requests::out_state::STOPPING, None);
        let first = rec.plan.spec.url.clone();
        let res = match self.video.as_ref() {
            Some(v) => rec.stop(|r, w| v.output_read(r, w)),
            None => rec.stop(|_, _| None),
        };
        log::info!("==== Recording Stop ================================================");
        let path = res.files.last().cloned().unwrap_or(first);
        self.ws_record_state(crate::ws_requests::out_state::STOPPED, Some(&path));
        if let Some(e) = res.error {
            self.rec_ui.error = Some((
                "Erreur d'enregistrement".into(),
                format!("Une erreur non spécifiée s'est produite lors de l'enregistrement.\n\n{e}"),
            ));
            return;
        }
        let Some(last) = res.files.last().cloned() else { return };
        self.rec_ui.last_file = Some(last.clone());
        self.notify(format!("Enregistrement sauvegardé dans '{last}'"));
        if let Some(ext) = res.remux {
            self.auto_remux(&last, &ext);
        }
    }

    /// `AutoRemux` : conversion en tâche de fond, fichier d'origine gardé.
    pub(crate) fn auto_remux(&mut self, input: &str, ext: &str) {
        let Some(bin) = outputs::bin_dir() else { return };
        let p = std::path::Path::new(input);
        let output = p.with_extension(ext).to_string_lossy().into_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let (i, o) = (input.to_owned(), output.clone());
        let spawned = std::thread::Builder::new().name("obs-rs conversion".into()).spawn(move || {
            let ok = obs_platform::remux::remux(&bin, &i, &o, &mut |_| true);
            let _ = tx.send(ok);
        });
        if spawned.is_ok() {
            self.rec_ui.remux = Some((output, rx));
        }
    }

    /// `obs_frontend_recording_split_file` : le morceau en cours se ferme à
    /// la prochaine image, un nouveau fichier commence.
    pub(crate) fn split_recording(&mut self) {
        if let Some(r) = &self.rec_ui.rec
            && r.plan.split.is_some()
        {
            r.split();
        }
    }

    /// `obs_frontend_recording_pause` : rien hors d'un enregistrement
    /// pausable ou si l'état est déjà le bon.
    pub(crate) fn set_record_paused(&mut self, on: bool) {
        if self.rec_ui.rec.as_ref().is_some_and(|r| r.is_paused() != on) {
            self.toggle_pause();
        }
    }

    /// `PauseRecording` / `UnpauseRecording`.
    pub(crate) fn toggle_pause(&mut self) {
        if let Some(r) = self.rec_ui.rec.as_mut()
            && r.plan.pausable
        {
            let on = !r.is_paused();
            r.set_paused(on);
            log::info!("{}", if on { "Recording paused" } else { "Recording unpaused" });
            use crate::ws_requests::out_state::{PAUSED, RESUMED};
            self.ws_record_state(if on { PAUSED } else { RESUMED }, None);
        }
    }

    /// Gain, pistes, décalage et écoute de chaque source vers le bus des
    /// sorties (enregistrement et diffusion).
    pub(crate) fn sync_output_inputs(&self) {
        let bus = crate::mixbus::global();
        let fade = self.program_fade();
        for s in &self.strips {
            let k = if s.global { 1.0 } else { fade.as_ref().map_or(1.0, |f| f.of(&s.uuid)) };
            bus.set_input(
                &s.uuid,
                crate::mixbus::InputCfg {
                    gain: s.fader.mul() * k,
                    solo: s.fader.mul(),
                    mixers: s.props.mixers,
                    to_outputs: true,
                    sync_ns: s.props.sync,
                    monitored: s.props.monitoring,
                },
            );
        }
        // Vidéos des stingers : volume 1 dans toutes les pistes.
        let stingers = self.video.as_ref().map(|v| v.stinger_audio()).unwrap_or_default();
        for (uuid, monitored, _) in &stingers {
            bus.set_input(uuid, crate::mixbus::InputCfg { monitored: *monitored, ..Default::default() });
        }
        let mut keep: std::collections::HashSet<&str> = self.strips.iter().map(|s| s.uuid.as_str()).collect();
        keep.extend(stingers.iter().map(|(u, _, _)| u.as_str()));
        bus.retain(|u| keep.contains(u));
    }

    /// Ce que le programme fait entendre des sources de scène
    /// (`obs_transition_audio_render`) : celles de A, puis pendant une
    /// transition A et B pondérées par `mix_a` et `mix_b` ; une source
    /// présente dans les deux compte deux fois, comme dans libobs.
    fn program_fade(&self) -> Option<ProgramFade> {
        let pa = self.video.as_ref()?.program_audio()?;
        let l = self.loaded.as_ref().ok()?;
        let members = |uuid: &Option<String>| -> std::collections::HashSet<String> {
            uuid.as_ref()
                .and_then(|u| l.source(u))
                .map(|s| l.sources_in_scene(&s.name).into_iter().map(|s| s.uuid.clone()).collect())
                .unwrap_or_default()
        };
        let a = members(&pa.a);
        let mut fade = match pa.b {
            None => ProgramFade { parts: vec![(a, 1.0)] },
            Some((b, ma, mb)) => ProgramFade { parts: vec![(a, ma), (members(&b), mb)] },
        };
        // Canaux des keyers de Downstream Keyer.
        for (k, m) in &pa.keyers {
            fade.parts.push((members(k), *m));
        }
        Some(fade)
    }

    /// Chaque image : image due rendue et relue, erreurs et disque
    /// surveillés.
    pub(crate) fn recording_tick(&mut self, ctx: &egui::Context) {
        if let Some((out, rx)) = &self.rec_ui.remux
            && let Ok(ok) = rx.try_recv()
        {
            let msg = if ok {
                format!("Conversion terminée : « {out} »")
            } else {
                format!("La conversion de l'enregistrement en « {out} » a échoué")
            };
            self.rec_ui.remux = None;
            self.notify(msg);
        }
        if let Some(f) = &self.frontend_hk {
            let r = self.rec_ui.rec.as_ref();
            let st = &f.rec_state;
            st[0].store(r.is_some(), std::sync::atomic::Ordering::SeqCst);
            st[1].store(r.is_some_and(|r| r.plan.pausable), std::sync::atomic::Ordering::SeqCst);
            st[2].store(r.is_some_and(Recording::is_paused), std::sync::atomic::Ordering::SeqCst);
        }
        if self.rec_ui.rec.is_none() {
            return;
        }
        if let (Ok(l), Some(v), Some(r)) = (&self.loaded, self.video.as_mut(), self.rec_ui.rec.as_mut()) {
            if let Some(pts) = r.frame_due() {
                let rows = crate::outputs::nv12_rows(r.plan.spec.video.as_ref(), r.gpu);
                let rb = v.output_frame(
                    l,
                    r.plan.size,
                    r.plan.scale_type,
                    crate::selective::Output::Recording,
                    rows.as_ref(),
                );
                r.push_frame(rb, pts);
            }
            r.flush(|rb, w| v.output_read(rb, w), false);
        }
        // Signal `file_changed` (fractionnement) : `RecordFileChanged`.
        let files = self.rec_ui.rec.as_ref().map(|r| r.stats.files.lock().map(|f| f.clone()).unwrap_or_default());
        if let Some(files) = files
            && files.len() > self.ws_track.files
        {
            self.ws_track.files = files.len();
            if let Some(next) = files.last() {
                self.ws_output("RecordFileChanged", serde_json::json!({"newOutputPath": next}));
            }
        }
        let failed = self.rec_ui.rec.as_ref().is_some_and(Recording::failed);
        if failed {
            self.stop_recording();
            return;
        }
        // Débit (`OBSBasicStats::OutputLabels::Update`), chaque seconde.
        let total = self.rec_ui.total_bytes();
        if let Some((b, t)) = self.rec_ui.mark
            && t.elapsed() >= Duration::from_secs(1)
        {
            self.rec_ui.kbps = total.saturating_sub(b) as f64 * 8.0 / t.elapsed().as_secs_f64() / 1000.0;
            self.rec_ui.mark = Some((total, Instant::now()));
        }
        // `CheckDiskSpaceRemaining`, chaque seconde.
        if self.rec_ui.last_disk.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            self.rec_ui.last_disk = Some(Instant::now());
            let low = self
                .rec_ui
                .rec
                .as_ref()
                .and_then(|r| std::path::Path::new(&r.plan.spec.url).parent().map(std::path::Path::to_path_buf))
                .and_then(|p| crate::disk_of(&p))
                .is_some_and(|d| d.free < MIN_FREE);
            if low {
                self.stop_recording();
                self.rec_ui.error = Some((NO_SPACE.0.into(), NO_SPACE.1.into()));
                return;
            }
        }
        // L'horloge des images ne doit pas attendre l'interface.
        ctx.request_repaint_after(Duration::from_millis(4));
    }

    /// Boîtes de l'enregistrement : erreur, confirmation d'arrêt.
    pub(crate) fn recording_dialogs(&mut self, ctx: &egui::Context) {
        if let Some((title, msg)) = self.rec_ui.error.clone() {
            let mut close = false;
            crate::fenetre::Modal::new(egui::Id::unique("rec-erreur")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                crate::fenetre::heading(ui, title.clone(), 18.0);
                ui.add_space(8.0);
                ui.label(msg.clone());
                ui.add_space(12.0);
                if crate::fenetre::cancel(ui, "OK") {
                    close = true;
                }
            });
            if close {
                self.rec_ui.error = None;
            }
        }
        if self.rec_ui.confirm_stop {
            let mut answer = None;
            crate::fenetre::Modal::new(egui::Id::unique("rec-arret")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                crate::fenetre::heading(ui, "Arrêter l'enregistrement ?", 18.0);
                ui.add_space(8.0);
                ui.label("Êtes-vous certain de vouloir arrêter l'enregistrement ?");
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
                self.rec_ui.confirm_stop = false;
                if yes {
                    self.stop_recording();
                }
            }
        }
    }

    /// Barre d'état : point rouge qui pulse, « REC » et la durée
    /// (`RecordingStarted`, `UpdateRecordTime`), « (en pause) ».
    pub(crate) fn recording_status(&self, ui: &mut egui::Ui) {
        let Some(r) = &self.rec_ui.rec else { return };
        let t = r.elapsed().as_secs();
        let paused = r.is_paused();
        let text = format!(
            "REC {:02}:{:02}:{:02}{}",
            t / 3600,
            (t / 60) % 60,
            t % 60,
            if paused { " (en pause)" } else { "" }
        );
        let mb = (r.stats.bytes.load(std::sync::atomic::Ordering::Relaxed)
            + r.stats.closed_bytes.load(std::sync::atomic::Ordering::Relaxed)) as f64
            / (1024.0 * 1024.0);
        let tip = format!("{} · {:.1} Mo écrits", r.plan.spec.url, mb).replace('.', ",");
        ui.label(egui::RichText::new(text).small().color(crate::theme::PARAGRAPH())).on_hover_text(&tip);
        // Point rouge : pulsation lente pendant l'enregistrement, fixe en
        // pause ou si les animations sont réduites.
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        let pulse = if paused || self.interface.reduce_motion {
            1.0
        } else {
            let s = r.elapsed().as_secs_f32();
            0.55 + 0.45 * (0.5 + 0.5 * (s * std::f32::consts::TAU / 1.6).cos())
        };
        let c = if paused { crate::theme::ICON() } else { egui::Color32::from_rgb(0xD0, 0x2F, 0x2F) };
        ui.painter().circle_filled(rect.center(), 4.0, c.gamma_multiply(pulse));
        resp.on_hover_text(tip);
    }
}
