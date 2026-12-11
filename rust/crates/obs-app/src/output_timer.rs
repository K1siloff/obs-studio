//! Minuteur de sortie (`output-timer.cpp` de frontend-tools) : arrête la
//! diffusion ou l'enregistrement après une durée, avec compte à rebours,
//! démarrage à chaque sortie et pause avec l'enregistrement. Réglages
//! rangés dans `modules` > `output-timer` de la collection, comme OBS.

use crate::App;
use eframe::egui;
use obs_data::Data;
use std::time::{Duration, Instant};

pub(crate) const MODULE: &str = "output-timer";

/// Réglages enregistrés (`SaveOutputTimer`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    /// Heures, minutes, secondes.
    pub stream: [i64; 3],
    pub record: [i64; 3],
    pub auto_stream: bool,
    pub auto_record: bool,
    pub pause_record: bool,
}

impl Settings {
    /// Chargement : clés absentes à 0 et décochées (`obs_data_get_*`).
    pub(crate) fn load(modules: Option<&Data>) -> Self {
        let obj = modules.and_then(|m| m.get_obj(MODULE)).cloned().unwrap_or_default();
        let int = |k: &str, max: i64| obj.get_int(k).clamp(0, max);
        Self {
            stream: [int("streamTimerHours", 24), int("streamTimerMinutes", 59), int("streamTimerSeconds", 59)],
            record: [int("recordTimerHours", 24), int("recordTimerMinutes", 59), int("recordTimerSeconds", 59)],
            auto_stream: obj.get_bool("autoStartStreamTimer"),
            auto_record: obj.get_bool("autoStartRecordTimer"),
            pause_record: obj.get_bool("pauseRecordTimer"),
        }
    }

    pub(crate) fn to_data(&self) -> Data {
        let mut d = Data::new();
        d.set_int("streamTimerHours", self.stream[0]);
        d.set_int("streamTimerMinutes", self.stream[1]);
        d.set_int("streamTimerSeconds", self.stream[2]);
        d.set_int("recordTimerHours", self.record[0]);
        d.set_int("recordTimerMinutes", self.record[1]);
        d.set_int("recordTimerSeconds", self.record[2]);
        d.set_bool("autoStartStreamTimer", self.auto_stream);
        d.set_bool("autoStartRecordTimer", self.auto_record);
        d.set_bool("pauseRecordTimer", self.pause_record);
        d
    }
}

/// Durée en millisecondes ; 0 devient une seconde.
fn total_ms(hms: [i64; 3]) -> i64 {
    let total = ((hms[0] * 3600) + (hms[1] * 60) + hms[2]) * 1000;
    if total == 0 { 1000 } else { total }
}

/// `%02d:%02d:%02d` de secondes entières.
pub(crate) fn hms_text(secs: i64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
}

/// Un `QTimer` à un coup et son affichage chaque seconde.
#[derive(Clone, Debug, Default)]
struct Timer {
    deadline: Option<Instant>,
    /// `TimerDisplay` actif : prochaine mise à jour.
    display_next: Option<Instant>,
    /// Sortie déjà active quand le minuteur n'a pas démarré
    /// (`streamingAlreadyActive` / `recordingAlreadyActive`).
    already: bool,
    /// Bouton coché (« Arrêter »).
    checked: bool,
    text: String,
}

impl Timer {
    /// `remainingTime` : millisecondes, -1 si inactif.
    fn remaining(&self, now: Instant) -> i64 {
        self.deadline.map_or(-1, |d| d.saturating_duration_since(now).as_millis() as i64)
    }

    /// `…TimerStart`
    fn start(&mut self, visible: bool, auto: bool, hms: [i64; 3], now: Instant) -> bool {
        if !visible && !auto {
            self.already = true;
            return false;
        }
        self.deadline = Some(now + Duration::from_millis(total_ms(hms) as u64));
        self.display_next = Some(now + Duration::from_secs(1));
        self.checked = true;
        true
    }

    /// `…TimerStop`
    fn stop(&mut self, visible: bool) {
        self.already = false;
        if !visible && self.deadline.is_none() {
            return;
        }
        self.deadline = None;
        self.display_next = None;
        self.text = hms_text(0);
        self.checked = false;
    }
}

/// État du minuteur de sortie (`OutputTimer`).
#[derive(Clone, Debug, Default)]
pub(crate) struct OutputTimer {
    pub settings: Settings,
    pub visible: bool,
    stream: Timer,
    record: Timer,
    /// `recordingTimeLeft`
    record_left: i64,
}

/// Ce que le minuteur demande à l'application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    StartStreaming,
    StopStreaming,
    StartRecording,
    StopRecording,
}

impl OutputTimer {
    pub(crate) fn new(settings: Settings) -> Self {
        let mut t = Self { settings, ..Self::default() };
        t.stream.text = hms_text(0);
        t.record.text = hms_text(0);
        t
    }

    /// `OBS_FRONTEND_EVENT_STREAMING_STARTED`
    pub(crate) fn stream_started(&mut self, now: Instant) {
        if self.stream.start(self.visible, self.settings.auto_stream, self.settings.stream, now) {
            self.update_stream_text(now);
        }
    }

    /// `OBS_FRONTEND_EVENT_STREAMING_STOPPING`
    pub(crate) fn stream_stopping(&mut self) {
        self.stream.stop(self.visible);
    }

    /// `OBS_FRONTEND_EVENT_RECORDING_STARTED`
    pub(crate) fn record_started(&mut self, now: Instant, paused: bool) {
        if self.record.start(self.visible, self.settings.auto_record, self.settings.record, now) {
            self.update_record_text(now, paused);
        }
    }

    /// `OBS_FRONTEND_EVENT_RECORDING_STOPPING`
    pub(crate) fn record_stopping(&mut self) {
        self.record.stop(self.visible);
    }

    /// `PauseRecordingTimer`
    pub(crate) fn record_paused(&mut self, now: Instant) {
        if !self.settings.pause_record {
            return;
        }
        if self.record.deadline.is_some() {
            self.record_left = self.record.remaining(now);
            self.record.deadline = None;
        }
    }

    /// `UnpauseRecordingTimer`
    pub(crate) fn record_unpaused(&mut self, now: Instant) {
        if !self.settings.pause_record {
            return;
        }
        if self.record_left > 0 && self.record.deadline.is_none() {
            self.record.deadline = Some(now + Duration::from_millis(self.record_left as u64));
        }
    }

    /// `StreamingTimerButton`
    pub(crate) fn stream_button(&mut self, streaming: bool, now: Instant) -> Option<Action> {
        if !streaming {
            log::info!("Starting stream due to OutputTimer");
            Some(Action::StartStreaming)
        } else if self.stream.already {
            self.stream_started(now);
            self.stream.already = false;
            None
        } else {
            log::info!("Stopping stream due to OutputTimer");
            Some(Action::StopStreaming)
        }
    }

    /// `RecordingTimerButton`
    pub(crate) fn record_button(&mut self, recording: bool, paused: bool, now: Instant) -> Option<Action> {
        if !recording {
            log::info!("Starting recording due to OutputTimer");
            Some(Action::StartRecording)
        } else if self.record.already {
            self.record_started(now, paused);
            self.record.already = false;
            None
        } else {
            log::info!("Stopping recording due to OutputTimer");
            Some(Action::StopRecording)
        }
    }

    fn update_stream_text(&mut self, now: Instant) {
        self.stream.text = hms_text(self.stream.remaining(now) / 1000);
    }

    /// `UpdateRecordTimerDisplay`
    fn update_record_text(&mut self, now: Instant, paused: bool) {
        let ms = if paused && self.settings.pause_record { self.record_left } else { self.record.remaining(now) };
        self.record.text = hms_text(ms / 1000);
    }

    /// Les minuteries arrivées à terme : sorties à arrêter
    /// (`EventStopStreaming`, `EventStopRecording`), et l'affichage mis à
    /// jour chaque seconde. Rend aussi la prochaine échéance.
    pub(crate) fn tick(&mut self, now: Instant, paused: bool) -> (Vec<Action>, Option<Instant>) {
        let mut out = Vec::new();
        if self.stream.deadline.is_some_and(|d| now >= d) {
            self.stream.deadline = None;
            log::info!("Stopping stream due to OutputTimer timeout");
            out.push(Action::StopStreaming);
        }
        if self.record.deadline.is_some_and(|d| now >= d) {
            self.record.deadline = None;
            log::info!("Stopping recording due to OutputTimer timeout");
            out.push(Action::StopRecording);
        }
        if let Some(t) = self.stream.display_next
            && now >= t
        {
            self.stream.display_next = Some(t + Duration::from_secs(1));
            self.update_stream_text(now);
        }
        if let Some(t) = self.record.display_next
            && now >= t
        {
            self.record.display_next = Some(t + Duration::from_secs(1));
            self.update_record_text(now, paused);
        }
        let next = [self.stream.deadline, self.record.deadline, self.stream.display_next, self.record.display_next]
            .into_iter()
            .flatten()
            .min();
        (out, next)
    }

    /// Texte du compte à rebours (diffusion, enregistrement).
    pub(crate) fn texts(&self) -> (&str, &str) {
        (&self.stream.text, &self.record.text)
    }

    /// Boutons cochés (« Arrêter ») : diffusion, enregistrement.
    pub(crate) fn checked(&self) -> (bool, bool) {
        (self.stream.checked, self.record.checked)
    }
}

impl App {
    /// Chargement de la collection : réglages du minuteur relus.
    pub(crate) fn load_output_timer(&mut self) {
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned());
        let visible = self.output_timer.visible;
        let settings = Settings::load(modules.as_ref());
        // Les minuteries en cours restent (l'objet d'OBS survit au
        // changement de collection) ; seuls les réglages changent.
        self.output_timer.settings = settings;
        self.output_timer.visible = visible;
    }

    /// `obs_frontend_save` : réglages rangés dans la collection.
    pub(crate) fn save_output_timer(&mut self) {
        let data = self.output_timer.settings.to_data();
        if let Some(d) = self.doc.as_mut() {
            d.set_module(MODULE, data);
        }
    }

    fn recording_paused(&self) -> bool {
        self.rec_ui.rec.as_ref().is_some_and(|r| r.is_paused())
    }

    /// Événements des sorties vus par le minuteur.
    pub(crate) fn output_timer_stream_event(&mut self, state: &str) {
        use crate::ws_requests::out_state::{STARTED, STOPPING};
        let now = Instant::now();
        match state {
            STARTED => self.output_timer.stream_started(now),
            STOPPING => self.output_timer.stream_stopping(),
            _ => {}
        }
    }

    pub(crate) fn output_timer_record_event(&mut self, state: &str) {
        use crate::ws_requests::out_state::{PAUSED, RESUMED, STARTED, STOPPING};
        let now = Instant::now();
        let paused = self.recording_paused();
        match state {
            STARTED => self.output_timer.record_started(now, paused),
            STOPPING => self.output_timer.record_stopping(),
            PAUSED => self.output_timer.record_paused(now),
            RESUMED => self.output_timer.record_unpaused(now),
            _ => {}
        }
    }

    fn output_timer_run(&mut self, a: Action) {
        match a {
            Action::StartStreaming => self.start_streaming(),
            Action::StopStreaming => self.stop_streaming(false),
            Action::StartRecording => self.start_recording(),
            Action::StopRecording => self.stop_recording(),
        }
    }

    /// Chaque image : échéances du minuteur.
    pub(crate) fn output_timer_tick(&mut self, ctx: &egui::Context, now: Instant) {
        let paused = self.recording_paused();
        let (actions, next) = self.output_timer.tick(now, paused);
        for a in actions {
            self.output_timer_run(a);
        }
        if let Some(t) = next {
            ctx.request_repaint_after(t.saturating_duration_since(now));
        }
    }

    /// Outils > Minuteur de sortie : montre ou cache la fenêtre
    /// (`ShowHideDialog`).
    pub(crate) fn toggle_output_timer(&mut self) {
        self.output_timer.visible = !self.output_timer.visible;
        if !self.output_timer.visible {
            self.save_output_timer();
        }
    }

    /// Fenêtre « Minuteur de sortie ».
    pub(crate) fn output_timer_window(&mut self, ctx: &egui::Context) {
        if !self.output_timer.visible {
            return;
        }
        let now = Instant::now();
        let (streaming, recording, paused) =
            (self.streaming_active(), self.recording_active(), self.recording_paused());
        let mut s = self.output_timer.settings.clone();
        let (stream_text, record_text) = {
            let (a, b) = self.output_timer.texts();
            (a.to_owned(), b.to_owned())
        };
        let (stream_on, record_on) = self.output_timer.checked();
        let mut open = true;
        let mut close = false;
        let (mut stream_click, mut record_click) = (false, false);
        crate::fenetre::Window::new("Minuteur de sortie").open(&mut open).collapsible(false).resizable(false).show(
            ctx,
            |ui| {
                let spin = |ui: &mut egui::Ui, v: &mut i64, max: i64, label: &str, name: &str| {
                    let r = ui.add(egui::DragValue::new(v).range(0..=max));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name));
                    ui.label(label);
                };
                egui::Grid::new("minuteur-de-sortie").num_columns(8).spacing([6.0, 6.0]).show(ui, |ui| {
                    ui.label("Arrêter le streaming après :");
                    spin(ui, &mut s.stream[0], 24, "Heures", "Heures de diffusion");
                    spin(ui, &mut s.stream[1], 59, "Minutes", "Minutes de diffusion");
                    spin(ui, &mut s.stream[2], 59, "Secondes", "Secondes de diffusion");
                    if ui
                        .add(egui::Button::new(if stream_on { "Arrêter" } else { "Démarrer" }).selected(stream_on))
                        .clicked()
                    {
                        stream_click = true;
                    }
                    ui.end_row();
                    ui.checkbox(&mut s.auto_stream, "Activer le minuteur de streaming à chaque fois");
                    ui.end_row();
                    ui.label("Arrêt du streaming dans :");
                    ui.label(&stream_text);
                    ui.end_row();
                    ui.label("Arrêter l'enregistrement après :");
                    spin(ui, &mut s.record[0], 24, "Heures", "Heures d'enregistrement");
                    spin(ui, &mut s.record[1], 59, "Minutes", "Minutes d'enregistrement");
                    spin(ui, &mut s.record[2], 59, "Secondes", "Secondes d'enregistrement");
                    if ui
                        .add(egui::Button::new(if record_on { "Arrêter" } else { "Démarrer" }).selected(record_on))
                        .clicked()
                    {
                        record_click = true;
                    }
                    ui.end_row();
                    ui.checkbox(&mut s.auto_record, "Activer la minuterie d'enregistrement à chaque fois");
                    ui.end_row();
                    ui.checkbox(
                        &mut s.pause_record,
                        "Mettre la minuterie en pause lorsque l'enregistrement est en pause",
                    );
                    ui.end_row();
                    ui.label("Arrêt de l'enregistrement dans :");
                    ui.label(&record_text);
                    ui.end_row();
                });
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if ui.button("Fermer").clicked() {
                            close = true;
                        }
                    },
                );
            },
        );
        if s != self.output_timer.settings {
            self.output_timer.settings = s;
        }
        if stream_click && let Some(a) = self.output_timer.stream_button(streaming, now) {
            self.output_timer_run(a);
        }
        if record_click && let Some(a) = self.output_timer.record_button(recording, paused, now) {
            self.output_timer_run(a);
        }
        if close || !open {
            // Fermer : `hide` ; la croix : `closeEvent`, `obs_frontend_save`.
            // Les réglages partent dans la collection dans les deux cas (OBS
            // les enregistre à chaque sauvegarde).
            self.output_timer.visible = false;
            self.save_output_timer();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// Clés d'OBS, absentes à 0 et décochées.
    #[test]
    fn reglages_enregistres() {
        assert_eq!(Settings::load(None), Settings::default());
        let s = Settings {
            stream: [1, 2, 3],
            record: [0, 0, 30],
            auto_stream: true,
            auto_record: false,
            pause_record: true,
        };
        let mut m = Data::new();
        m.set_obj(MODULE, s.to_data());
        assert_eq!(Settings::load(Some(&m)), s);
        let d = s.to_data();
        assert_eq!((d.get_int("streamTimerHours"), d.get_int("recordTimerSeconds")), (1, 30));
        assert!(d.get_bool("autoStartStreamTimer") && d.get_bool("pauseRecordTimer"));
    }

    /// Fenêtre cachée et « à chaque fois » décoché : le minuteur attend le
    /// bouton ; sinon il part au démarrage de la sortie et l'arrête à
    /// l'échéance ; une durée nulle vaut une seconde.
    #[test]
    fn diffusion_arretee_a_l_echeance() {
        let t0 = Instant::now();
        let mut t = OutputTimer::new(Settings { stream: [0, 0, 2], ..Settings::default() });
        t.stream_started(t0);
        assert_eq!(t.tick(at(t0, 5000), false).0, vec![]);
        assert!(t.stream.already);
        // Bouton (fenêtre ouverte) pendant la diffusion : le minuteur démarre.
        t.visible = true;
        assert_eq!(t.stream_button(true, t0), None);
        assert!(!t.stream.already && t.checked().0);
        assert_eq!(t.texts().0, "00:00:02");
        assert_eq!(t.tick(at(t0, 1000), false).0, vec![]);
        assert_eq!(t.texts().0, "00:00:01");
        assert_eq!(t.tick(at(t0, 2000), false).0, vec![Action::StopStreaming]);
        // Échue : plus rien, l'affichage tombe à zéro jusqu'à l'arrêt.
        assert_eq!(t.tick(at(t0, 3000), false).0, vec![]);
        assert_eq!(t.texts().0, "00:00:00");
        t.stream_stopping();
        assert!(!t.checked().0);
        // Second bouton, diffusion arrêtée : la démarre.
        assert_eq!(t.stream_button(false, t0), Some(Action::StartStreaming));
        // Visible : démarre seul ; durée nulle = 1 s.
        let mut v = OutputTimer::new(Settings::default());
        v.visible = true;
        v.stream_started(t0);
        assert_eq!(v.texts().0, "00:00:01");
        assert_eq!(v.tick(at(t0, 999), false).0, vec![]);
        assert_eq!(v.tick(at(t0, 1000), false).0, vec![Action::StopStreaming]);
        // Bouton pendant une diffusion minutée : l'arrête.
        let mut w = OutputTimer::new(Settings { auto_stream: true, ..Settings::default() });
        w.stream_started(t0);
        assert_eq!(w.stream_button(true, t0), Some(Action::StopStreaming));
    }

    /// Pause de l'enregistrement : le temps restant est gelé (case cochée)
    /// et reprend à la reprise ; décochée, le minuteur continue.
    #[test]
    fn enregistrement_et_pause() {
        let t0 = Instant::now();
        let base = Settings { record: [0, 1, 0], auto_record: true, pause_record: true, ..Settings::default() };
        let mut t = OutputTimer::new(base.clone());
        t.record_started(t0, false);
        assert_eq!(t.texts().1, "00:01:00");
        t.record_paused(at(t0, 20_000));
        assert_eq!(t.tick(at(t0, 90_000), true).0, vec![]);
        assert_eq!(t.texts().1, "00:00:40");
        t.record_unpaused(at(t0, 90_000));
        assert_eq!(t.tick(at(t0, 129_999), false).0, vec![]);
        assert_eq!(t.tick(at(t0, 130_000), false).0, vec![Action::StopRecording]);
        let mut u = OutputTimer::new(Settings { pause_record: false, ..base });
        u.record_started(t0, false);
        u.record_paused(at(t0, 20_000));
        assert_eq!(u.tick(at(t0, 60_000), true).0, vec![Action::StopRecording]);
        assert_eq!(hms_text(3 * 3600 + 25 * 60 + 7), "03:25:07");
    }
}
