//! Canevas vertical (OBS 31+ : un deuxième canevas, `canvases` de la
//! collection) : ses scènes s'éditent dans l'aperçu comme les autres, il
//! sort sa scène en cours à sa taille (1080×1920 par défaut), et il a ses
//! sorties à lui : un enregistrement vertical, et les destinations
//! « Verticale » du multistream, encodées à part pendant le stream.
//!
//! Le dock « Vertical » montre ce qu'il sort, change sa scène, et lance
//! l'enregistrement vertical.

use crate::App;
use crate::edit::Cmd;
use crate::outputs::{self, RecPlan, Recording};
use crate::selective::Output;
use crate::streaming::{State, StreamPlan, Streaming};
use crate::theme::*;
use eframe::egui::{self, Align, Align2, Color32, Layout, Pos2, Rect, RichText, Sense, Vec2};
use egui_phosphor::regular as icon;
use obs_scene::{Canvas, CanvasInfo};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Tailles proposées (largeur, hauteur, libellé).
pub const SIZES: [(u32, u32, &str); 4] = [
    (1080, 1920, "1080×1920 (Full HD)"),
    (720, 1280, "720×1280 (HD)"),
    (1440, 2560, "1440×2560 (QHD)"),
    (2160, 3840, "2160×3840 (4K)"),
];

/// Sorties du canevas vertical en cours.
#[derive(Default)]
pub(crate) struct VerticalUi {
    /// Enregistrement vertical : UUID du canevas, sortie.
    rec: Option<(String, Recording)>,
    /// Stream vertical (destinations « Verticale » du multistream).
    pub(crate) stream: Option<(String, Streaming)>,
    /// Échecs déjà signalés (destination principale, puis les autres).
    reported: Vec<String>,
}

/// Fichier de l'enregistrement vertical : le nom du principal suivi de
/// « (vertical) ».
pub fn vertical_path(url: &str) -> String {
    // Séparateurs gardés tels quels (`/` d'OBS ou `\` de Windows).
    let cut = url.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (dir, name) = url.split_at(cut);
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{dir}{} (vertical){}", &name[..dot], &name[dot..]),
        _ => format!("{dir}{name} (vertical)"),
    }
}

/// Plan de l'enregistrement vertical : celui du profil, à la taille du
/// canevas (sans mise à l'échelle), dans un fichier à part, sans découpage
/// ni conversion.
pub fn rec_plan(mut plan: RecPlan, size: Canvas) -> RecPlan {
    plan.size = (size.width, size.height);
    if let Some(v) = &mut plan.spec.video {
        v.width = size.width;
        v.height = size.height;
    }
    plan.spec.url = vertical_path(&plan.spec.url);
    plan.split = None;
    plan.naming = None;
    plan.remux = None;
    plan
}

/// Plan du stream vertical : les encodeurs du stream principal à la taille
/// du canevas, vers la première destination « Verticale » valide ; les
/// suivantes reçoivent la même image (multistream).
pub fn stream_plan(main: &StreamPlan, size: Canvas) -> Result<StreamPlan, String> {
    let mut list = main.vertical.clone();
    let Some(at) = list.iter().position(|x| x.target.is_ok()) else {
        return Err(match list.first() {
            Some(x) => format!("« {} » : {}", x.name, x.target.as_ref().err().cloned().unwrap_or_default()),
            None => "aucune destination verticale".into(),
        });
    };
    let first = list.remove(at);
    let target = first.target.expect("destination valide");
    let mut p = main.clone();
    p.spec.url.clone_from(&target.url);
    p.spec.format = Some(target.encoder_format());
    // La vidéo multipiste et la piste de VOD ne valent que pour le principal.
    p.multitrack = None;
    if let Some(own) = p.own_video.take() {
        p.spec.video = Some(own);
        p.scale_type = main.canvas.scale_type;
    }
    p.spec.audio.truncate(1);
    p.mixes.truncate(1);
    if let Some(v) = &mut p.spec.video {
        v.width = size.width;
        v.height = size.height;
    }
    p.size = (size.width, size.height);
    p.target = target;
    p.service = first.name;
    p.extras = list;
    p.vertical = Vec::new();
    Ok(p)
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

impl App {
    /// Le canevas vertical de la collection (le premier canevas de plus).
    pub(crate) fn vertical_canvas(&self) -> Option<&(CanvasInfo, Vec<String>)> {
        self.loaded.as_ref().ok()?.canvases.first()
    }

    pub(crate) fn vertical_recording_active(&self) -> bool {
        self.vertical.rec.is_some()
    }

    pub(crate) fn vertical_streaming_active(&self) -> bool {
        self.vertical.stream.is_some()
    }

    pub(crate) fn start_vertical_recording(&mut self) {
        if self.vertical.rec.is_some() || self.autoconfig.is_some() {
            return;
        }
        let Some((info, _)) = self.vertical_canvas().cloned() else { return };
        let fail = |me: &mut Self, msg: String| {
            log::warn!("Vertical recording failed to start: {msg}");
            me.notify(format!("Impossible de démarrer l'enregistrement vertical : {msg}"));
        };
        let Some(ini) = self.profile_ini() else { return fail(self, "aucun profil chargé".into()) };
        let c = match obs_config::Config::open(&ini, obs_config::OpenType::Existing) {
            Ok(c) => c,
            Err(e) => return fail(self, format!("profil illisible : {e}")),
        };
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        let plan = match outputs::plan(&c, ini.parent().unwrap_or(Path::new(".")), self.dir.as_deref(), fps) {
            Ok(p) => rec_plan(p, info.size),
            Err(e) => return fail(self, e),
        };
        if plan.spec.video.is_none() {
            return fail(self, "la sortie d'enregistrement n'a pas d'encodeur vidéo".into());
        }
        let Some(bin) = outputs::bin_dir() else {
            return fail(self, "OBS Studio introuvable : ses DLL FFmpeg servent à encoder".into());
        };
        match Recording::start(plan, &bin) {
            Ok(r) => {
                log::info!("==== Vertical Recording Start ======================================");
                log::info!("Writing file '{}'", r.plan.spec.url);
                self.vertical.rec = Some((info.uuid, r));
            }
            Err(e) => fail(self, e),
        }
    }

    pub(crate) fn stop_vertical_recording(&mut self) {
        let Some((_, rec)) = self.vertical.rec.take() else { return };
        let first = rec.plan.spec.url.clone();
        let res = match self.video.as_ref() {
            Some(v) => rec.stop(|r, w| v.output_read(r, w)),
            None => rec.stop(|_, _| None),
        };
        log::info!("==== Vertical Recording Stop =======================================");
        match res.error {
            Some(e) => self.notify(format!("Erreur de l'enregistrement vertical : {e}")),
            None => {
                let last = res.files.last().cloned().unwrap_or(first);
                self.notify(format!("Enregistrement vertical sauvegardé dans '{last}'"));
            }
        }
    }

    /// Au démarrage du stream : les destinations « Verticale » partent du
    /// canevas vertical, avec leur propre encodeur.
    pub(crate) fn start_vertical_stream(&mut self, main: &StreamPlan) {
        if main.vertical.is_empty() || self.vertical.stream.is_some() {
            return;
        }
        self.vertical.reported.clear();
        let Some((info, _)) = self.vertical_canvas().cloned() else {
            self.notify(
                "Stream vertical : la collection n'a pas de canevas vertical (dock Vertical > Créer le canevas \
                 vertical)",
            );
            return;
        };
        let plan = match stream_plan(main, info.size) {
            Ok(p) => p,
            Err(e) => {
                self.notify(format!("Stream vertical : {e}"));
                return;
            }
        };
        let Some(bin) = outputs::bin_dir() else { return };
        match Streaming::start(plan, &bin) {
            Ok(s) => {
                log::info!("Vertical streaming to {} ({})", s.plan.service, s.plan.target.protocol);
                for x in &s.extras {
                    if !x.protocol.is_empty() {
                        log::info!("Vertical multistream to {} ({})", x.name, x.protocol);
                    }
                }
                self.vertical.stream = Some((info.uuid, s));
            }
            Err(e) => self.notify(format!("Stream vertical : {e}")),
        }
    }

    pub(crate) fn stop_vertical_stream(&mut self, force: bool) {
        let Some((_, s)) = self.vertical.stream.as_mut() else { return };
        let force = force || !s.stats.was_live.load(Ordering::Acquire);
        match self.video.as_ref() {
            Some(v) => s.request_stop(|r, w| v.output_read(r, w), force),
            None => s.request_stop(|_, _| None, force),
        }
    }

    /// Chaque image : images dues rendues et relues, échecs signalés une
    /// fois, fin du stream vertical avec le principal.
    pub(crate) fn vertical_tick(&mut self, ctx: &egui::Context) {
        if self.vertical.rec.is_none() && self.vertical.stream.is_none() {
            return;
        }
        if let (Ok(l), Some(v)) = (&self.loaded, self.video.as_mut()) {
            if let Some((uuid, r)) = self.vertical.rec.as_mut() {
                if let Some(pts) = r.frame_due() {
                    let rows = crate::outputs::nv12_rows(r.plan.spec.video.as_ref(), r.gpu);
                    let rb = v.canvas_frame(l, uuid, r.plan.size, r.plan.scale_type, Output::Recording, rows.as_ref());
                    r.push_frame(rb, pts);
                }
                r.flush(|rb, w| v.output_read(rb, w), false);
            }
            if let Some((uuid, s)) = self.vertical.stream.as_mut() {
                if let Some(pts) = s.frame_due() {
                    let rows = crate::outputs::nv12_rows(s.plan.spec.video.as_ref(), s.gpu.first() == Some(&true));
                    let rb = v.canvas_frame(l, uuid, s.plan.size, s.plan.scale_type, Output::Stream, rows.as_ref());
                    s.push_frame(rb, pts);
                }
                if !s.stopping {
                    s.flush(|rb, w| v.output_read(rb, w), false);
                }
            }
        }
        if self.vertical.rec.as_ref().is_some_and(|(_, r)| r.failed()) {
            self.stop_vertical_recording();
        }
        // Le principal arrêté (ou tombé) : le vertical s'arrête aussi.
        if self.stream_ui.stream.is_none() && self.vertical.stream.as_ref().is_some_and(|(_, s)| !s.stopping) {
            self.stop_vertical_stream(true);
        }
        let mut msgs = Vec::new();
        if let Some((_, s)) = self.vertical.stream.as_mut() {
            let main = s.plan.service.clone();
            let err = s.stats.error.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(_, m)| m.clone());
            if let Some(e) = err
                && !self.vertical.reported.contains(&main)
            {
                self.vertical.reported.push(main.clone());
                msgs.push(format!("Stream vertical : « {main} » ne diffuse pas ({e})"));
            }
            for x in s.extras.iter_mut().filter(|x| !x.reported) {
                if let Some(e) = x.failure() {
                    x.reported = true;
                    msgs.push(format!("Stream vertical : « {} » ne diffuse pas ({e})", x.name));
                }
            }
        }
        for m in msgs {
            log::warn!("{m}");
            self.notify(m);
        }
        if self.vertical.stream.as_ref().is_some_and(|(_, s)| s.finished())
            && let Some((_, s)) = self.vertical.stream.take()
        {
            let _ = s.join();
            log::info!("Vertical streaming stopped");
        }
        ctx.request_repaint_after(Duration::from_millis(4));
    }

    /// Le dock « Vertical ».
    pub(crate) fn vertical_dock(&mut self, ui: &mut egui::Ui) {
        let Some((info, names)) = self.vertical_canvas().cloned() else {
            self.vertical_empty(ui);
            return;
        };
        let editing = self.loaded.as_ref().is_ok_and(|l| l.canvas_of(&self.scene).is_some());
        let mut cmd = None;
        let mut out_scene = None;
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            ui.label(RichText::new(format!("{}  Vertical", icon::DEVICE_MOBILE)).font(medium(15.0)).color(TITLE()));
            ui.label(RichText::new(format!("{}×{}", info.size.width, info.size.height)).small().color(ICON()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let menu = ui.button(icon::DOTS_THREE);
                menu.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Options du canevas vertical"));
                egui::Popup::menu(&menu).show(|ui| {
                    ui.set_min_width(240.0);
                    ui.label(RichText::new("Taille du canevas").small().color(ICON()));
                    for (w, h, label) in SIZES {
                        let on = info.size == Canvas::new(w, h);
                        if ui.radio(on, label).clicked() && !on {
                            cmd = Some(Cmd::CanvasSize(info.uuid.clone(), Canvas::new(w, h)));
                        }
                    }
                    ui.separator();
                    if ui.button(format!("{}  Supprimer le canevas vertical", icon::TRASH)).clicked() {
                        cmd = Some(Cmd::RemoveCanvas(info.uuid.clone()));
                    }
                });
                let edit = ui.selectable_label(editing, format!("{}  Éditer", icon::PENCIL_SIMPLE));
                edit.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        true,
                        editing,
                        "Éditer le canevas vertical dans l'aperçu",
                    )
                });
                if edit.clicked() {
                    cmd = Some(Cmd::ShowCanvas(if editing { None } else { Some(info.uuid.clone()) }));
                }
            });
        });
        // Scène en sortie.
        let current = if names.contains(&info.current_scene) {
            info.current_scene.clone()
        } else {
            names.first().cloned().unwrap_or_default()
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new("Scène").color(PARAGRAPH()));
            let r = egui::ComboBox::from_id_salt("vertical-scene")
                .selected_text(current.as_str())
                .width(ui.available_width() - 8.0)
                .show_ui(ui, |ui| {
                    for n in &names {
                        if ui.selectable_label(*n == current, n).clicked() && *n != current {
                            out_scene = Some(n.clone());
                        }
                    }
                });
            r.response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Scène du canevas vertical"));
        });
        ui.add_space(4.0);
        // L'image, puis la barre des sorties.
        let bar = 64.0;
        let avail = ui.available_rect_before_wrap();
        let area = Rect::from_min_max(avail.min, Pos2::new(avail.right(), (avail.bottom() - bar).max(avail.top())));
        let aspect = info.size.width as f32 / info.size.height.max(1) as f32;
        let mut size = Vec2::new(area.width(), area.width() / aspect);
        if size.y > area.height() {
            size = Vec2::new(area.height() * aspect, area.height());
        }
        let frame = Rect::from_center_size(area.center(), size);
        let painter = ui.painter_at(area);
        painter.rect_filled(frame, 0.0, Color32::BLACK);
        let performance = self.view.performance;
        let tex = match (&self.loaded, self.video.as_mut()) {
            (Ok(l), Some(v)) if !performance => v.canvas_output(ui.ctx(), l, &info.uuid),
            _ => None,
        };
        match tex {
            Some(t) => {
                painter.image(t, frame, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                painter.text(
                    frame.center(),
                    Align2::CENTER_CENTER,
                    if performance { "Mode performance : aperçu coupé" } else { "Moteur vidéo indisponible" },
                    egui::FontId::proportional(13.0),
                    ICON(),
                );
            }
        }
        let live = self.vertical.stream.as_ref().is_some_and(|(_, s)| matches!(s.stats.state(), Some(State::Live)));
        if live {
            painter.rect_stroke(frame, 0.0, egui::Stroke::new(2.0, WARNING()), egui::StrokeKind::Outside);
        }
        let pick = ui.interact(frame, ui.scope_id().with("vertical-image"), Sense::click());
        if pick.double_clicked() && !editing {
            cmd = Some(Cmd::ShowCanvas(Some(info.uuid.clone())));
        }
        let pick = pick.on_hover_text("Double-clic : éditer le canevas vertical dans l'aperçu");
        pick.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Sortie du canevas vertical"));
        ui.allocate_rect(area, Sense::hover());
        ui.add_space(6.0);
        let mut rec_click = false;
        ui.horizontal(|ui| {
            let recording = self.vertical.rec.as_ref().map(|(_, r)| r.elapsed());
            let text = match recording {
                Some(d) => format!("{}  Arrêter  {}", icon::STOP, clock(d)),
                None => format!("{}  Enregistrer en vertical", icon::RECORD),
            };
            let b = ui.add(egui::Button::new(RichText::new(text).color(if recording.is_some() {
                WARNING()
            } else {
                TITLE()
            })));
            b.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    if recording.is_some() { "Arrêter l'enregistrement vertical" } else { "Enregistrer en vertical" },
                )
            });
            rec_click = b.clicked();
        });
        let status = match &self.vertical.stream {
            Some((_, s)) => {
                let all = std::iter::once(s.plan.service.clone()).chain(s.extras.iter().map(|x| x.name.clone()));
                let names = all.collect::<Vec<_>>().join(", ");
                match s.stats.state() {
                    Some(State::Live) => format!("{}  En direct vers {names}", icon::BROADCAST),
                    Some(State::Reconnecting { attempt, .. }) => {
                        format!("{}  Reconnexion ({attempt}) : {names}", icon::ARROWS_CLOCKWISE)
                    }
                    _ => format!("{}  Connexion à {names}…", icon::CIRCLE_NOTCH),
                }
            }
            None => format!(
                "{}  Stream : les destinations « Verticale » du Multistream (Paramètres > Stream) partent avec le \
                 stream",
                icon::INFO
            ),
        };
        ui.label(RichText::new(status).small().color(if live { WARNING() } else { ICON() }));
        if rec_click {
            if self.vertical.rec.is_some() {
                self.stop_vertical_recording();
            } else {
                self.start_vertical_recording();
            }
        }
        if let Some(n) = out_scene
            && let Some(d) = self.doc.as_mut()
        {
            d.set_canvas_scene(&info.uuid, &n);
            // L'aperçu suit s'il montre le canevas vertical.
            if editing {
                self.scene = n;
                self.selected = None;
            }
            self.refresh();
        }
        if let Some(c) = cmd {
            self.run(c);
        }
    }

    /// Pas encore de canevas vertical : ce qu'il apporte, et le bouton pour
    /// le créer.
    fn vertical_empty(&mut self, ui: &mut egui::Ui) {
        let mut create = false;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 90.0).max(12.0));
            ui.label(RichText::new(icon::DEVICE_MOBILE).size(36.0).color(ICON()));
            ui.add_space(6.0);
            ui.label(RichText::new("Pas de canevas vertical").font(medium(15.0)).color(TITLE()));
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Un deuxième canevas, en 1080×1920, avec ses propres scènes : pour TikTok, les Shorts et les \
                     Reels en même temps que le stream horizontal.",
                )
                .small()
                .color(PARAGRAPH()),
            );
            ui.add_space(10.0);
            let b = ui.button(format!("{}  Créer le canevas vertical", icon::PLUS));
            create = b.clicked();
        });
        if create && self.can_edit() {
            self.run(Cmd::AddVerticalCanvas);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fichier_vertical() {
        assert_eq!(vertical_path("C:/Vidéos/2026-12-06 10-00-00.mkv"), "C:/Vidéos/2026-12-06 10-00-00 (vertical).mkv");
        assert_eq!(vertical_path("C:/Vidéos/sans"), "C:/Vidéos/sans (vertical)");
    }
}
