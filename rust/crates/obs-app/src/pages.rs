//! Pages de la barre latérale : statistiques (mesures réelles du programme,
//! du disque d'enregistrement, du moteur et de l'audio) et réglages du
//! profil (lecture seule, liste fermée de clés sans secret).

use crate::App;
use crate::audio::Capture;
use crate::theme::*;
use crate::widgets::db_text;
use eframe::egui::{self, Align2, FontId, Margin, RichText, Sense, Stroke, Vec2};
use egui_phosphor::regular as icon;

pub(crate) fn page_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(medium(22.0)).color(TITLE()));
    ui.label(RichText::new(subtitle).color(ICON()));
    ui.add_space(16.0);
}

/// Carte : fond de bloc, liseré, titre avec icône.
pub(crate) fn card<R>(ui: &mut egui::Ui, glyph: &str, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(SECTION())
        .stroke(Stroke::new(1.0, BORDER()))
        .corner_radius(4.0)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).font(FontId::proportional(16.0)).color(ACCENT()));
                ui.label(RichText::new(title).font(medium(15.0)).color(TITLE()));
            });
            ui.add_space(8.0);
            add(ui)
        })
        .inner
}

/// Tuile de mesure : grande valeur, libellé dessous.
pub(crate) fn tile(ui: &mut egui::Ui, width: f32, glyph: &str, value: &str, label: &str, tip: &str) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 86.0), Sense::hover());
    let p = ui.painter();
    p.rect(rect, 4.0, SECTION(), Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
    p.text(rect.left_top() + Vec2::new(16.0, 16.0), Align2::LEFT_TOP, glyph, FontId::proportional(18.0), ACCENT());
    p.text(rect.left_top() + Vec2::new(16.0, 40.0), Align2::LEFT_TOP, value, medium(22.0), TITLE());
    p.text(rect.right_top() + Vec2::new(-16.0, 18.0), Align2::RIGHT_TOP, label, text_font(12.0), ICON());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label} : {value}")));
    resp.on_hover_text(tip);
}

pub(crate) fn kv(ui: &mut egui::Ui, k: &str, v: impl Into<String>) {
    ui.label(RichText::new(k).color(ICON()));
    ui.label(RichText::new(v.into()).color(PARAGRAPH()));
    ui.end_row();
}

/// Points de départ des compteurs de `OBSBasicStats` : trames de la
/// diffusion (`first_total`, `first_dropped`), puis images encodées,
/// ignorées, rendues et manquées (`first_encoded`…).
pub(crate) struct StatsBase {
    pub(crate) stream: [u64; 2],
    /// `None` : remis à `0xFFFFFFFF` par Reset, repris à la mesure suivante.
    pub(crate) frames: Option<[u64; 4]>,
}

impl Default for StatsBase {
    /// `InitializeValues` au lancement : les compteurs partent de zéro.
    fn default() -> Self {
        Self { stream: [0; 2], frames: Some([0; 4]) }
    }
}

impl StatsBase {
    /// `OutputLabels::Update` : une nouvelle sortie (compteurs plus bas)
    /// repart de zéro.
    pub(crate) fn stream_counts(&mut self, total: u64, dropped: u64) -> (u64, u64) {
        if total < self.stream[0] || dropped < self.stream[1] {
            self.stream = [0, 0];
        }
        (total - self.stream[0], dropped - self.stream[1])
    }

    /// `OBSBasicStats::Update` : après Reset, les compteurs repartent de
    /// leur valeur actuelle. Ils sont comptés ici par sortie (OBS les
    /// prend à la vidéo) : une paire (encodées / ignorées, rendues /
    /// manquées) plus basse que son point de départ vient d'une nouvelle
    /// sortie, qui compte depuis zéro.
    pub(crate) fn frame_counts(&mut self, now: [u64; 4]) -> [u64; 4] {
        let base = self.frames.get_or_insert(now);
        for p in [0, 2] {
            if now[p] < base[p] || now[p + 1] < base[p + 1] {
                base[p] = 0;
                base[p + 1] = 0;
            }
        }
        std::array::from_fn(|i| now[i] - base[i])
    }
}

fn size_text(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 { format!("{gb:.1} Go").replace('.', ",") } else { format!("{} Mo", bytes / (1024 * 1024)) }
}

impl App {
    pub(crate) fn stats_page(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("stats").auto_shrink(false).show(ui, |ui| {
            page_title(ui, "Statistiques", "Mesures en direct de ce programme et de ses sorties.");
            let m = &self.metrics;
            let w = ((ui.available_width() - 3.0 * 12.0) / 4.0).max(150.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let cpu = m.cpu.map_or("…".into(), |c| format!("{c:.1} %").replace('.', ","));
                tile(ui, w, icon::CPU, &cpu, "Processeur", "Part du processeur utilisée par ce programme, tous cœurs");
                let mem = m.memory.map_or("…".into(), |b| format!("{} Mo", b / (1024 * 1024)));
                tile(ui, w, icon::MEMORY, &mem, "Mémoire", "Mémoire vive utilisée par ce programme");
                tile(
                    ui,
                    w,
                    icon::MONITOR,
                    &format!("{:.0} i/s", m.fps),
                    "Interface",
                    "Passes de l'interface par seconde (chaque fenêtre ouverte en ajoute)",
                );
                let ms = format!("{:.2} ms", m.ui_ms).replace('.', ",");
                tile(
                    ui,
                    w,
                    icon::TIMER,
                    &ms,
                    "Construction d'une image",
                    "Temps moyen pour construire une image de l'interface (moyenne sur une seconde)",
                );
            });
            ui.add_space(12.0);

            ui.columns(2, |cols| {
                card(&mut cols[0], icon::HARD_DRIVES, "Disque d'enregistrement", |ui| {
                    egui::Grid::new("disque").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                        let path = self.profile.as_ref().and_then(|p| p.rec_path.clone());
                        match (&path, &self.metrics.disk) {
                            (Some(p), Some(d)) => {
                                kv(ui, "Dossier", p.display().to_string());
                                kv(ui, "Disque", d.mount.clone());
                                kv(ui, "Espace libre", format!("{} sur {}", size_text(d.free), size_text(d.total)));
                                // `Basic.Stats.DiskFullIn` : au débit de l'enregistrement.
                                if self.recording_active() && self.rec_ui.kbps > 0.0 {
                                    let secs = d.free as f64 / (self.rec_ui.kbps * 1000.0 / 8.0);
                                    let (h, m) = ((secs / 3600.0) as u64, ((secs / 60.0) as u64) % 60);
                                    kv(ui, "Disque plein dans (env.)", format!("{h} heures, {m} minutes"));
                                }
                            }
                            (Some(p), None) => {
                                kv(ui, "Dossier", p.display().to_string());
                                kv(ui, "Disque", "introuvable");
                            }
                            (None, _) => kv(ui, "Dossier", "non réglé dans le profil"),
                        }
                    });
                    if let Some(d) = &self.metrics.disk
                        && d.total > 0
                    {
                        ui.add_space(8.0);
                        let used = 1.0 - d.free as f32 / d.total as f32;
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                        ui.painter().rect_filled(r, 3.0, BORDER());
                        let c = if used > 0.9 { WARNING() } else { ACCENT() };
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(r.min, Vec2::new(r.width() * used, r.height())),
                            3.0,
                            c,
                        );
                    }
                });
                card(&mut cols[1], icon::LIGHTNING, "Moteur Rust", |ui| {
                    egui::Grid::new("moteur").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| match &self.loaded {
                        Ok(l) => {
                            let ms = format!("{:.2} ms", self.load_time.as_secs_f64() * 1000.0).replace('.', ",");
                            kv(ui, "Collection", format!("« {} », lue en {ms}", l.name));
                            let groups = l.sources.iter().filter(|s| s.is_group()).count();
                            let plain = l.sources.iter().filter(|s| !s.is_scene() && !s.is_group()).count();
                            kv(ui, "Scènes", l.order.len().to_string());
                            let sources = match groups {
                                0 => plain.to_string(),
                                1 => format!("{plain} et 1 groupe"),
                                g => format!("{plain} et {g} groupes"),
                            };
                            kv(ui, "Sources", sources);
                            kv(ui, "Filtres", l.filter_count().to_string());
                            kv(ui, "Périphériques audio globaux", l.globals.len().to_string());
                        }
                        Err(e) => kv(ui, "Collection", format!("illisible : {e}")),
                    });
                });
            });
            ui.add_space(12.0);

            // Tableau des sorties (`OBSBasicStats::OutputLabels`).
            card(ui, icon::RECORD, "Sorties", |ui| {
                egui::Grid::new("sorties").num_columns(5).spacing([28.0, 8.0]).show(ui, |ui| {
                    for h in ["Sortie", "État", "Trames perdues (réseau)", "Données transmises (total)", "Débit"] {
                        ui.label(RichText::new(h).small().color(ICON()));
                    }
                    ui.end_row();
                    ui.label(RichText::new("Diffusion (Streaming)").color(TITLE()));
                    match &self.stream_ui.stream {
                        Some(s) => {
                            use std::sync::atomic::Ordering::Relaxed;
                            let reconnecting = matches!(
                                s.stats.state(),
                                Some(
                                    crate::streaming::State::Reconnecting { .. }
                                        | crate::streaming::State::Retrying { .. }
                                )
                            );
                            let (t, c) = if reconnecting {
                                ("Reconnexion en cours", WARNING())
                            } else {
                                ("EN DIRECT", METER_GREEN())
                            };
                            ui.label(RichText::new(t).color(c));
                            let (total, dropped) = (s.stats.frames.load(Relaxed), s.stats.dropped.load(Relaxed));
                            let (total, dropped) = self.stats_base.stream_counts(total, dropped);
                            let pct = if total > 0 { dropped as f64 * 100.0 / total as f64 } else { 0.0 };
                            ui.label(
                                RichText::new(format!("{dropped} / {total} ({pct:.1}%)").replace('.', ","))
                                    .color(if dropped > 0 { WARNING() } else { PARAGRAPH() }),
                            );
                            let mb = s.stats.bytes.load(Relaxed) as f64 / (1024.0 * 1024.0);
                            ui.label(RichText::new(format!("{mb:.1} Mo").replace('.', ",")).color(PARAGRAPH()));
                            let kbps = self.stream_ui.kbps.unwrap_or(0.0);
                            ui.label(RichText::new(format!("{kbps:.0} kb/s")).color(PARAGRAPH()));
                        }
                        None => {
                            ui.label(RichText::new("Inactif").color(ICON()));
                            for _ in 0..3 {
                                ui.label(RichText::new("—").color(PARAGRAPH()));
                            }
                        }
                    }
                    ui.end_row();
                    ui.label(RichText::new("Enregistrement").color(TITLE()));
                    match &self.rec_ui.rec {
                        Some(r) => {
                            let (t, c) = if r.is_paused() {
                                ("En pause", INFO())
                            } else {
                                ("Enregistrement en cours", METER_GREEN())
                            };
                            ui.label(RichText::new(t).color(c));
                            ui.label(RichText::new("—").color(PARAGRAPH()));
                            let mb = self.rec_ui.total_bytes() as f64 / (1024.0 * 1024.0);
                            ui.label(RichText::new(format!("{mb:.1} Mo").replace('.', ",")).color(PARAGRAPH()));
                            ui.label(RichText::new(format!("{:.0} kb/s", self.rec_ui.kbps)).color(PARAGRAPH()));
                        }
                        None => {
                            ui.label(RichText::new("Inactif").color(ICON()));
                            for _ in 0..3 {
                                ui.label(RichText::new("—").color(PARAGRAPH()));
                            }
                        }
                    }
                    ui.end_row();
                });
                // `SkippedFrames`, `MissedFrames` : d'après la sortie active
                // (la diffusion d'abord).
                use std::sync::atomic::Ordering::Relaxed;
                let counts = match (&self.stream_ui.stream, &self.rec_ui.rec) {
                    (Some(s), _) => Some((
                        s.stats.skipped.load(Relaxed),
                        s.stats.lagged.load(Relaxed),
                        s.stats.frames.load(Relaxed),
                    )),
                    (None, Some(r)) => Some((
                        r.stats.skipped.load(Relaxed),
                        r.stats.lagged.load(Relaxed),
                        r.stats.frames.load(Relaxed),
                    )),
                    (None, None) => None,
                };
                if let Some((skipped, lag, total)) = counts {
                    ui.add_space(8.0);
                    let [encoded, skipped, rendered, lag] = self.stats_base.frame_counts([total, skipped, total, lag]);
                    // Les images répétées sont encodées ; les ignorées non.
                    for (label, n, all) in [
                        ("Images ignorées (à cause d'un retard d'encodage)", skipped, encoded + skipped),
                        ("Images manquées (à cause d'un retard de rendu)", lag, rendered),
                    ] {
                        let pct = if all > 0 { n as f64 * 100.0 / all as f64 } else { 0.0 };
                        ui.label(
                            RichText::new(format!(
                                "{label} : {n} / {all} ({})",
                                format!("{pct:.1} %").replace('.', ",")
                            ))
                            .color(if n > 0 { WARNING() } else { PARAGRAPH() }),
                        );
                    }
                }
            });
            ui.add_space(12.0);

            card(ui, icon::WAVEFORM, "Audio", |ui| {
                if self.strips.is_empty() {
                    ui.label(RichText::new("Aucune source audio dans la scène affichée.").color(ICON()));
                    return;
                }
                egui::Grid::new("audio").num_columns(6).spacing([28.0, 8.0]).striped(false).show(ui, |ui| {
                    for h in ["Source", "État", "Format", "Crête d'entrée", "Volume", "Filtres"] {
                        ui.label(RichText::new(h).small().color(ICON()));
                    }
                    ui.end_row();
                    for s in &self.strips {
                        ui.label(RichText::new(&s.name).color(TITLE()));
                        let (state, c) = match &s.capture {
                            Capture::Live { .. } => ("Mesuré en direct".to_owned(), METER_GREEN()),
                            Capture::NotPorted(w) => (format!("Pas encore de moteur ({w})"), ICON()),
                            Capture::Waiting(w) => (format!("Aucun son reçu ({w})"), ICON()),
                            Capture::Failed(e) => (e.clone(), INFO()),
                        };
                        ui.label(RichText::new(state).color(c));
                        let fmt = match &s.capture {
                            Capture::Live { rate, channels } => {
                                format!(
                                    "{} kHz · {channels} canal{}",
                                    rate / 1000,
                                    if *channels > 1 { "aux" } else { "" }
                                )
                            }
                            _ => "—".into(),
                        };
                        ui.label(RichText::new(fmt).color(PARAGRAPH()));
                        let peak = if s.is_live() { db_text(s.loudest_input()) } else { "—".into() };
                        ui.label(RichText::new(peak).color(PARAGRAPH()));
                        let vol = if s.muted { "coupé".to_owned() } else { db_text(s.fader.db()) };
                        ui.label(RichText::new(vol).color(if s.muted { WARNING() } else { PARAGRAPH() }));
                        let (applied, skipped) = s.filter_lists();
                        ui.vertical(|ui| {
                            if applied.is_empty() && skipped.is_empty() {
                                ui.label(RichText::new("—").color(PARAGRAPH()));
                            }
                            if !applied.is_empty() {
                                ui.label(RichText::new(applied.join(", ")).color(PARAGRAPH()))
                                    .on_hover_text("Appliqués avant le vumètre, au bit près comme OBS");
                            }
                            if !skipped.is_empty() {
                                ui.label(RichText::new(format!("Ignorés : {}", skipped.join(", "))).color(WARNING()))
                                    .on_hover_text("Pas encore portés, ou pas avec ces réglages");
                            }
                        });
                        ui.end_row();
                    }
                });
            });
            ui.add_space(12.0);
            // Bouton « Réinitialiser » du bas de `OBSBasicStats`.
            if ui.button(format!("{}  Réinitialiser", icon::ARROW_COUNTER_CLOCKWISE)).clicked() {
                self.reset_stats();
            }
        });
    }

    /// `OBSBasicStats::Reset` (bouton et raccourci « Réinitialiser les
    /// statistiques ») : les compteurs repartent de leur valeur actuelle.
    pub(crate) fn reset_stats(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        self.stats_base.frames = None;
        // `OutputLabels::Reset` : rien sans sortie de diffusion.
        if let Some(s) = &self.stream_ui.stream {
            self.stats_base.stream = [s.stats.frames.load(Relaxed), s.stats.dropped.load(Relaxed)];
        }
    }

    pub(crate) fn settings_page(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("reglages").auto_shrink(false).show(ui, |ui| {
            let Some(p) = self.profile.clone() else {
                page_title(ui, "Réglages", "Aucun profil d'OBS trouvé.");
                return;
            };
            page_title(
                ui,
                "Réglages",
                &format!(
                    "Profil « {} ». Les réglages s'enregistrent comme dans OBS (basic.ini, service.json, \
                     user.ini) ; la clé de stream reste masquée tant qu'on ne demande pas à la voir, et les jetons \
                     de compte ne sont jamais lus.",
                    p.name
                ),
            );
            self.settings_editor(ui);
            if self.settings.as_ref().is_some_and(|s| s.tab != crate::settings::Tab::Summary) {
                return;
            }
            self.settings_summary(ui);
        });
    }

    /// Résumé du profil (dernière page).
    pub(crate) fn settings_summary(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.profile.clone() else { return };
        {
            ui.columns(3, |cols| {
                for (col, (group, glyph)) in cols.iter_mut().zip([
                    ("Vidéo", icon::MONITOR),
                    ("Audio", icon::SPEAKER_HIGH),
                    ("Sortie", icon::EXPORT),
                ]) {
                    card(col, glyph, group, |ui| {
                        egui::Grid::new(group).num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                            for (_, k, v) in p.rows.iter().filter(|(g, _, _)| *g == group) {
                                ui.label(RichText::new(*k).color(ICON()));
                                ui.add(egui::Label::new(RichText::new(v).color(PARAGRAPH())).wrap());
                                ui.end_row();
                            }
                        });
                    });
                }
            });
            ui.add_space(12.0);
            card(ui, icon::FOLDER_OPEN, "Fichiers", |ui| {
                egui::Grid::new("fichiers").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                    if let Some(d) = &self.dir {
                        kv(ui, "Dossier de configuration", d.display().to_string());
                    }
                    if let Some(c) = &self.collection {
                        kv(ui, "Collection de scènes", c.display().to_string());
                    }
                    if let (Some(d), Some(pd)) = (&self.dir, &self.profile_dir) {
                        kv(ui, "Profil", d.join("basic/profiles").join(pd).display().to_string());
                    }
                });
                ui.add_space(10.0);
                if let (Some(d), Some(pd)) = (self.dir.clone(), self.profile_dir.clone()) {
                    let b = egui::Button::new(
                        RichText::new(format!("{}  Ouvrir le dossier du profil", icon::FOLDER_OPEN)).color(TITLE()),
                    )
                    .fill(BORDER());
                    if ui.add(b).clicked() {
                        let _ = std::process::Command::new("explorer").arg(d.join("basic/profiles").join(pd)).spawn();
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod stats_tests {
    use super::StatsBase;

    /// Depuis le lancement, puis depuis « Réinitialiser » ; une nouvelle
    /// sortie (compteurs plus bas) compte depuis zéro.
    #[test]
    fn reinitialiser_les_statistiques() {
        let mut b = StatsBase::default();
        assert_eq!(b.stream_counts(100, 4), (100, 4));
        assert_eq!(b.frame_counts([100, 2, 100, 3]), [100, 2, 100, 3]);
        // Reset avec la diffusion à 100 trames dont 4 perdues.
        b.stream = [100, 4];
        b.frames = None;
        assert_eq!(b.frame_counts([100, 2, 100, 3]), [0, 0, 0, 0]);
        assert_eq!(b.stream_counts(160, 5), (60, 1));
        assert_eq!(b.frame_counts([160, 2, 160, 7]), [60, 0, 60, 4]);
        // Nouvelle sortie.
        assert_eq!(b.stream_counts(10, 0), (10, 0));
        assert_eq!(b.frame_counts([10, 0, 10, 1]), [10, 0, 10, 1]);
    }
}
