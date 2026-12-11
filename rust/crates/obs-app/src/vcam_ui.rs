//! Commandes de la caméra virtuelle (`OBSBasic_VirtualCam.cpp`,
//! `OBSBasicControls`, `OBSBasicVCamConfig`) : bouton « Démarrer la
//! caméra virtuelle » et sa roue de réglages dans le dock Commandes quand
//! le filtre DirectShow d'OBS est installé, fenêtre « Caméra virtuelle »
//! (type de sortie, sélection), redémarrage quand le type passe du
//! programme à une vue ou l'inverse.

use crate::App;
use crate::vcam::{VCamConfig, VCamType, VirtualCam};
use crate::video::ViewSrc;
use eframe::egui;
use egui_phosphor::regular as icon;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// `VIRTUAL_CAM_START`, `VIRTUAL_CAM_STOP`.
const VCAM_START: &str = "==== Virtual Camera Start ==========================================";
const VCAM_STOP: &str = "==== Virtual Camera Stop ===========================================";

/// Fenêtre « Caméra virtuelle » ouverte.
#[derive(Clone)]
pub(crate) struct VcamDialog {
    /// Type affiché.
    pub kind: VCamType,
    /// Sélection de la deuxième liste (scène ou source).
    pub selection: String,
    /// Type de la sortie en cours (`activeType`).
    active_type: VCamType,
    active: bool,
    /// Réglages au moment de l'ouverture (`config`).
    config: VCamConfig,
}

/// État des commandes de la caméra virtuelle.
#[derive(Default)]
pub(crate) struct VcamUi {
    pub cam: Option<VirtualCam>,
    pub error: Option<(String, String)>,
    pub ask_sources: bool,
    pub dialog: Option<VcamDialog>,
    /// `restartingVCam` : redémarrage dû 100 ms après l'arrêt.
    pub restart_at: Option<Instant>,
}

impl App {
    /// `vcamEnabled`.
    pub(crate) fn vcam_enabled(&self) -> bool {
        crate::vcam::enabled()
    }

    pub(crate) fn vcam_active(&self) -> bool {
        self.vcam_ui.cam.is_some()
    }

    /// `vcamConfig` : rangé dans la collection.
    pub(crate) fn vcam_config(&self) -> VCamConfig {
        self.doc.as_ref().map(|d| VCamConfig::load(&d.coll.data)).unwrap_or_default()
    }

    fn set_vcam_config(&mut self, c: &VCamConfig) {
        if let Some(d) = self.doc.as_mut() {
            d.set_vcam(c.to_data());
        }
    }

    /// `SaveProject`.
    fn vcam_save_project(&mut self) {
        if let Some(d) = self.doc.as_mut() {
            d.save_now();
        }
    }

    /// `VirtualCamActionTriggered`.
    pub(crate) fn vcam_clicked(&mut self) {
        if self.vcam_active() {
            self.stop_vcam();
        } else if self.video_source_count() == 0 {
            self.vcam_ui.ask_sources = true;
        } else {
            self.start_vcam();
        }
    }

    /// `StartVirtualCam` puis `BasicOutputHandler::StartVirtualCam`.
    pub(crate) fn start_vcam(&mut self) {
        if !self.vcam_enabled() || self.vcam_active() || self.autoconfig.is_some() {
            return;
        }
        self.vcam_save_project();
        let config = self.vcam_config();
        let canvas = self.profile_ini().and_then(|ini| {
            let c = obs_config::Config::open(&ini, obs_config::OpenType::Existing).ok()?;
            let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
            crate::outputs::Canvas::load(&c, fps).ok()
        });
        let cam = canvas.and_then(|c| VirtualCam::start(&c));
        match cam {
            Some(cam) => {
                self.vcam_ui.cam = Some(cam);
                // `OnVirtualCamStart`.
                self.ws_output_state("VirtualcamStateChanged", crate::ws_requests::out_state::STARTED);
                log::info!("{VCAM_START}");
            }
            None => {
                self.vcam_ui.error = Some((
                    "Échec du démarrage de la caméra virtuelle".into(),
                    "Le démarrage de la sortie a échoué. Veuillez consulter le journal pour plus de détails.\n\n\
                     Remarque : si vous utilisez les encodeurs NVENC ou AMD, assurez-vous que vos pilotes vidéo \
                     soient à jour."
                        .into(),
                ));
            }
        }
        config.log(true);
    }

    /// `StopVirtualCam` puis `OnVirtualCamStop`.
    pub(crate) fn stop_vcam(&mut self) {
        if !self.vcam_enabled() {
            return;
        }
        self.vcam_save_project();
        let Some(cam) = self.vcam_ui.cam.take() else { return };
        log::info!("Virtual output stopping");
        cam.stop();
        self.ws_output_state("VirtualcamStateChanged", crate::ws_requests::out_state::STOPPED);
        log::info!("{VCAM_STOP}");
    }

    /// Ce que la vue montre (`UpdateVirtualCamOutputSource`).
    fn vcam_view(&self, c: &VCamConfig) -> ViewSrc {
        let Ok(l) = &self.loaded else { return ViewSrc::Empty };
        match c.kind {
            VCamType::Program | VCamType::Invalid => ViewSrc::Program,
            VCamType::Preview => l.scene(&self.scene).map_or(ViewSrc::Empty, |(s, _)| ViewSrc::Scene(s.uuid.clone())),
            VCamType::Scene => l.scene(&c.scene).map_or(ViewSrc::Empty, |(s, _)| ViewSrc::Scene(s.uuid.clone())),
            // `obs_get_source_by_name` : entrées et groupes, puis scènes.
            VCamType::Source => match l.sources.iter().find(|s| s.name == c.source) {
                Some(s) => ViewSrc::Source(s.uuid.clone()),
                None => l.scene(&c.source).map_or(ViewSrc::Empty, |(s, _)| ViewSrc::Scene(s.uuid.clone())),
            },
        }
    }

    /// Chaque image : image due rendue, relue et confiée à la file ;
    /// redémarrage différé.
    pub(crate) fn vcam_tick(&mut self, ctx: &egui::Context) {
        if let Some(f) = &self.frontend_hk {
            f.vcam_state.store(self.vcam_active(), Ordering::SeqCst);
        }
        // `RestartingVirtualCam`.
        if self.vcam_ui.restart_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(100)) {
            self.vcam_ui.restart_at = None;
            self.start_vcam();
        } else if self.vcam_ui.restart_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        if self.vcam_ui.cam.is_none() {
            return;
        }
        let config = self.vcam_config();
        let view = self.vcam_view(&config);
        if let (Ok(l), Some(v), Some(cam)) = (&self.loaded, self.video.as_mut(), self.vcam_ui.cam.as_mut()) {
            if let Some(pts) = cam.frame_due() {
                let r = v.vcam_frame(
                    l,
                    &view,
                    cam.size,
                    cam.scale_type,
                    Some(&crate::video::Yuv { rows: cam.rows, gpu: false }),
                );
                cam.push_frame(r, pts);
            }
            cam.flush(|r, w| v.output_bytes(r, w), false);
        }
        ctx.request_repaint_after(Duration::from_millis(4));
    }

    /// `OpenVirtualCamConfig`.
    pub(crate) fn open_vcam_config(&mut self) {
        let config = self.vcam_config();
        let active = self.vcam_active();
        let mut d =
            VcamDialog { kind: config.kind, selection: String::new(), active_type: config.kind, active, config };
        d.selection = self.vcam_default_selection(&d, d.kind);
        self.vcam_ui.dialog = Some(d);
    }

    /// Scènes dans l'ordre de la liste (`obs_frontend_get_scene_names`).
    fn vcam_scene_names(&self) -> Vec<String> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        l.order.clone()
    }

    /// Sources ayant une image, par ordre alphabétique (`obs_enum_sources` :
    /// entrées et groupes).
    fn vcam_source_names(&self) -> Vec<String> {
        let Ok(l) = &self.loaded else { return Vec::new() };
        let mut v: Vec<String> = l
            .sources
            .iter()
            .filter(|s| !s.is_scene() && crate::item_render::has_video(&s.id))
            .map(|s| s.name.clone())
            .collect();
        v.sort();
        v
    }

    /// `OutputTypeChanged` : élément choisi de la nouvelle liste (celui
    /// des réglages, sinon le premier).
    fn vcam_default_selection(&self, d: &VcamDialog, kind: VCamType) -> String {
        let (list, want) = match kind {
            VCamType::Scene => (self.vcam_scene_names(), &d.config.scene),
            VCamType::Source => (self.vcam_source_names(), &d.config.source),
            _ => return String::new(),
        };
        if list.contains(want) { want.clone() } else { list.first().cloned().unwrap_or_default() }
    }

    /// `UpdateConfig` puis `UpdateVirtualCamConfig` ou `RestartVirtualCam`.
    fn vcam_accept(&mut self, d: VcamDialog) {
        let mut config = d.config.clone();
        match d.kind {
            VCamType::Program | VCamType::Preview => {}
            VCamType::Scene => config.scene = d.selection.clone(),
            VCamType::Source => config.source = d.selection.clone(),
            VCamType::Invalid => return,
        }
        config.kind = d.kind;
        let restart = d.active && ((d.active_type == VCamType::Program) != (d.kind == VCamType::Program));
        if restart {
            self.stop_vcam();
            self.set_vcam_config(&config);
            self.vcam_ui.restart_at = Some(Instant::now());
        } else {
            self.set_vcam_config(&config);
            config.log(false);
        }
    }

    /// Boîtes de la caméra virtuelle : erreur, « Aucune source »,
    /// réglages.
    pub(crate) fn vcam_dialogs(&mut self, ctx: &egui::Context) {
        if let Some((title, msg)) = self.vcam_ui.error.clone() {
            let mut close = false;
            crate::fenetre::Modal::new(egui::Id::unique("vcam-erreur")).show(ctx, |ui| {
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
                self.vcam_ui.error = None;
            }
            return;
        }
        if self.vcam_ui.ask_sources {
            let mut answer = None;
            crate::fenetre::Modal::new(egui::Id::unique("vcam-sources")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                crate::fenetre::heading(ui, "Aucune source", 18.0);
                ui.add_space(8.0);
                ui.label(
                    "Il semble que vous n'ayez pas ajouté de source vidéo pour le moment, vous aurez donc un écran \
                     noir. Êtes-vous sûr de vouloir continuer ?\n\nVous pouvez à tout moment ajouter des sources en \
                     cliquant sur l'icone + en bas du cadre Sources de la fenêtre principale.",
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
                self.vcam_ui.ask_sources = false;
                if yes {
                    self.start_vcam();
                }
            }
            return;
        }
        let Some(mut d) = self.vcam_ui.dialog.clone() else { return };
        let scenes = self.vcam_scene_names();
        let sources = self.vcam_source_names();
        let mut done = None;
        let mut changed_type = None;
        crate::fenetre::Modal::new(egui::Id::unique("vcam-reglages")).show(ctx, |ui| {
            ui.set_min_width(380.0);
            crate::fenetre::heading(ui, "Caméra virtuelle", 18.0);
            ui.add_space(8.0);
            egui::Grid::new("vcam-grille").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Type de sortie");
                egui::ComboBox::from_id_salt("vcam-type").width(220.0).selected_text(d.kind.label()).show_ui(
                    ui,
                    |ui| {
                        for k in [VCamType::Program, VCamType::Preview, VCamType::Scene, VCamType::Source] {
                            if ui.selectable_label(d.kind == k, k.label()).clicked() && d.kind != k {
                                changed_type = Some(k);
                            }
                        }
                    },
                );
                ui.end_row();
                ui.label("Sélection de sortie");
                let list = match d.kind {
                    VCamType::Scene => Some(&scenes),
                    VCamType::Source => Some(&sources),
                    _ => None,
                };
                match list {
                    None => {
                        ui.add_enabled_ui(false, |ui| {
                            egui::ComboBox::from_id_salt("vcam-choix-vide")
                                .width(220.0)
                                .selected_text("Aucune sélection pour ce type de sortie")
                                .show_ui(ui, |_| {});
                        });
                    }
                    Some(list) => {
                        egui::ComboBox::from_id_salt("vcam-choix").width(220.0).selected_text(&d.selection).show_ui(
                            ui,
                            |ui| {
                                for n in list {
                                    if ui.selectable_label(d.selection == *n, n).clicked() {
                                        d.selection = n.clone();
                                    }
                                }
                            },
                        );
                    }
                }
                ui.end_row();
            });
            // `warningLabel` : seulement pendant que la caméra tourne.
            let restart = d.active && ((d.active_type == VCamType::Program) != (d.kind == VCamType::Program));
            if restart {
                ui.add_space(6.0);
                ui.colored_label(
                    crate::theme::WARNING(),
                    "La caméra virtuelle sera redémarrée pour appliquer cette modification",
                );
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::fenetre::cancel(ui, "Annuler") {
                    done = Some(false);
                }
                if ui.button("OK").clicked() {
                    done = Some(true);
                }
            });
        });
        if let Some(k) = changed_type {
            d.kind = k;
            d.selection = self.vcam_default_selection(&d, k);
        }
        match done {
            Some(ok) => {
                self.vcam_ui.dialog = None;
                if ok {
                    self.vcam_accept(d);
                }
            }
            None => self.vcam_ui.dialog = Some(d),
        }
    }

    /// Entrées de sortie du menu de la zone de notification
    /// (`sysTrayStream`, `sysTrayRecord`, `sysTrayReplayBuffer`,
    /// `sysTrayVirtualCam`).
    pub(crate) fn tray_outputs(&self) -> crate::tray::OutputItems {
        // OBS écrit ici les clés sans les traduire (`setText(
        // "Basic.Main.PreparingStream")`) : le menu les montre telles quelles.
        let stream = match &self.stream_ui.stream {
            None if self.stream_ui.preparing.is_some() => ("Basic.Main.PreparingStream", false),
            None => ("Commencer le streaming", true),
            Some(s) => {
                let delay = !s.plan.delay.is_zero();
                if s.stopping {
                    if delay { ("Commencer le streaming", true) } else { ("Arrêt du stream...", true) }
                } else if delay || s.stats.was_live.load(Ordering::Acquire) {
                    ("Arrêter le streaming", true)
                } else {
                    ("Basic.Main.Connecting", false)
                }
            }
        };
        let rec = if self.recording_active() { "Arrêter l'enregistrement" } else { "Démarrer l'enregistrement" };
        let rb =
            if self.replay_active() { "Arrêter le tampon de relecture" } else { "Démarrer le tampon de relecture" };
        let vc = if self.vcam_active() { "Arrêter la caméra virtuelle" } else { "Démarrer la caméra virtuelle" };
        [stream, (rec, true), (rb, self.replay_available() || self.replay_active()), (vc, self.vcam_enabled())]
    }

    /// Rangée du dock Commandes : bouton de la caméra et sa roue de
    /// réglages (`virtualCamLayout`), visibles quand la sortie existe.
    pub(crate) fn vcam_row(&mut self, ui: &mut egui::Ui, size: egui::Vec2) {
        use crate::widgets::{Tone, command, named};
        if !self.vcam_enabled() {
            return;
        }
        let active = self.vcam_active();
        let (row, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let (cfg_w, gap) = (32.0, 4.0);
        let main = egui::Rect::from_min_size(row.min, egui::vec2(row.width() - cfg_w - gap, row.height()));
        let label = if active { "Arrêter la caméra virtuelle" } else { "Démarrer la caméra virtuelle" };
        // `state-active` : bouton coloré pendant que la caméra tourne.
        let b = command(ui, label, icon::WEBCAM, if active { Tone::On } else { Tone::Idle });
        if named(ui.put(main, b), label).on_hover_text(label).clicked() {
            self.vcam_clicked();
        }
        let cr = egui::Rect::from_min_size(egui::pos2(main.right() + gap, row.top()), egui::vec2(cfg_w, row.height()));
        if ui.put(cr, egui::Button::new(icon::GEAR_SIX)).on_hover_text("Configurer la caméra virtuelle").clicked() {
            self.open_vcam_config();
        }
    }
}
