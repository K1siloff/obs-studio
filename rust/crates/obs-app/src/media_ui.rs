//! Commandes média de l'interface : contrôles de la barre de contexte
//! (`MediaControls`), requêtes et événements obs-websocket des entrées
//! média (`RequestHandler_MediaInputs.cpp`, `EventHandler_MediaInputs.cpp`).

use crate::App;
use crate::media::{MediaAction, MediaEvent, MediaState};
use crate::theme::*;
use crate::ws_server::{R, Reply, Request, status, sub};
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// `ui->slider->maximum()`.
const SLIDER_MAX: i32 = 1024;

/// État des contrôles affichés (`MediaControls`).
#[derive(Default)]
pub(crate) struct MediaCtl {
    uuid: String,
    /// Glissement du curseur : position (`seek`), dernière envoyée
    /// (`lastSeek`) et dernier tour du minuteur de 100 ms.
    seek: Option<(i32, i32, Instant)>,
    prev_paused: bool,
    /// `MediaControlsCountdownTimer` : temps restant au lieu de la durée.
    countdown: Option<bool>,
}

/// `MediaControls::FormatSeconds`.
pub(crate) fn format_seconds(total: i64) -> String {
    let total = total.max(0);
    format!("{:02}:{:02}:{:02}", total / 3600, (total / 60) % 60, total % 60)
}

impl App {
    /// Signaux média relayés par obs-websocket (`media_started`,
    /// `media_ended`, `media_play`…).
    pub(crate) fn media_tick(&mut self) {
        let Some(v) = self.video.as_mut() else { return };
        let events = v.media_events();
        // Déclencheurs « Média démarré » et « Média terminé » des filtres
        // de Move.
        for (uuid, e) in &events {
            match e {
                MediaEvent::Started => {
                    self.move_pending.events.push(crate::move_filter::Event::MediaStarted(uuid.clone()))
                }
                MediaEvent::Ended => self.move_pending.events.push(crate::move_filter::Event::MediaEnded(uuid.clone())),
                _ => {}
            }
        }
        if events.is_empty() || self.ws.is_none() {
            return;
        }
        for (uuid, e) in events {
            let name = self.loaded.as_ref().ok().and_then(|l| l.source(&uuid)).map(|s| s.name.clone());
            let mut data = json!({"inputName": name, "inputUuid": uuid});
            let kind = match (e, e.action()) {
                (MediaEvent::Started, _) => "MediaInputPlaybackStarted",
                (MediaEvent::Ended, _) => "MediaInputPlaybackEnded",
                (_, Some(a)) => {
                    data["mediaAction"] = Value::from(a);
                    "MediaInputActionTriggered"
                }
                (_, None) => continue,
            };
            self.ws_out.push((sub::MEDIA_INPUTS, kind, data));
        }
    }

    /// Requêtes des entrées média.
    pub(crate) fn ws_media(&mut self, req: &Request, uuid: &str) -> R<Reply> {
        let state = self.video.as_ref().and_then(|v| v.media_state(uuid)).unwrap_or_default();
        let (time, duration) = self.video.as_ref().map_or((0, 0), |v| v.media_times(uuid));
        // `IsMediaTimeValid`.
        let valid = matches!(state, MediaState::Playing | MediaState::Paused);
        const NOT_VALID: &str = "The media input must be playing or paused in order to set the cursor position.";
        let int = |v: &Value| v.as_i64().unwrap_or_else(|| v.as_f64().unwrap_or(0.0) as i64);
        match req.kind.as_str() {
            "GetMediaInputStatus" => Ok(Reply::data(json!({
                "mediaState": state.ws(),
                "mediaDuration": valid.then_some(duration),
                "mediaCursor": valid.then_some(time),
            }))),
            "SetMediaInputCursor" => {
                req.number("mediaCursor", 0.0, f64::INFINITY)?;
                if !valid {
                    return Err(Reply::err(status::INVALID_RESOURCE_STATE, NOT_VALID));
                }
                let ms = int(req.get("mediaCursor"));
                if let Some(v) = self.video.as_mut() {
                    v.media_set_time(uuid, ms);
                }
                Ok(Reply::ok())
            }
            "OffsetMediaInputCursor" => {
                req.number("mediaCursorOffset", f64::NEG_INFINITY, f64::INFINITY)?;
                if !valid {
                    return Err(Reply::err(status::INVALID_RESOURCE_STATE, NOT_VALID));
                }
                let ms = (time + int(req.get("mediaCursorOffset"))).max(0);
                if let Some(v) = self.video.as_mut() {
                    v.media_set_time(uuid, ms);
                }
                Ok(Reply::ok())
            }
            _ => {
                let a = req.string("mediaAction")?;
                let act = match a.as_str() {
                    "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY" => MediaAction::PlayPause(false),
                    "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE" => MediaAction::PlayPause(true),
                    "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP" => MediaAction::Stop,
                    "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART" => MediaAction::Restart,
                    "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_NEXT" => MediaAction::Next,
                    "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PREVIOUS" => MediaAction::Previous,
                    _ => {
                        return Err(Reply::err(
                            status::INVALID_REQUEST_FIELD,
                            "You have specified an invalid media input action.",
                        ));
                    }
                };
                if let Some(v) = self.video.as_mut() {
                    v.media_action(uuid, act);
                }
                self.media_tick();
                Ok(Reply::ok())
            }
        }
    }

    fn media_act(&mut self, uuid: &str, act: MediaAction) {
        if let Some(v) = self.video.as_mut() {
            v.media_action(uuid, act);
        }
    }

    fn media_seek(&mut self, uuid: &str, ms: i64) {
        if let Some(v) = self.video.as_mut() {
            v.media_set_time(uuid, ms);
        }
    }

    /// `MediaControls` d'une source média locale ou d'un diaporama :
    /// Lecture / Pause (ou Redémarrer), Précédent, Arrêter, Suivant, curseur
    /// de position, temps écoulé et durée (ou temps restant).
    pub(crate) fn media_controls(&mut self, ui: &mut egui::Ui, src: &obs_scene::Source) {
        let Some(v) = self.video.as_ref() else { return };
        let uuid = src.uuid.clone();
        let state = v.media_state(&uuid).unwrap_or_default();
        let (time, duration) = v.media_times(&uuid);
        let counter = v.slide_counter(&uuid);
        let slideshow = src.id == "slideshow";
        let has_playlist = src.id != "ffmpeg_source";
        if self.media_ctl.uuid != uuid {
            let countdown = self.media_ctl.countdown;
            self.media_ctl = MediaCtl { uuid: uuid.clone(), countdown, ..MediaCtl::default() };
        }
        let countdown = match self.media_ctl.countdown {
            Some(c) => c,
            None => {
                let c = self
                    .dir
                    .as_ref()
                    .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
                    .is_some_and(|c| c.get_bool("BasicWindow", "MediaControlsCountdownTimer"));
                self.media_ctl.countdown = Some(c);
                c
            }
        };
        let restart_state = matches!(state, MediaState::Stopped | MediaState::Ended | MediaState::None);
        let slider_time = |val: i32| ((val as f32 / SLIDER_MAX as f32) * duration as f32) as i64;
        // Actions dans l'ordre : une action média, ou une position (ms).
        let mut acts: Vec<Result<MediaAction, i64>> = Vec::new();

        // `on_playPauseButton_clicked`.
        let (glyph, tip) = match state {
            MediaState::Playing => (icon::PAUSE, "Mettre en pause les médias"),
            MediaState::Paused => (icon::PLAY, "Lire le média"),
            _ => (icon::ARROW_COUNTER_CLOCKWISE, "Redémarrer le média"),
        };
        let play_pause = |state: MediaState| match state {
            MediaState::Stopped | MediaState::Ended => Some(MediaAction::Restart),
            MediaState::Playing => Some(MediaAction::PlayPause(true)),
            MediaState::Paused => Some(MediaAction::PlayPause(false)),
            _ => None,
        };
        if crate::widgets::icon_button(ui, glyph, ICON(), tip).clicked() {
            acts.extend(play_pause(state).map(Ok));
        }
        if has_playlist
            && crate::widgets::icon_button(ui, icon::SKIP_BACK, ICON(), "Précédent dans la playlist").clicked()
        {
            acts.push(Ok(MediaAction::Previous));
        }
        if crate::widgets::icon_button(ui, icon::STOP, ICON(), "Arrêter les médias").clicked() {
            acts.push(Ok(MediaAction::Stop));
        }
        if has_playlist
            && crate::widgets::icon_button(ui, icon::SKIP_FORWARD, ICON(), "Suivant dans la playlist").clicked()
        {
            acts.push(Ok(MediaAction::Next));
        }

        let mut shown = if restart_state || duration == 0 {
            0
        } else {
            ((time as f32 / duration as f32) * SLIDER_MAX as f32) as i32
        };
        if let Some((s, _, _)) = self.media_ctl.seek {
            shown = s;
        }
        let mut focused = false;
        if !slideshow {
            let mut val = shown;
            let r = ui.add_enabled(
                !restart_state,
                egui::Slider::new(&mut val, 0..=SLIDER_MAX).show_value(false).trailing_fill(true),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Widget de Navigation dans le Média"));
            focused = r.has_focus();
            // `AbsoluteSliderHovered` : la position sous le pointeur.
            if let Some(p) = r.hover_pos() {
                let k = ((p.x - r.rect.left()) / r.rect.width().max(1.0)).clamp(0.0, 1.0);
                let at = slider_time((k * SLIDER_MAX as f32) as i32);
                r.clone().on_hover_text_at_pointer(format_seconds(at / 1000));
            }
            let pressed = r.drag_started() || (r.clicked() && self.media_ctl.seek.is_none());
            if pressed && self.media_ctl.seek.is_none() {
                // `AbsoluteSliderClicked`.
                if state == MediaState::Paused {
                    self.media_ctl.prev_paused = true;
                } else if state == MediaState::Playing {
                    self.media_ctl.prev_paused = false;
                    acts.push(Ok(MediaAction::PlayPause(true)));
                }
                self.media_ctl.seek = Some((val, -1, Instant::now()));
            }
            if let Some((seek, last, at)) = self.media_ctl.seek.as_mut() {
                // `AbsoluteSliderMoved`, puis le minuteur `seekTimer`.
                *seek = val;
                if at.elapsed() >= Duration::from_millis(100) {
                    *at = Instant::now();
                    if *last != *seek {
                        acts.push(Err(slider_time(*seek)));
                        *last = *seek;
                    }
                }
                shown = *seek;
            }
            if (r.drag_stopped() || (r.clicked() && !r.dragged()) || !r.is_pointer_button_down_on())
                && let Some((seek, last, _)) = self.media_ctl.seek.take()
            {
                // `AbsoluteSliderReleased`.
                if last != seek {
                    acts.push(Err(slider_time(seek)));
                }
                if !self.media_ctl.prev_paused {
                    acts.push(Ok(MediaAction::PlayPause(false)));
                }
            }
            if self.media_ctl.seek.is_some() {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
        }

        // `UpdateLabels`, `SetRestartState`, `UpdateSlideCounter`.
        let (timer, total) = if slideshow {
            match counter {
                Some((cur, n)) if n > 0 && !restart_state => ((cur + 1).to_string(), n.to_string()),
                _ => ("-".to_owned(), "-".to_owned()),
            }
        } else if restart_state {
            ("--:--:--".to_owned(), "--:--:--".to_owned())
        } else {
            let t = (shown as f32 / SLIDER_MAX as f32) * duration as f32;
            let total = if countdown {
                format!("-{}", format_seconds(((duration as f32 - t) / 1000.0) as i64))
            } else {
                format_seconds((duration as f32 / 1000.0) as i64)
            };
            (format_seconds((t / 1000.0) as i64), total)
        };
        ui.label(RichText::new(timer).color(TITLE()));
        ui.label(RichText::new("/").color(ICON()));
        let d = ui.add(egui::Label::new(RichText::new(total).color(TITLE())).sense(egui::Sense::click()));
        if d.clicked() && !slideshow {
            // `on_durationLabel_clicked`.
            let c = !countdown;
            self.media_ctl.countdown = Some(c);
            if self.can_manage()
                && let Some(dir) = self.dir.clone()
            {
                let res =
                    obs_config::Config::open(dir.join("user.ini"), obs_config::OpenType::Always).and_then(|mut cf| {
                        cf.set_bool("BasicWindow", "MediaControlsCountdownTimer", c);
                        cf.save_safe("tmp", None)
                    });
                if let Err(e) = res {
                    self.notify(format!("user.ini non écrit : {e:?}"));
                }
            }
        }
        if state == MediaState::Playing && !slideshow {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }

        // Raccourcis du widget : Espace, R, flèches (5 s).
        if focused {
            let (space, r_key, left, right) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Space),
                    i.key_pressed(egui::Key::R),
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                )
            });
            if space {
                acts.extend(play_pause(state).map(Ok));
            }
            if r_key {
                acts.push(Ok(MediaAction::Restart));
            }
            if left {
                acts.push(Err(time - 5000));
            }
            if right {
                acts.push(Err(time + 5000));
            }
        }

        for a in acts {
            match a {
                Ok(a) => self.media_act(&uuid, a),
                Err(ms) => self.media_seek(&uuid, ms),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondes_comme_obs() {
        assert_eq!(format_seconds(0), "00:00:00");
        assert_eq!(format_seconds(3725), "01:02:05");
    }
}
