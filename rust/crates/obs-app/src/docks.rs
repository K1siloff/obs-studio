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
        let vertical = self.mixer_vertical;
        let strips = &mut self.strips;
        let mut action = None;
        let bar_h = 30.0;
        let full = ui.available_rect_before_wrap();
        let body = Rect::from_min_max(full.min, Pos2::new(full.right(), full.bottom() - bar_h));
        let mut b = ui.new_child(egui::UiBuilder::new().id_salt("mixeur-corps").max_rect(body));
        section_box(&mut b, "mixeur", vertical, |ui| {
            if strips.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("   Aucune source audio dans cette scène.").color(ICON));
                return;
            }
            if vertical {
                let h = ui.available_height();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for strip in strips.iter_mut() {
                        vertical_strip(ui, strip, h, &mut action);
                        let (r, _) = ui.allocate_exact_size(egui::vec2(1.0, h), Sense::hover());
                        ui.painter().rect_filled(r, 0.0, BORDER);
                    }
                });
            } else {
                for strip in strips.iter_mut() {
                    horizontal_strip(ui, strip, &mut action);
                    let y = ui.cursor().top();
                    let x = ui.max_rect().x_range();
                    ui.painter().line_segment([Pos2::new(x.min, y), Pos2::new(x.max, y)], Stroke::new(1.0, BORDER));
                    ui.add_space(1.0);
                }
            }
        });

        // Barre d'outils du bas, comme celle du mixeur d'OBS : nombre de
        // sources mesurées, bascule verticale / horizontale, menu Options.
        let bar = Rect::from_min_max(Pos2::new(full.left(), body.bottom()), full.max);
        ui.painter().line_segment([bar.left_top(), bar.right_top()], Stroke::new(1.0, BORDER));
        let mut t = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("mixeur-outils")
                .max_rect(bar.shrink2(egui::vec2(6.0, 2.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let live = self.strips.iter().filter(|s| s.is_live()).count();
        t.label(RichText::new(format!("{live} mesurée{}", if live > 1 { "s" } else { "" })).small().color(ICON));
        let mut vertical = self.mixer_vertical;
        t.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let resp = ui.add(egui::Button::new(RichText::new(format!("Options  {}", icon::CARET_DOWN)).small()));
            egui::Popup::menu(&resp).show(|ui| {
                ui.set_min_width(230.0);
                ui.radio_value(&mut vertical, false, "Disposition horizontale");
                ui.radio_value(&mut vertical, true, "Disposition verticale");
                ui.separator();
                if ui.add(egui::Button::new("Propriétés audio avancées…").frame(false)).clicked() {
                    action = Some(StripAction::Advanced);
                }
            });
            let (g, tip) = if vertical {
                (icon::ROWS, "Passer à la disposition horizontale")
            } else {
                (icon::COLUMNS, "Passer à la disposition verticale")
            };
            if icon_button(ui, g, ICON, tip).clicked() {
                vertical = !vertical;
            }
        });
        self.mixer_vertical = vertical;
        ui.allocate_rect(full, Sense::hover());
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

/// Étiquette de catégorie d'OBS 32 au-dessus de la tranche : « Global »
/// pour un périphérique global, « Actif » pour une source de la scène.
fn category(p: &egui::Painter, rect: Rect, strip: &Strip) {
    let (text, bg, fg) = if strip.global { ("Global", BLUE5, TITLE) } else { ("Actif", BLUE6, ACCENT_LIGHT) };
    p.rect_filled(rect, 2.0, bg);
    p.text(rect.center(), Align2::CENTER_CENTER, text, medium(10.0), fg);
}

/// Nom de la tranche avec sa flèche : ouvre le menu (filtres, propriétés).
fn name_button(ui: &mut egui::Ui, rect: Rect, strip: &Strip, action: &mut Option<StripAction>) {
    let (tip, _) = status(strip);
    let resp = ui.interact(rect, ui.scope_id().with(("nom", &strip.uuid)), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect(rect, 2.0, BUTTON, Stroke::new(1.0, INPUT_BORDER), egui::StrokeKind::Inside);
    }
    let color = if strip.muted || !strip.is_live() { ICON } else { TITLE };
    let caret = Rect::from_min_max(Pos2::new(rect.right() - 14.0, rect.top()), rect.right_bottom());
    p.text(caret.center(), Align2::CENTER_CENTER, icon::CARET_DOWN, FontId::proportional(10.0), PARAGRAPH);
    let clip = Rect::from_min_max(rect.min + egui::vec2(4.0, 0.0), Pos2::new(caret.left(), rect.bottom()));
    let g = p.layout_no_wrap(strip.name.clone(), FontId::proportional(11.0), color);
    p.with_clip_rect(clip).galley(Pos2::new(clip.left(), rect.center().y - g.size().y / 2.0), g, color);
    let resp = resp.on_hover_text(format!("{}\n{tip}", strip.name)).on_hover_cursor(egui::CursorIcon::PointingHand);
    crate::filters_ui::strip_menu(&resp, &strip.uuid, action);
}

/// Tranche horizontale : catégorie, nom et volume, vumètre gradué,
/// curseur et sourdine.
fn horizontal_strip(ui: &mut egui::Ui, strip: &mut Strip, action: &mut Option<StripAction>) {
    egui::Frame::new().inner_margin(Margin { left: 8, right: 10, top: 6, bottom: 4 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
        category(ui.painter(), Rect::from_min_size(row.min + egui::vec2(0.0, 2.0), egui::vec2(52.0, 16.0)), strip);
        let name = Rect::from_min_max(row.min + egui::vec2(58.0, 0.0), Pos2::new(row.right() - 70.0, row.bottom()));
        name_button(ui, name, strip, action);
        ui.painter().text(
            Pos2::new(row.right(), row.center().y),
            Align2::RIGHT_CENTER,
            db_text(strip.fader.db()),
            FontId::proportional(11.0),
            ICON,
        );
        ui.add_space(2.0);
        let n = strip.channels.max(1);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width() - 4.0, meter_extent(n) + TICKS_H), Sense::hover());
        meter(ui.painter(), rect, &strip.display, n, strip.muted, false, true);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 36.0;
            let tip = volume_tip(strip);
            if let Some(def) = fader(ui, strip.fader.deflection(), egui::vec2(w, 22.0), strip.muted, false, &tip) {
                strip.set_deflection(def);
            }
            mute_button(ui, strip);
        });
    });
}

/// Tranche verticale (mixeur vertical d'OBS) : catégorie, nom, volume,
/// curseur et vumètre gradué côte à côte, sourdine en bas.
fn vertical_strip(ui: &mut egui::Ui, strip: &mut Strip, height: f32, action: &mut Option<StripAction>) {
    let width = 86.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let p = ui.painter().clone();
    if !strip.is_live() {
        // Tranche sans moteur : fond « inactif » d'OBS (grey7).
        p.rect_filled(rect, 0.0, BACKGROUND);
    }
    category(&p, Rect::from_min_size(rect.min + egui::vec2(2.0, 2.0), egui::vec2(width - 4.0, 15.0)), strip);
    name_button(
        ui,
        Rect::from_min_size(rect.min + egui::vec2(2.0, 20.0), egui::vec2(width - 4.0, 18.0)),
        strip,
        action,
    );
    p.text(
        Pos2::new(rect.left() + 8.0, rect.top() + 47.0),
        Align2::LEFT_CENTER,
        db_text(strip.fader.db()),
        FontId::proportional(11.0),
        ICON,
    );

    // Curseur à gauche, vumètre gradué à droite, comme dans OBS.
    let n = strip.channels.max(1);
    let top = rect.top() + 58.0;
    let bottom = rect.bottom() - 34.0;
    if bottom - top > 40.0 {
        let fr = Rect::from_min_max(Pos2::new(rect.left() + 6.0, top), Pos2::new(rect.left() + 26.0, bottom));
        let tip = volume_tip(strip);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("fader", &strip.uuid)).max_rect(fr));
        if let Some(def) = fader(&mut child, strip.fader.deflection(), fr.size(), strip.muted, true, &tip) {
            strip.set_deflection(def);
        }
        let meter_w = meter_extent(n) + TICKS_V;
        let mr = Rect::from_min_max(Pos2::new(fr.right() + 6.0, top), Pos2::new(fr.right() + 6.0 + meter_w, bottom));
        meter(&p, mr, &strip.display, n, strip.muted, true, true);
    }

    // Sourdine.
    let br = Rect::from_center_size(Pos2::new(rect.left() + 22.0, rect.bottom() - 16.0), egui::vec2(28.0, 28.0));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("muet", &strip.uuid)).max_rect(br));
    mute_button(&mut child, strip);
}

impl App {
    /// Dock « Transitions de scène » : la transition et la durée
    /// enregistrées dans la collection, présentées comme dans OBS.
    pub(crate) fn transitions_dock(&mut self, ui: &mut egui::Ui) {
        let (name, ms) = match &self.loaded {
            Ok(l) => (l.transition.clone(), l.transition_ms),
            Err(_) => (String::new(), 0),
        };
        let name = if name.is_empty() { "Aucune".to_owned() } else { name };
        egui::Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let tip = "Lue dans la collection ; le choix de la transition arrive avec le moteur vidéo (phase 4)";
            field(ui, &name, ui.available_width()).on_hover_text(tip);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Durée").color(PARAGRAPH));
                field(ui, &format!("{ms} ms"), ui.available_width()).on_hover_text(tip);
            });
            ui.add_space(8.0);
            if self.studio {
                let b = egui::Button::new("Transition");
                if ui.add_sized(egui::vec2(ui.available_width(), 28.0), b).on_hover_text("L'aperçu passe au programme (passage immédiat tant que le moteur vidéo ne dessine pas les transitions)").clicked() {
                    self.transition();
                }
            }
        });
    }

    /// Dock « Commandes », comme celui d'OBS.
    pub(crate) fn controls_dock(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            // Texte des boutons centré, comme dans OBS.
            ui.vertical_centered(|ui| {
                let w = ui.available_width();
                let size = egui::vec2(w, 28.0);
                let tip = "Les sorties (encodeurs, enregistrement, diffusion) arrivent en phase 5";
                // Texte centré, comme les boutons d'OBS.
                for t in ["Démarrer le streaming", "Démarrer l'enregistrement"] {
                    ui.add_enabled_ui(false, |ui| ui.add_sized(size, egui::Button::new(t)))
                        .inner
                        .on_disabled_hover_text(tip);
                }
                // Bouton coché en bleu, comme `QPushButton:checked` d'OBS.
                let studio = egui::Button::new("Mode studio")
                    .fill(if self.studio { PRIMARY } else { BORDER })
                    .stroke(Stroke::new(1.0, if self.studio { ACCENT } else { BORDER }));
                if ui.add_sized(size, studio).clicked() {
                    let on = !self.studio;
                    self.set_studio(on);
                }
                if ui.add_sized(size, egui::Button::new("Paramètres")).clicked() {
                    self.page = crate::Page::Settings;
                }
                if ui
                    .add_sized(size, egui::Button::new("Statistiques"))
                    .on_hover_text("Ouvre le bloc Statistiques")
                    .clicked()
                {
                    self.layout.show(crate::layout::Dock::Stats);
                }
            });
        });
    }
}

/// Champ en lecture seule au style des champs d'OBS.
fn field(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::hover());
    ui.painter().rect(r, 4.0, BORDER, Stroke::new(1.0, INPUT_BORDER), egui::StrokeKind::Inside);
    ui.painter().text(
        r.left_center() + egui::vec2(8.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        TITLE,
    );
    resp
}

/// « 1 scène », « 3 scènes ».
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n > 1 { many } else { one })
}
