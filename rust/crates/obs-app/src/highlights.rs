//! Moments forts, comme le Highlighter de Streamlabs : les clips gardés
//! par le tampon de relecture (et ceux qu'on ajoute) sont listés avec leur
//! vignette ; on choisit lesquels garder, leur ordre, leur début et leur
//! fin, puis le logiciel les assemble en une seule vidéo. L'assemblage
//! décode chaque morceau et le réencode (x264 et AAC du FFmpeg d'OBS) : la
//! coupe tombe à l'image près, quels que soient les images clés, la taille
//! ou la fréquence du son des clips.

use crate::App;
use crate::pages::page_title;
use crate::theme::*;
use eframe::egui::{self, Color32, RichText, Vec2};
use egui_phosphor::regular as icon;
use obs_platform::encode::{AudioSpec, ColorSpace, MediaFrame, MediaReader, Spec, VideoSpec, Writer};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

/// Fréquence et canaux du son exporté.
const RATE: u32 = 48000;

/// Un clip de la liste.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    pub path: String,
    /// Gardé dans la vidéo.
    pub enabled: bool,
    /// Début et fin gardés, en secondes (`end` 0 : jusqu'au bout).
    pub start: f64,
    pub end: f64,
    /// Durée du fichier, en secondes (0 : pas encore lue).
    pub duration: f64,
}

impl Default for Clip {
    fn default() -> Self {
        Self { path: String::new(), enabled: true, start: 0.0, end: 0.0, duration: 0.0 }
    }
}

impl Clip {
    pub fn new(path: &str) -> Self {
        Self { path: path.to_owned(), ..Self::default() }
    }

    /// Fin gardée, bornée par la durée.
    pub fn stop(&self) -> f64 {
        if self.end <= 0.0 || (self.duration > 0.0 && self.end > self.duration) { self.duration } else { self.end }
    }

    /// Longueur gardée.
    pub fn kept(&self) -> f64 {
        (self.stop() - self.start).max(0.0)
    }

    pub fn name(&self) -> String {
        Path::new(&self.path).file_name().map_or(self.path.clone(), |n| n.to_string_lossy().into_owned())
    }
}

/// Fichier d'un clip : le conteneur a pu changer depuis (conversion
/// automatique du tampon de relecture en MP4).
fn existing(path: &str) -> Option<String> {
    let p = Path::new(path);
    if p.is_file() {
        return Some(path.to_owned());
    }
    ["mp4", "mov", "mkv"]
        .iter()
        .map(|e| p.with_extension(e))
        .find(|c| c.is_file())
        .map(|c| c.to_string_lossy().into_owned())
}

/// Durée d'un média, en secondes.
pub fn probe_duration(bin: &Path, path: &str) -> Option<f64> {
    let r = MediaReader::open(bin, path, "", "", None).ok()?;
    let d = r.duration_us();
    (d > 0).then_some(d as f64 / 1e6)
}

/// Assemble les morceaux `(fichier, début, fin)` (secondes) dans `out`.
/// `progress` reçoit l'avancement de 0 à 1 et rend faux pour arrêter.
pub fn export(
    bin: &Path,
    parts: &[(String, f64, f64)],
    out: &str,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(), String> {
    let total: f64 = parts.iter().map(|(_, s, e)| (e - s).max(0.0)).sum();
    if parts.is_empty() || total <= 0.0 {
        return Err("aucun morceau à assembler".into());
    }
    // Taille, cadence et présence du son d'après le premier clip.
    let (mut width, mut height, mut fps) = (0, 0, 30);
    let mut audio = false;
    for (path, _, _) in parts {
        let mut r = MediaReader::open(bin, path, "", "", None).map_err(|e| format!("{path} : {e}"))?;
        audio |= r.has(false);
        if width == 0
            && let Some(MediaFrame::Video { width: w, height: h, duration, .. }) = r.next(true)
        {
            (width, height) = (w & !1, h & !1);
            if duration > 0 {
                let f = 1e9 / duration as f64;
                fps = [24, 25, 30, 50, 60]
                    .into_iter()
                    .min_by_key(|c| ((f - f64::from(*c)).abs() * 100.0) as i64)
                    .unwrap_or(30);
            }
        }
    }
    if width == 0 {
        return Err("aucune image dans les clips".into());
    }
    let spec = Spec {
        url: out.to_owned(),
        format: None,
        muxer: String::new(),
        video: Some(VideoSpec {
            codec: "libx264".into(),
            width,
            height,
            fps: (fps, 1),
            options: vec![("preset".into(), "veryfast".into()), ("crf".into(), "20".into())],
            color: ColorSpace::Bt709,
            full_range: false,
            pix_fmt: "yuv420p".into(),
        }),
        audio: if audio {
            vec![AudioSpec {
                codec: "aac".into(),
                sample_rate: RATE,
                channels: 2,
                bitrate: 192,
                title: String::new(),
                options: Vec::new(),
            }]
        } else {
            Vec::new()
        },
    };
    let mut w = Writer::open(bin, &spec)?;
    let mut offset = 0.0;
    let mut last_frame: i64 = -1;
    for (path, start, end) in parts {
        let (start, end) = (*start, *end);
        if end <= start {
            continue;
        }
        let mut r = MediaReader::open(bin, path, "", "", None).map_err(|e| format!("{path} : {e}"))?;
        let base = r.start_us() as f64 / 1e6;
        // Image : celle de chaque instant de sortie, prise dans le clip.
        r.seek(((start + base) * 1e6) as i64);
        while let Some(f) = r.next(true) {
            let MediaFrame::Video { width: fw, height: fh, rgba, pts, .. } = f else { continue };
            let t = pts.map_or(0.0, |p| p as f64 / 1e9) - base;
            if t < start - 1e-3 {
                continue;
            }
            if t >= end {
                break;
            }
            let n = ((offset + t - start) * f64::from(fps)).round() as i64;
            if n <= last_frame {
                continue;
            }
            w.video(&rgba, fw, fh, n)?;
            last_frame = n;
            if !progress(((offset + t - start) / total) as f32) {
                return Err("assemblage arrêté".into());
            }
        }
        // Son : les échantillons du morceau, à la suite.
        if audio {
            let mut written: i64 = (offset * f64::from(RATE)).round() as i64;
            let stop = ((offset + end - start) * f64::from(RATE)).round() as i64;
            let mut resampler: Option<(u32, usize, obs_platform::resample::Resampler)> = None;
            r.seek(((start + base) * 1e6) as i64);
            while written < stop {
                let Some(f) = r.next(false) else { break };
                let MediaFrame::Audio { rate, planes, pts, .. } = f else { continue };
                if planes.is_empty() || rate == 0 {
                    continue;
                }
                let t = pts.map_or(0.0, |p| p as f64 / 1e9) - base;
                let frames = planes[0].len();
                // Morceau de ce bloc dans [début, fin].
                let skip = (((start - t) * f64::from(rate)).ceil().max(0.0) as usize).min(frames);
                let keep_until = (((end - t) * f64::from(rate)).floor().max(0.0) as usize).min(frames);
                if keep_until <= skip {
                    if t >= end {
                        break;
                    }
                    continue;
                }
                let cut: Vec<&[f32]> = planes.iter().map(|p| &p[skip..keep_until]).collect();
                let n = keep_until - skip;
                let stereo: Vec<Vec<f32>> = if rate == RATE {
                    match cut.len() {
                        1 => vec![cut[0].to_vec(), cut[0].to_vec()],
                        _ => vec![cut[0].to_vec(), cut[1].to_vec()],
                    }
                } else {
                    let ch = cut.len();
                    if resampler.as_ref().is_none_or(|(r0, c0, _)| *r0 != rate || *c0 != ch) {
                        let rs = obs_platform::resample::Resampler::new(bin, rate, ch, RATE, 2)
                            .ok_or("rééchantillonnage impossible")?;
                        resampler = Some((rate, ch, rs));
                    }
                    resampler.as_mut().expect("créé").2.convert(&cut, n)
                };
                let len = stereo[0].len() as i64;
                let take = len.min(stop - written).max(0) as usize;
                if take > 0 {
                    w.audio(0, &[&stereo[0][..take], &stereo[1][..take]], written)?;
                    written += take as i64;
                }
            }
        }
        offset += end - start;
    }
    progress(1.0);
    w.finish()
}

/// Clip lu à part : fichier, première image (RGBA), durée.
type Probed = (String, Option<(u32, u32, Vec<u8>)>, Option<f64>);

/// L'assemblage en cours.
struct Export {
    out: String,
    progress: Arc<Mutex<f32>>,
    cancel: Arc<AtomicBool>,
    done: Receiver<Result<(), String>>,
}

pub(crate) struct Highlights {
    pub clips: Vec<Clip>,
    saved: Vec<Clip>,
    persist: bool,
    /// Fichier de la vidéo assemblée.
    pub out: String,
    export: Option<Export>,
    /// Dernier résultat : fichier écrit, ou erreur.
    pub result: Option<Result<String, String>>,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    thumb_rx: Option<Receiver<Probed>>,
    thumb_tx: std::sync::mpsc::Sender<Probed>,
}

impl Highlights {
    pub fn new(persist: bool) -> Self {
        let clips: Vec<Clip> = if persist { load().unwrap_or_default() } else { Vec::new() };
        let (tx, rx) = channel();
        Self {
            saved: clips.clone(),
            clips,
            persist,
            out: String::new(),
            export: None,
            result: None,
            thumbs: HashMap::new(),
            thumb_rx: Some(rx),
            thumb_tx: tx,
        }
    }

    /// Clip ajouté au bout de la liste (une seule fois).
    pub fn add(&mut self, path: &str) {
        if !self.clips.iter().any(|c| c.path == path) {
            self.clips.push(Clip::new(path));
        }
    }

    pub fn exporting(&self) -> Option<f32> {
        self.export.as_ref().map(|e| *e.progress.lock().unwrap_or_else(|p| p.into_inner()))
    }

    fn save_if_changed(&mut self) {
        if self.persist && self.clips != self.saved {
            if let Some(p) = path() {
                let _ = std::fs::write(p, serde_json::to_string_pretty(&self.clips).unwrap_or_default());
            }
            self.saved = self.clips.clone();
        }
    }
}

fn path() -> Option<PathBuf> {
    let d = crate::journal::data_dir()?;
    std::fs::create_dir_all(&d).ok()?;
    Some(d.join("moments.json"))
}

fn load() -> Option<Vec<Clip>> {
    serde_json::from_str(&std::fs::read_to_string(path()?).ok()?).ok()
}

/// Vignette de 192 pixels de large (plus proche voisin).
pub(crate) fn thumb(w: u32, h: u32, rgba: &[u8]) -> egui::ColorImage {
    let tw = 192usize;
    let th = ((h as usize * tw) / w.max(1) as usize).max(1);
    let mut out = vec![0u8; tw * th * 4];
    for y in 0..th {
        for x in 0..tw {
            let sx = x * w as usize / tw;
            let sy = y * h as usize / th;
            let s = (sy * w as usize + sx) * 4;
            out[(y * tw + x) * 4..][..4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([tw, th], &out)
}

fn secs(s: f64) -> String {
    let t = s.max(0.0);
    format!("{}:{:04.1}", (t / 60.0) as u64, t % 60.0).replace('.', ",")
}

impl App {
    /// Chaque image : vignettes et durées lues, assemblage suivi.
    pub(crate) fn highlights_tick(&mut self, ctx: &egui::Context) {
        let h = &mut self.highlights;
        if let Some(rx) = &h.thumb_rx {
            while let Ok((p, img, dur)) = rx.try_recv() {
                let tex = img
                    .map(|(w, hh, px)| ctx.load_texture(format!("moment-{p}"), thumb(w, hh, &px), Default::default()));
                h.thumbs.insert(p.clone(), tex);
                for c in h.clips.iter_mut().filter(|c| c.path == p) {
                    if let Some(d) = dur {
                        c.duration = d;
                    }
                }
            }
        }
        // Clips nouveaux : vignette et durée lues à part.
        if let Some(bin) = crate::replay::bin_dir() {
            for c in &h.clips {
                if h.thumbs.contains_key(&c.path) {
                    continue;
                }
                h.thumbs.insert(c.path.clone(), None);
                let (tx, p, bin) = (h.thumb_tx.clone(), c.path.clone(), bin.clone());
                let _ = std::thread::Builder::new().name("vignette".into()).spawn(move || {
                    let file = existing(&p);
                    let img = file.as_deref().and_then(|f| obs_platform::encode::first_frame(&bin, f));
                    let dur = file.as_deref().and_then(|f| probe_duration(&bin, f));
                    let _ = tx.send((p, img, dur));
                });
            }
        }
        if let Some(e) = &h.export
            && let Ok(r) = e.done.try_recv()
        {
            let out = e.out.clone();
            h.export = None;
            match &r {
                Ok(()) => log::info!("Highlights exported"),
                Err(err) => log::warn!("Highlights export: {err}"),
            }
            h.result = Some(r.map(|()| out));
        }
        if h.export.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        h.save_if_changed();
    }

    /// Lance l'assemblage des clips gardés.
    pub(crate) fn start_highlights_export(&mut self) {
        let h = &mut self.highlights;
        let Some(bin) = crate::replay::bin_dir() else {
            h.result = Some(Err("FFmpeg d'OBS introuvable".into()));
            return;
        };
        let parts: Vec<(String, f64, f64)> = h
            .clips
            .iter()
            .filter(|c| c.enabled && c.kept() > 0.0)
            .filter_map(|c| existing(&c.path).map(|p| (p, c.start, c.stop())))
            .collect();
        if parts.is_empty() || h.out.trim().is_empty() {
            h.result = Some(Err("aucun clip gardé, ou fichier de sortie vide".into()));
            return;
        }
        let out = h.out.trim().to_owned();
        let progress = Arc::new(Mutex::new(0.0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (p2, c2, o2) = (progress.clone(), cancel.clone(), out.clone());
        log::info!("Highlights: exporting {} clips", parts.len());
        let _ = std::thread::Builder::new().name("moments-forts".into()).spawn(move || {
            let r = export(&bin, &parts, &o2, &mut |f| {
                *p2.lock().unwrap_or_else(|e| e.into_inner()) = f;
                !c2.load(Ordering::Relaxed)
            });
            if r.is_err() {
                let _ = std::fs::remove_file(&o2);
            }
            let _ = tx.send(r);
        });
        h.result = None;
        h.export = Some(Export { out, progress, cancel, done: rx });
    }

    pub(crate) fn highlights_page(&mut self, ui: &mut egui::Ui) {
        if self.highlights.out.is_empty() {
            let dir = self.profile.as_ref().and_then(|p| p.rec_path.clone()).unwrap_or_default();
            let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M");
            self.highlights.out = dir.join(format!("Moments forts {stamp}.mp4")).to_string_lossy().into_owned();
        }
        let mut export = false;
        egui::ScrollArea::vertical().id_salt("moments").auto_shrink(false).show(ui, |ui| {
            page_title(
                ui,
                "Moments forts",
                "Les clips du tampon de relecture, à trier et raccourcir, assemblés en une seule vidéo.",
            );
            let h = &mut self.highlights;
            let busy = h.exporting();
            ui.horizontal(|ui| {
                if ui.button(format!("{}  Ajouter des clips…", icon::PLUS)).clicked()
                    && let Some(files) =
                        rfd::FileDialog::new().add_filter("Vidéos", &["mp4", "mkv", "mov", "flv", "ts"]).pick_files()
                {
                    for f in files {
                        h.add(&f.to_string_lossy());
                    }
                }
                let kept: f64 = h.clips.iter().filter(|c| c.enabled).map(Clip::kept).sum();
                let n = h.clips.iter().filter(|c| c.enabled).count();
                ui.label(
                    RichText::new(format!(
                        "{n} clip{} gardé{} · {}",
                        if n > 1 { "s" } else { "" },
                        if n > 1 { "s" } else { "" },
                        secs(kept)
                    ))
                    .color(ICON()),
                );
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Vidéo assemblée");
                let r = ui.add(egui::TextEdit::singleline(&mut h.out).desired_width(520.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Vidéo assemblée"));
                if ui.button("Changer…").clicked()
                    && let Some(f) = rfd::FileDialog::new()
                        .add_filter("MP4", &["mp4"])
                        .set_file_name("Moments forts.mp4")
                        .save_file()
                {
                    h.out = f.to_string_lossy().into_owned();
                }
                match busy {
                    Some(p) => {
                        ui.add(egui::ProgressBar::new(p).desired_width(160.0).show_percentage());
                        if ui.button("Arrêter").clicked()
                            && let Some(e) = &h.export
                        {
                            e.cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    None => {
                        let any = h.clips.iter().any(|c| c.enabled && c.kept() > 0.0);
                        let b =
                            ui.add_enabled(any, egui::Button::new(format!("{}  Assembler la vidéo", icon::FILM_STRIP)));
                        b.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, b.enabled(), "Assembler la vidéo")
                        });
                        export = b.clicked();
                    }
                }
            });
            match &h.result {
                Some(Ok(p)) => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{}  Vidéo écrite : {p}", icon::CHECK_CIRCLE)).color(METER_GREEN()),
                        );
                        if ui.button("Ouvrir le dossier").clicked()
                            && let Some(d) = Path::new(p).parent()
                        {
                            crate::help::open_folder(d);
                        }
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(WARNING()));
                }
                None => {}
            }
            ui.add_space(12.0);
            if h.clips.is_empty() {
                ui.label(
                    RichText::new(
                        "Aucun clip pour l'instant : lancez le tampon de relecture et sauvegardez les moments à garder \
                         (bouton ou raccourci), ils arrivent ici.",
                    )
                    .color(ICON()),
                );
                return;
            }
            let mut action: Option<(usize, &str)> = None;
            let n = h.clips.len();
            for i in 0..n {
                let tex =
                    h.thumbs.get(&h.clips[i].path).and_then(|t| t.as_ref().map(|t| (t.id(), t.resolution_vec2())));
                let c = &mut h.clips[i];
                let missing = existing(&c.path).is_none();
                egui::Frame::new()
                    .fill(SECTION())
                    .stroke(egui::Stroke::new(1.0, BORDER()))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let size = Vec2::new(160.0, 90.0);
                            match tex {
                                Some((id, s)) => {
                                    let h2 = (160.0 * s.y / s.x).min(90.0);
                                    ui.add(egui::Image::new((id, Vec2::new(160.0, h2))));
                                }
                                None => {
                                    let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                    ui.painter().rect_filled(r, 3.0, Color32::BLACK);
                                    ui.painter().text(
                                        r.center(),
                                        egui::Align2::CENTER_CENTER,
                                        icon::FILM_STRIP,
                                        egui::FontId::proportional(22.0),
                                        ICON(),
                                    );
                                }
                            }
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    let name = c.name();
                                    let r = ui.checkbox(&mut c.enabled, RichText::new(&name).color(TITLE()));
                                    r.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::Role::CheckBox,
                                            true,
                                            c.enabled,
                                            format!("Garder {name}"),
                                        )
                                    });
                                    if missing {
                                        ui.label(RichText::new("fichier introuvable").small().color(WARNING()));
                                    } else if c.duration > 0.0 {
                                        ui.label(RichText::new(secs(c.duration)).small().color(ICON()));
                                    }
                                });
                                let max = c.duration.max(0.1);
                                if c.end <= 0.0 && c.duration > 0.0 {
                                    c.end = c.duration;
                                }
                                ui.horizontal(|ui| {
                                    ui.label("Début");
                                    let r = ui.add(
                                        egui::Slider::new(&mut c.start, 0.0..=max)
                                            .step_by(0.1)
                                            .custom_formatter(|v, _| secs(v)),
                                    );
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Slider,
                                            true,
                                            format!("Début de {}", c.path),
                                        )
                                    });
                                    ui.label("Fin");
                                    let r = ui.add(
                                        egui::Slider::new(&mut c.end, 0.0..=max)
                                            .step_by(0.1)
                                            .custom_formatter(|v, _| secs(v)),
                                    );
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Slider,
                                            true,
                                            format!("Fin de {}", c.path),
                                        )
                                    });
                                    if c.end > 0.0 && c.start > c.end {
                                        c.start = c.end;
                                    }
                                    ui.label(
                                        RichText::new(format!("gardé : {}", secs(c.kept()))).small().color(ICON()),
                                    );
                                });
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(i > 0, egui::Button::new(icon::ARROW_UP))
                                        .on_hover_text("Plus tôt")
                                        .clicked()
                                    {
                                        action = Some((i, "haut"));
                                    }
                                    if ui
                                        .add_enabled(i + 1 < n, egui::Button::new(icon::ARROW_DOWN))
                                        .on_hover_text("Plus tard")
                                        .clicked()
                                    {
                                        action = Some((i, "bas"));
                                    }
                                    if ui
                                        .button(format!("{}  Retirer de la liste", icon::X))
                                        .on_hover_text("Le fichier reste sur le disque")
                                        .clicked()
                                    {
                                        action = Some((i, "retirer"));
                                    }
                                });
                            });
                        });
                    });
                ui.add_space(6.0);
            }
            match action {
                Some((i, "haut")) => h.clips.swap(i, i - 1),
                Some((i, "bas")) => h.clips.swap(i, i + 1),
                Some((i, _)) => {
                    h.clips.remove(i);
                }
                None => {}
            }
        });
        if export {
            self.start_highlights_export();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longueurs_gardees() {
        let mut c = Clip::new("a.mkv");
        c.duration = 12.0;
        assert_eq!(c.kept(), 12.0);
        c.start = 2.0;
        c.end = 20.0;
        assert_eq!(c.stop(), 12.0);
        assert_eq!(c.kept(), 10.0);
        c.end = 5.5;
        assert_eq!(c.kept(), 3.5);
        assert_eq!(secs(75.25), "1:15,2");
    }
}
