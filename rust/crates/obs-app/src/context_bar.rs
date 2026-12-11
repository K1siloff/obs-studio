//! Barre d'outils Sources (`contextContainer`, `UpdateContextBar`) sous
//! l'aperçu : icône et nom de la source choisie, boutons Propriétés et
//! Filtres, puis la barre propre à son type (`createContextBarWidget`) :
//! périphérique audio, fenêtre, écran, caméra à activer, mode de capture de
//! jeu, fichier image, couleur, police / couleur / texte. Chaque changement
//! est une étape d'annulation « Changement de propriété ». Une source média
//! locale ou un diaporama a ses contrôles de lecture (`MediaControls`).
//! Une source navigateur a Interagir (`sourceInteractButton`) et
//! Actualiser (`BrowserToolbar`).

use crate::App;
use crate::item_color::Pick;
use crate::props::{self, Edit};
use crate::theme::*;
use eframe::egui::{self, Rect, RichText, Vec2};
use egui_phosphor::regular as icon;
use obs_data::Data;
use obs_properties::{ListValue, Properties};
use std::time::{Duration, Instant};

/// Propriétés de la source choisie, gardées tant qu'elle ne change pas
/// (l'énumération des fenêtres ou des écrans est relue toutes les 3 s).
pub struct Cache {
    uuid: String,
    settings: Data,
    at: Instant,
    props: Option<Properties>,
}

/// Boîte ouverte depuis la barre.
pub enum Dialog {
    /// Couleur d'une source Couleur ou Texte (`freetype` : `color1`).
    Color { uuid: String, key: &'static str, freetype: bool, pick: Pick },
    /// « Choisir une police ».
    Font { uuid: String, filter: String },
}

/// Taille de la barre selon la largeur (`UpdateContextBarVisibility`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Size {
    Minimized,
    Reduced,
    Normal,
}

/// Une liste déroulante d'OBS : (nom, valeur, désactivé).
type Items = Vec<(String, String, bool)>;

fn list_items(props: Option<&Properties>, key: &str) -> Items {
    let Some(l) = props.and_then(|p| p.get(key)).and_then(|p| p.list()) else { return Vec::new() };
    l.items
        .iter()
        .map(|it| {
            let v = match &it.value {
                ListValue::String(s) => s.as_deref().unwrap_or("").to_owned(),
                ListValue::Int(i) => i.to_string(),
                ListValue::Float(f) => f.to_string(),
                ListValue::Bool(b) => b.to_string(),
            };
            (it.name.as_deref().unwrap_or("").to_owned(), v, it.disabled)
        })
        .collect()
}

/// `UpdateSourceComboToolbarProperties` : la valeur absente de la liste est
/// montrée comme périphérique indisponible.
fn combo(ui: &mut egui::Ui, id: &str, label: &str, items: &Items, current: &str) -> Option<String> {
    ui.label(label);
    let mut out = None;
    let shown = items.iter().find(|(_, v, _)| v == current);
    let text = shown.map_or("[Périphérique non connecté ou non disponible]", |(n, _, _)| n.as_str());
    let r = egui::ComboBox::from_id_salt(("barre-sources", id)).width(230.0).selected_text(text).show_ui(ui, |ui| {
        if shown.is_none() {
            ui.add_enabled(false, egui::Button::selectable(true, "[Périphérique non connecté ou non disponible]"));
        }
        for (name, v, disabled) in items {
            let sel = v == current;
            if ui.add_enabled(!*disabled, egui::Button::selectable(sel, name)).clicked() && !sel {
                out = Some(v.clone());
            }
        }
    });
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    out
}

/// Couleur d'OBS (`0xAABBGGRR`) en octets RVBA.
fn rgba(c: i64) -> [u8; 4] {
    (c as u32).to_le_bytes()
}

fn obs_color(c: [u8; 4]) -> i64 {
    i64::from(u32::from_le_bytes(c))
}

impl App {
    /// Barre d'outils Sources, dans `rect` (sous l'aperçu).
    pub(crate) fn context_bar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let r = rect.shrink2(Vec2::new(12.0, 4.0));
        ui.painter().rect_filled(r, 4.0, SECTION());
        let size = match rect.width() {
            w if w >= 740.0 => Size::Normal,
            w if w >= 600.0 => Size::Reduced,
            _ => Size::Minimized,
        };
        let base = self.loaded.as_ref().map_or((1920, 1080), |l| (l.base.width, l.base.height));
        let src = self.selected.as_ref().and_then(|u| self.loaded.as_ref().ok()?.source(u).cloned());
        // Propriétés relues quand la source ou ses réglages changent.
        if let Some(s) = &src {
            let stale = self.ctx_cache.as_ref().is_none_or(|c| {
                c.uuid != s.uuid || c.settings != s.settings || c.at.elapsed() > Duration::from_secs(3)
            });
            if stale {
                let eff = props::effective(&s.versioned_id, &s.settings, base);
                self.ctx_cache = Some(Cache {
                    uuid: s.uuid.clone(),
                    settings: s.settings.clone(),
                    at: Instant::now(),
                    props: props::properties(&s.versioned_id, &eff, base),
                });
            }
        } else {
            self.ctx_cache = None;
        }
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r.shrink2(Vec2::new(12.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 6.0;
        let ui = &mut child;
        let Some(src) = src else {
            ui.add_space(22.0);
            ui.label(RichText::new("Aucune source sélectionnée").color(ICON()));
            ui.add_space(12.0);
            ui.add_enabled(false, egui::Button::new(button_text(icon::GEAR_SIX, "Propriétés", size)));
            ui.add_enabled(false, egui::Button::new(button_text(icon::FUNNEL, "Filtres", size)));
            return;
        };
        let configurable = self.ctx_cache.as_ref().is_some_and(|c| c.props.is_some());
        let glyph = crate::docks::source_icon(&src.id);
        ui.label(RichText::new(glyph).size(16.0).color(ACCENT()));
        // `contextSourceLabel` : 160 px.
        ui.add_sized([160.0, 20.0], egui::Label::new(RichText::new(&src.name).color(TITLE())).truncate())
            .on_hover_text(&src.name);
        let mut open_props = false;
        let mut open_filters = false;
        let mut open_interact = false;
        if ui.add_enabled(configurable, egui::Button::new(button_text(icon::GEAR_SIX, "Propriétés", size))).clicked()
        {
            open_props = true;
        }
        if ui.add(egui::Button::new(button_text(icon::FUNNEL, "Filtres", size))).clicked() {
            open_filters = true;
        }
        // `OBS_SOURCE_INTERACTION`
        if crate::interaction::interactive(&src.id)
            && ui.add(egui::Button::new(button_text(icon::HAND_TAP, "Interagir", size))).clicked()
        {
            open_interact = true;
        }
        let mut edits: Vec<(&'static str, Edit)> = Vec::new();
        if size >= Size::Reduced {
            ui.separator();
            let eff = props::effective(&src.versioned_id, &src.settings, base);
            let cache = self.ctx_cache.take();
            let p = cache.as_ref().and_then(|c| c.props.as_ref());
            self.type_toolbar(ui, &src, &eff, p, &mut edits);
            self.ctx_cache = cache;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::widgets::icon_button(ui, icon::SLIDERS_HORIZONTAL, ICON(), "Éditer la transformation (Ctrl+E)")
                .clicked()
            {
                self.transform_open = true;
            }
        });
        if open_props {
            self.open_properties(&src.uuid);
        }
        if open_filters {
            self.open_filters(&src.uuid);
        }
        if open_interact {
            self.open_interaction(&src.uuid);
        }
        if !edits.is_empty() {
            self.ctx_edit(&src.uuid, &src.name, edits);
        }
    }

    /// Change des réglages de la source, en une étape d'annulation.
    fn ctx_edit(&mut self, uuid: &str, name: &str, edits: Vec<(&'static str, Edit)>) {
        let Some(doc) = self.doc.as_mut() else { return };
        let label = props::undo_label(name);
        if doc.edit_source(&label, uuid, |s| {
            for (k, e) in edits {
                props::apply(&mut s.settings, k, e);
            }
        }) {
            self.refresh();
        }
    }

    /// `createContextBarWidget`
    fn type_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        src: &obs_scene::Source,
        eff: &Data,
        p: Option<&Properties>,
        edits: &mut Vec<(&'static str, Edit)>,
    ) {
        // `createContextBarWidget` : source contrôlable, sauf flux réseau.
        let network = src.id == "ffmpeg_source" && !eff.get_bool("is_local_file");
        if matches!(src.id.as_str(), "ffmpeg_source" | "slideshow" | "vlc_source") {
            if !network {
                self.media_controls(ui, src);
            }
            return;
        }
        let editable = self.can_edit();
        ui.add_enabled_ui(editable, |ui| match src.id.as_str() {
            "wasapi_input_capture" | "wasapi_output_capture" => {
                let items = list_items(p, "device_id");
                if let Some(v) = combo(ui, "device_id", "Périphérique", &items, eff.get_string("device_id")) {
                    edits.push(("device_id", Edit::Str(v)));
                }
            }
            "wasapi_process_output_capture" | "window_capture" => {
                let items = list_items(p, "window");
                if let Some(v) = combo(ui, "window", "Fenêtre", &items, eff.get_string("window")) {
                    edits.push(("window", Edit::Str(v)));
                }
            }
            "monitor_capture" => {
                let items = list_items(p, "monitor_id");
                if let Some(v) = combo(ui, "monitor_id", "Écran", &items, eff.get_string("monitor_id")) {
                    edits.push(("monitor_id", Edit::Str(v)));
                }
            }
            "browser_source" => {
                // `BrowserToolbar::on_refresh_clicked` : le bouton
                // « refreshnocache » des propriétés.
                if ui.button(format!("{}  Actualiser", icon::ARROW_CLOCKWISE)).clicked()
                    && let Some(v) = &self.video
                {
                    v.browser_refresh(&src.uuid);
                }
            }
            "dshow_input" => {
                // `DeviceCaptureToolbar` : le périphérique est activé ou non.
                let active = eff.get_bool("active");
                if ui.button(if active { "Désactiver" } else { "Activer" }).clicked() {
                    edits.push(("active", Edit::Bool(!active)));
                }
            }
            "game_capture" => {
                let mode = eff.get_string("capture_mode").to_owned();
                let modes = list_items(p, "capture_mode");
                if let Some(v) = combo(ui, "capture_mode", "Mode", &modes, &mode) {
                    edits.push(("capture_mode", Edit::Str(v)));
                }
                if mode == "window" {
                    let items = list_items(p, "window");
                    if let Some(v) = combo(ui, "window", "Fenêtre", &items, eff.get_string("window")) {
                        edits.push(("window", Edit::Str(v)));
                    }
                }
            }
            "image_source" => {
                ui.label("Fichier image");
                let mut path = eff.get_string("file").to_owned();
                ui.add(egui::TextEdit::singleline(&mut path).interactive(false).desired_width(260.0));
                if ui.button("Parcourir").clicked() {
                    let pd = p.and_then(|p| p.get("file")).and_then(|p| p.path());
                    let mut d = rfd::FileDialog::new().set_title(
                        p.and_then(|p| p.get("file")).and_then(|p| p.description()).unwrap_or("Fichier image"),
                    );
                    if let Some(f) = pd.and_then(|d| d.filter.as_deref()) {
                        for (name, exts) in props::parse_filter(f) {
                            d = d.add_filter(name, &exts);
                        }
                    }
                    let start = std::path::Path::new(&path)
                        .parent()
                        .map(std::path::Path::to_path_buf)
                        .or_else(|| pd.and_then(|d| d.default_path.as_deref()).map(std::path::PathBuf::from));
                    if let Some(s) = start.filter(|s| s.is_dir()) {
                        d = d.set_directory(s);
                    }
                    if let Some(f) = d.pick_file() {
                        edits.push(("file", Edit::Str(f.to_string_lossy().replace('\\', "/"))));
                    }
                }
            }
            "color_source" => {
                let c = rgba(eff.get_int("color"));
                swatch(ui, c);
                if ui.button("Sélectionner une couleur").clicked() {
                    let title = p.and_then(|p| p.get("color")).and_then(|p| p.description()).unwrap_or("Couleur");
                    self.ctx_dialog = Some(Dialog::Color {
                        uuid: src.uuid.clone(),
                        key: "color",
                        freetype: false,
                        pick: Pick::new(title, c, true),
                    });
                }
            }
            "text_gdiplus" | "text_ft2_source" => {
                let ft2 = src.id == "text_ft2_source";
                if ui.button("Sélectionner la police").clicked() {
                    self.ctx_dialog = Some(Dialog::Font { uuid: src.uuid.clone(), filter: String::new() });
                }
                let key = if ft2 { "color1" } else { "color" };
                if ui.button("Sélectionner une couleur").clicked() {
                    let title = p.and_then(|p| p.get(key)).and_then(|p| p.description()).unwrap_or("Couleur");
                    let c = rgba(eff.get_int(key));
                    self.ctx_dialog = Some(Dialog::Color {
                        uuid: src.uuid.clone(),
                        key,
                        freetype: ft2,
                        pick: Pick::new(title, c, true),
                    });
                }
                let from_file = eff.get_bool(if ft2 { "from_file" } else { "read_from_file" });
                let text = eff.get_string("text").to_owned();
                // Texte sur une ligne seulement (`single_line`).
                if !from_file && !text.contains('\n') {
                    let mut t = text.clone();
                    let r = ui.add(egui::TextEdit::singleline(&mut t).desired_width(240.0));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Texte de la source"));
                    if t != text {
                        edits.push(("text", Edit::Str(t)));
                    }
                }
            }
            _ => {}
        });
    }

    /// Boîtes ouvertes par la barre (couleur, police).
    pub(crate) fn context_dialogs(&mut self, ctx: &egui::Context) {
        let Some(d) = self.ctx_dialog.as_mut() else { return };
        match d {
            Dialog::Color { uuid, key, freetype, pick } => {
                let Some(ok) = pick.modal(ctx, "barre-sources-couleur") else { return };
                let (uuid, key, ft2, c) = (uuid.clone(), *key, *freetype, obs_color(pick.rgba()));
                self.ctx_dialog = None;
                if ok {
                    let name = self.source_name(&uuid);
                    let mut edits = vec![(key, Edit::Int(c))];
                    if ft2 {
                        edits.push(("color2", Edit::Int(c)));
                    }
                    self.ctx_edit(&uuid, &name, edits);
                }
            }
            Dialog::Font { uuid, filter } => {
                let uuid = uuid.clone();
                let Some(src) = self.loaded.as_ref().ok().and_then(|l| l.source(&uuid)).cloned() else {
                    self.ctx_dialog = None;
                    return;
                };
                let base = self.loaded.as_ref().map_or((1920, 1080), |l| (l.base.width, l.base.height));
                let eff = props::effective(&src.versioned_id, &src.settings, base);
                let mut close = false;
                let mut edit = None;
                crate::fenetre::Modal::new(egui::Id::unique("barre-sources-police")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    crate::fenetre::heading(ui, "Choisir une police", 15.0);
                    ui.add_space(8.0);
                    edit = props::font_chooser(ui, "font", &eff, filter);
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ok = egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY());
                        if ui.add(ok).clicked() || crate::fenetre::closing() {
                            close = true;
                        }
                    });
                });
                if let Some(e) = edit {
                    self.ctx_edit(&uuid, &src.name, vec![("font", e)]);
                }
                if close {
                    self.ctx_dialog = None;
                }
            }
        }
    }

    fn source_name(&self, uuid: &str) -> String {
        self.loaded.as_ref().ok().and_then(|l| l.source(uuid)).map(|s| s.name.clone()).unwrap_or_default()
    }
}

/// Texte d'un bouton : icône seule quand la barre est réduite.
fn button_text(glyph: &str, label: &str, size: Size) -> String {
    if size == Size::Normal { format!("{glyph}  {label}") } else { glyph.to_owned() }
}

/// Aperçu de la couleur avec son code (`ColorSourceToolbar::UpdateColor`).
fn swatch(ui: &mut egui::Ui, c: [u8; 4]) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(86.0, 22.0), egui::Sense::hover());
    let fill = egui::Color32::from_rgb(c[0], c[1], c[2]);
    ui.painter().rect_filled(r, 2.0, fill);
    ui.painter().rect_stroke(r, 2.0, egui::Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
    let lum = 0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2]);
    let text = if lum > 128.0 { egui::Color32::BLACK } else { egui::Color32::WHITE };
    let hex = format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, &hex, egui::FontId::proportional(12.0), text);
}
