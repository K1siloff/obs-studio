//! Les trois blocs sous l'aperçu : scènes, sources, mixeur audio.

use crate::App;
use crate::audio::{Capture, Strip};
use crate::filters_ui::StripAction;
use crate::model::{self, Loaded};
use crate::theme::*;
use crate::widgets::{
    TICKS_H, TICKS_V, db_text, fader, header, icon_button, meter, meter_extent, row, row_ex, section_box,
};
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke};
use egui_phosphor::regular as icon;
use obs_scene::SceneItem;
use std::path::PathBuf;

pub fn source_icon(id: &str) -> &'static str {
    match id {
        "scene" => icon::FILM_SLATE,
        "group" => icon::FOLDER,
        "game_capture" => icon::GAME_CONTROLLER,
        "window_capture" => icon::APP_WINDOW,
        "monitor_capture" => icon::MONITOR,
        "browser_source" => icon::GLOBE,
        "image_source" | "slideshow" | "slideshow_v2" => icon::IMAGE,
        "dshow_input" => icon::VIDEO_CAMERA,
        "wasapi_input_capture" => icon::MICROPHONE,
        "wasapi_output_capture" | "wasapi_process_output_capture" => icon::SPEAKER_HIGH,
        "ffmpeg_source" | "vlc_source" => icon::FILM_STRIP,
        "color_source" => icon::PALETTE,
        "text_gdiplus" | "text_ft2_source" => icon::TEXT_T,
        _ => icon::SQUARE,
    }
}

pub(crate) fn filter_label(id: &str) -> &str {
    match id {
        "noise_suppress_filter" | "noise_suppress_filter_v2" => "Suppression du bruit",
        "noise_gate_filter" => "Noise gate",
        "gain_filter" => "Gain",
        "compressor_filter" => "Compresseur",
        "limiter_filter" => "Limiteur",
        "expander_filter" => "Expandeur",
        "upward_compressor_filter" => "Compresseur ascendant",
        "invert_polarity_filter" => "Inverser la polarité",
        "basic_eq_filter" => "Égaliseur 3 bandes",
        "vst_filter" => "Plugin VST 2",
        "color_filter" | "color_filter_v2" => "Correction des couleurs",
        "chroma_key_filter" | "chroma_key_filter_v2" => "Incrustation (chroma key)",
        "color_key_filter" | "color_key_filter_v2" => "Incrustation par couleur",
        "luma_key_filter" | "luma_key_filter_v2" => "Incrustation par luminance",
        "crop_filter" => "Rogner / remplir",
        "mask_filter" | "mask_filter_v2" => "Masque d'image",
        "sharpness_filter" | "sharpness_filter_v2" => "Netteté",
        "scroll_filter" => "Défilement",
        "scale_filter" => "Mise à l'échelle",
        "async_delay_filter" => "Délai vidéo",
        "gpu_delay" => "Délai de rendu",
        "hdr_tonemap_filter" => "Mappage HDR",
        "nv_greenscreen_filter" | "nvidia_greenscreen_filter" => "Suppression d'arrière-plan",
        other => other,
    }
}

/// Ce que la liste des sources demande à l'application.
#[derive(Default)]
struct SourceActions {
    select: Option<Option<String>>,
    toggle_group: Option<(String, i64)>,
}

/// Un groupe est-il déplié ? (OBS enregistre `collapsed` dans les réglages
/// privés de l'élément ; un clic sur le triangle l'inverse ici.)
fn group_open(item: &SceneItem, toggled: bool) -> bool {
    !item.private_settings.get_bool("collapsed") ^ toggled
}

impl App {
    pub(crate) fn scenes_dock(&mut self, ui: &mut egui::Ui) {
        let current = self.collection.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned());
        let mut choice: Option<PathBuf> = None;
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            // Le titre est la collection active, comme un menu déroulant.
            let title = current.clone().unwrap_or_else(|| "Scènes".into());
            let resp = ui.add(
                egui::Button::new(
                    RichText::new(format!("{title}  {}", icon::CARET_DOWN)).font(medium(16.0)).color(TITLE),
                )
                .frame(false),
            );
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(220.0);
                ui.label(RichText::new("Collections de scènes").small().color(ICON));
                for (name, path) in &self.collections {
                    let sel = current.as_deref() == Some(name.as_str());
                    let label = if sel { format!("{}  {name}", icon::CHECK) } else { format!("      {name}") };
                    if ui.add(egui::Button::new(label).frame(false)).clicked() {
                        choice = Some(path.clone());
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Ok(l) = &self.loaded {
                    ui.label(RichText::new(plural(l.order.len(), "scène", "scènes")).small().color(ICON));
                }
            });
        });
        ui.add_space(4.0);
        if let Some(p) = choice
            && Some(&p) != self.collection.as_ref()
        {
            self.open(p);
        }
        let Ok(l) = &self.loaded else { return };
        let mut picked = None;
        let mut go = false;
        let order = l.order.clone();
        let (program, studio) = (self.program.clone(), self.studio);
        section_box(ui, "scenes", false, |ui| {
            for name in &order {
                let right: Vec<(&str, Color32, &str)> =
                    if *name == program { vec![(icon::BROADCAST, WARNING, "Scène au programme")] } else { vec![] };
                let r = row(ui, *name == self.scene, 0.0, icon::FILM_SLATE, name, &right, false);
                let r = if studio { r.on_hover_text("Double-clic : transition vers le programme") } else { r };
                if r.clicked() {
                    picked = Some(name.clone());
                }
                if studio && r.double_clicked() {
                    picked = Some(name.clone());
                    go = true;
                }
            }
        });
        if let Some(s) = picked {
            if s != self.scene {
                self.pick_scene(s);
            }
            if go {
                self.transition();
            }
        }
    }

    pub(crate) fn sources_dock(&mut self, ui: &mut egui::Ui) {
        let Ok(l) = &self.loaded else { return };
        let items = l.scene(&self.scene).map(|(_, s)| s.items.clone()).unwrap_or_default();
        header(ui, "", |ui| {
            ui.label(RichText::new(plural(items.len(), "élément", "éléments")).small().color(ICON));
        });
        let auto = self.shot.as_ref().and_then(|s| s.select);
        let selected = self.selected.clone();
        let toggled = &self.group_toggled;
        let mut act = SourceActions::default();
        section_box(ui, "sources", false, |ui| {
            if items.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("   Cette scène est vide.").color(ICON));
            }
            let mut index = 0;
            for item in items.iter().rev() {
                source_row(ui, l, item, 0.0, selected.as_deref(), toggled, auto, &mut index, &mut act);
            }
        });
        if let Some(s) = act.select {
            self.selected = s;
        }
        if let Some(k) = act.toggle_group
            && !self.group_toggled.remove(&k)
        {
            self.group_toggled.insert(k);
        }
    }

    pub(crate) fn mixer_dock(&mut self, ui: &mut egui::Ui) {
        let mut vertical = self.mixer_vertical;
        header(ui, "", |ui| {
            let (g, tip) = if vertical {
                (icon::ROWS, "Disposition horizontale")
            } else {
                (icon::COLUMNS, "Disposition verticale")
            };
            if icon_button(ui, g, ICON, tip).clicked() {
                vertical = !vertical;
            }
            let live = self.strips.iter().filter(|s| s.is_live()).count();
            ui.label(RichText::new(format!("{live} en direct")).small().color(ICON));
        });
        self.mixer_vertical = vertical;
        let strips = &mut self.strips;
        let mut action = None;
        section_box(ui, "mixeur", vertical, |ui| {
            if strips.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("   Aucune source audio dans cette scène.").color(ICON));
                return;
            }
            if vertical {
                let h = ui.available_height();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (i, strip) in strips.iter_mut().enumerate() {
                        if i > 0 {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(1.0, h), Sense::hover());
                            ui.painter().rect_filled(r.shrink2(egui::vec2(0.0, 8.0)), 0.0, BORDER);
                        }
                        vertical_strip(ui, strip, h, &mut action);
                    }
                });
            } else {
                for (i, strip) in strips.iter_mut().enumerate() {
                    if i > 0 {
                        let y = ui.cursor().top();
                        let x = ui.max_rect().x_range();
                        ui.painter().line_segment(
                            [Pos2::new(x.min + 8.0, y), Pos2::new(x.max - 8.0, y)],
                            Stroke::new(1.0, BORDER),
                        );
                    }
                    horizontal_strip(ui, strip, &mut action);
                }
            }
        });
        if let Some(a) = action {
            self.strip_action(a);
        }
    }
}

/// Une ligne de la liste des sources, puis son contenu (groupe déplié) ou
/// ses filtres (source choisie).
#[allow(clippy::too_many_arguments)]
fn source_row(
    ui: &mut egui::Ui,
    l: &Loaded,
    item: &SceneItem,
    indent: f32,
    selected: Option<&str>,
    toggled: &std::collections::HashSet<(String, i64)>,
    auto: Option<usize>,
    index: &mut usize,
    act: &mut SourceActions,
) {
    let src = l.source(&item.source_uuid);
    let id = src.map_or("", |s| s.id.as_str());
    let mut right: Vec<(&str, Color32, &str)> = Vec::new();
    if src.is_some_and(|s| !s.filters.is_empty()) {
        right.push((icon::FUNNEL, ICON, "A des filtres"));
    }
    if item.locked {
        right.push((icon::LOCK_SIMPLE, ICON, "Verrouillé"));
    }
    right.push(if item.visible { (icon::EYE, ICON, "Visible") } else { (icon::EYE_SLASH, ICON, "Masqué") });
    let key = (item.source_uuid.clone(), item.id);
    let open = item.is_group.then(|| group_open(item, toggled.contains(&key)));
    let sel = src.is_some_and(|s| selected == Some(s.uuid.as_str()));
    let (r, caret) = row_ex(ui, sel, indent, open, source_icon(id), &item.name, &right, !item.visible);
    let r = r.on_hover_text(model::type_label(id));
    let pick = auto == Some(*index) && selected.is_none() && act.select.is_none();
    *index += 1;
    if caret {
        act.toggle_group = Some(key);
    } else if (r.clicked() || pick)
        && let Some(s) = src
    {
        act.select = Some(if sel { None } else { Some(s.uuid.clone()) });
    }
    if open == Some(true)
        && let Some((_, group)) = l.scene_or_group(&item.name)
    {
        for child in group.items.iter().rev() {
            source_row(ui, l, child, indent + 22.0, selected, toggled, auto, index, act);
        }
    }
    // Les filtres de la source choisie, en retrait dessous.
    if sel && let Some(s) = src {
        for f in &s.filters {
            let right: Vec<(&str, Color32, &str)> =
                if f.enabled { vec![] } else { vec![(icon::PROHIBIT, ICON, "Désactivé")] };
            row(ui, false, indent + 22.0, icon::SLIDERS_HORIZONTAL, &f.name, &right, !f.enabled)
                .on_hover_text(filter_label(&f.id));
        }
    }
}

/// État de la tranche : texte d'aide et couleur du point.
fn status(strip: &Strip) -> (String, Color32) {
    let text = match &strip.capture {
        Capture::Live { rate, channels } => format!(
            "Mesuré en direct : {} kHz, {channels} canal{}",
            rate / 1000,
            if *channels > 1 { "aux" } else { "" }
        ),
        Capture::NotPorted(what) => format!("Pas encore de moteur pour : {what}"),
        Capture::Failed(e) => format!("Périphérique : {e}"),
    };
    let mut text =
        if strip.global { format!("{text}\nPériphérique global : présent dans toutes les scènes") } else { text };
    let (applied, skipped) = strip.filter_lists();
    if !applied.is_empty() {
        text.push_str(&format!("\nFiltres appliqués avant le vumètre : {}", applied.join(", ")));
    }
    if !skipped.is_empty() {
        text.push_str(&format!("\nFiltres ignorés : {}", skipped.join(", ")));
    }
    let dot = match strip.capture {
        Capture::Live { .. } => METER_GREEN,
        Capture::NotPorted(_) => BUTTON,
        Capture::Failed(_) => INFO,
    };
    (text, dot)
}

fn volume_tip(strip: &Strip) -> String {
    format!("Volume : {} (molette pour ajuster)", db_text(strip.fader.db()))
}

fn mute_button(ui: &mut egui::Ui, strip: &mut Strip) {
    let (g, c, tip) = if strip.muted {
        (icon::SPEAKER_SIMPLE_SLASH, WARNING, "Rétablir le son")
    } else {
        (icon::SPEAKER_SIMPLE_HIGH, ICON, "Couper le son")
    };
    if icon_button(ui, g, c, tip).clicked() {
        let m = !strip.muted;
        strip.set_muted(m);
    }
}

/// Tranche horizontale : nom et volume, vumètre gradué, curseur et sourdine.
fn horizontal_strip(ui: &mut egui::Ui, strip: &mut Strip, action: &mut Option<StripAction>) {
    egui::Frame::new().inner_margin(Margin { left: 12, right: 18, top: 10, bottom: 6 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (tip, dot) = status(strip);
            let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 18.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, dot);
            ui.label(RichText::new(&strip.name).color(if strip.muted { ICON } else { TITLE })).on_hover_text(tip);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(db_text(strip.fader.db())).color(PARAGRAPH));
            });
        });
        ui.add_space(2.0);
        let n = strip.channels.max(1);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width() - 4.0, meter_extent(n) + TICKS_H), Sense::hover());
        meter(ui.painter(), rect, &strip.display, n, strip.muted, false, true);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 72.0;
            let tip = volume_tip(strip);
            if let Some(def) = fader(ui, strip.fader.deflection(), egui::vec2(w, 24.0), strip.muted, false, &tip) {
                strip.set_deflection(def);
            }
            mute_button(ui, strip);
            crate::filters_ui::strip_menu(ui, &strip.uuid, action);
        });
    });
}

/// Tranche verticale (disposition verticale du mixeur d'OBS) : nom et
/// volume en haut, vumètre gradué et curseur côte à côte, sourdine en bas.
fn vertical_strip(ui: &mut egui::Ui, strip: &mut Strip, height: f32, action: &mut Option<StripAction>) {
    let width = 104.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let p = ui.painter().clone();
    let (tip, dot) = status(strip);

    // Nom (tronqué) et volume.
    let name_rect = Rect::from_min_size(rect.min + egui::vec2(6.0, 8.0), egui::vec2(width - 12.0, 18.0));
    let color = if strip.muted { ICON } else { TITLE };
    let g = p.layout_no_wrap(strip.name.clone(), FontId::proportional(13.0), color);
    let x = (name_rect.center().x - g.size().x / 2.0).max(name_rect.left() + 10.0);
    p.circle_filled(Pos2::new(x - 8.0, name_rect.center().y), 3.0, dot);
    p.with_clip_rect(name_rect).galley(Pos2::new(x, name_rect.top()), g, color);
    ui.interact(name_rect, ui.scope_id().with(("nom", &strip.uuid)), Sense::hover())
        .on_hover_text(format!("{}\n{tip}", strip.name));
    p.text(
        Pos2::new(rect.center().x, rect.top() + 34.0),
        Align2::CENTER_CENTER,
        db_text(strip.fader.db()),
        FontId::proportional(12.0),
        PARAGRAPH,
    );

    // Vumètre et curseur.
    let n = strip.channels.max(1);
    let top = rect.top() + 48.0;
    let bottom = rect.bottom() - 40.0;
    if bottom - top > 40.0 {
        let meter_w = meter_extent(n) + TICKS_V;
        let total = meter_w + 8.0 + 24.0;
        let left = rect.center().x - total / 2.0;
        let mr = Rect::from_min_max(Pos2::new(left, top), Pos2::new(left + meter_w, bottom));
        meter(&p, mr, &strip.display, n, strip.muted, true, true);
        let fr = Rect::from_min_max(Pos2::new(mr.right() + 8.0, top), Pos2::new(mr.right() + 32.0, bottom));
        let tip = volume_tip(strip);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("fader", &strip.uuid)).max_rect(fr));
        if let Some(def) = fader(&mut child, strip.fader.deflection(), fr.size(), strip.muted, true, &tip) {
            strip.set_deflection(def);
        }
    }

    // Sourdine et roue, côte à côte.
    let br = Rect::from_center_size(Pos2::new(rect.center().x, rect.bottom() - 20.0), egui::vec2(60.0, 28.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new().id_salt(("muet", &strip.uuid)).max_rect(br).layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 4.0;
    mute_button(&mut child, strip);
    crate::filters_ui::strip_menu(&mut child, &strip.uuid, action);
}

impl App {
    /// Dock « Transitions de scène » : la transition enregistrée dans la
    /// collection, le mode studio et le bouton de transition.
    pub(crate) fn transitions_dock(&mut self, ui: &mut egui::Ui) {
        let (name, ms) = match &self.loaded {
            Ok(l) => (l.transition.clone(), l.transition_ms),
            Err(_) => (String::new(), 0),
        };
        section_box(ui, "transitions", false, |ui| {
            egui::Frame::new().inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.label(RichText::new("Transition enregistrée").small().color(ICON));
                let name = if name.is_empty() { "Aucune".to_owned() } else { name };
                ui.label(RichText::new(format!("{}  {name}", icon::SHUFFLE)).font(medium(15.0)).color(TITLE));
                ui.label(RichText::new(format!("Durée : {ms} ms")).color(PARAGRAPH));
                ui.add_space(10.0);
                let mut studio = self.studio;
                if ui.checkbox(&mut studio, "Mode studio").changed() {
                    self.set_studio(studio);
                }
                ui.add_space(6.0);
                let b = egui::Button::new(
                    RichText::new(format!("{}  Transition", icon::ARROW_FAT_LINES_RIGHT)).color(if self.studio {
                        SECTION
                    } else {
                        ICON
                    }),
                )
                .fill(if self.studio { TEAL } else { BORDER })
                .min_size(egui::vec2(ui.available_width(), 32.0));
                let r = ui.add_enabled(self.studio, b);
                let r = r.on_disabled_hover_text("Active le mode studio pour préparer une scène avant de l'envoyer");
                if r.on_hover_text("L'aperçu passe au programme").clicked() {
                    self.transition();
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Le passage est immédiat tant que le moteur vidéo (phase 4) ne dessine pas les transitions.",
                    )
                    .small()
                    .color(ICON),
                );
            });
        });
    }

    /// Dock « Commandes », comme celui d'OBS.
    pub(crate) fn controls_dock(&mut self, ui: &mut egui::Ui) {
        section_box(ui, "commandes", false, |ui| {
            egui::Frame::new().inner_margin(Margin::same(10)).show(ui, |ui| {
                let w = ui.available_width();
                let tip = "Les sorties (encodeurs, enregistrement, diffusion) arrivent en phase 5";
                for (g, t) in [(icon::BROADCAST, "Démarrer le streaming"), (icon::RECORD, "Démarrer l'enregistrement")]
                {
                    let b = egui::Button::new(RichText::new(format!("{g}  {t}"))).min_size(egui::vec2(w, 32.0));
                    ui.add_enabled(false, b).on_disabled_hover_text(tip);
                }
                ui.add_space(4.0);
                let studio_label = if self.studio { "Quitter le mode studio" } else { "Mode studio" };
                let b = egui::Button::new(RichText::new(format!("{}  {studio_label}", icon::COLUMNS)).color(TITLE))
                    .fill(if self.studio { TEAL.linear_multiply(0.35) } else { BORDER })
                    .min_size(egui::vec2(w, 32.0));
                if ui.add(b).clicked() {
                    let on = !self.studio;
                    self.set_studio(on);
                }
                let b = egui::Button::new(RichText::new(format!("{}  Réglages", icon::GEAR_SIX)).color(TITLE))
                    .fill(BORDER)
                    .min_size(egui::vec2(w, 32.0));
                if ui.add(b).clicked() {
                    self.page = crate::Page::Settings;
                }
                let b = egui::Button::new(RichText::new(format!("{}  Statistiques", icon::CHART_LINE)).color(TITLE))
                    .fill(BORDER)
                    .min_size(egui::vec2(w, 32.0));
                if ui.add(b).on_hover_text("Ouvre le bloc Statistiques").clicked() {
                    self.layout.show(crate::layout::Dock::Stats);
                }
            });
        });
    }
}

/// « 1 scène », « 3 scènes ».
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}
