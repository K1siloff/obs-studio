//! Pages de la fenêtre des actions YouTube ([`crate::youtube`]) : la
//! diffusion à créer et la liste de celles qui existent.

use crate::theme::*;
use crate::youtube::{LATENCY, PRIVACY, Window};
use chrono::Local;
use eframe::egui::{self, RichText};
use egui_phosphor::regular as icon;
use std::path::Path;

/// Miniature en petit.
pub(crate) fn thumbnail(ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
    let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.thumbnail(320, 180);
    let img = img.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let img = egui::ColorImage::from_rgba_unmultiplied(size, &img);
    Some(ctx.load_texture("youtube-miniature", img, egui::TextureOptions::LINEAR))
}

fn choice(ui: &mut egui::Ui, label: &str, now: usize, items: &[(&str, &str)]) -> Option<usize> {
    let mut got = None;
    let text = items.get(now).map_or("", |i| i.1);
    let r = egui::ComboBox::from_id_salt(label).width(260.0).selected_text(text).show_ui(ui, |ui| {
        for (i, (_, name)) in items.iter().enumerate() {
            if ui.selectable_label(i == now, *name).clicked() {
                got = Some(i);
            }
        }
    });
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    got
}

/// « Créer une nouvelle diffusion » ; vrai si la miniature est à choisir
/// (ou à retirer).
pub(crate) fn form_page(ui: &mut egui::Ui, w: &mut Window) -> bool {
    let f = &mut w.form;
    let mut pick = false;
    egui::Grid::new("youtube-form").num_columns(2).spacing([14.0, 9.0]).min_col_width(170.0).show(ui, |ui| {
        ui.label("Titre*");
        let r = ui.add(egui::TextEdit::singleline(&mut f.title).hint_text("Ma diffusion").desired_width(400.0));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Titre*"));
        ui.end_row();
        ui.label("Description");
        let r = ui.add(egui::TextEdit::multiline(&mut f.description).desired_rows(3).desired_width(400.0));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Description"));
        ui.end_row();
        ui.label("Confidentialité*");
        if let Some(i) = choice(ui, "Confidentialité*", f.privacy, &PRIVACY) {
            f.privacy = i;
        }
        ui.end_row();
        ui.label("Catégorie");
        let items: Vec<(&str, &str)> = w.info.categories.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect();
        let now = items.iter().position(|(id, _)| *id == f.category).unwrap_or(usize::MAX);
        if let Some(i) = choice(ui, "Catégorie", now, &items) {
            f.category = items[i].0.to_owned();
        }
        ui.end_row();
        ui.label("Miniature");
        ui.horizontal_top(|ui| {
            let size = egui::vec2(112.0, 63.0);
            let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
            ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, BORDER()), egui::StrokeKind::Inside);
            match w.preview.as_ref().and_then(|p| p.1.as_ref()) {
                Some(t) => {
                    let s = t.resolution_vec2();
                    let k = (size.x / s.x).min(size.y / s.y);
                    let at = egui::Rect::from_center_size(rect.center(), s * k);
                    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                    ui.painter().image(t.id(), at, uv, egui::Color32::WHITE);
                }
                None => {
                    let font = egui::FontId::proportional(22.0);
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon::IMAGE, font, ICON());
                }
            }
            ui.vertical(|ui| {
                match f.thumb.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()) {
                    Some(n) => {
                        egui::translate::untranslated(|| ui.add(egui::Label::new(RichText::new(n).small()).truncate()));
                    }
                    None => {
                        ui.label(RichText::new("Aucun fichier sélectionné").small().color(ICON()));
                    }
                }
                let text = if f.thumb.is_some() { "Supprimer" } else { "Sélectionner un fichier..." };
                pick = ui.button(text).clicked() || r.clicked();
            });
        });
        ui.end_row();
        ui.label("Cette vidéo convient-elle pour les enfants ?*");
        ui.vertical(|ui| {
            let kids =
                [(false, "Non, elle ne convient pas pour les enfants"), (true, "Oui, elle convient aux enfants")];
            for (v, label) in kids {
                if ui.radio(f.kids == Some(v), label).clicked() {
                    f.kids = Some(v);
                }
            }
        });
        ui.end_row();
        ui.label("Latence");
        if let Some(i) = choice(ui, "Latence", f.latency, &LATENCY) {
            f.latency = i;
        }
        ui.end_row();
        ui.label("Paramètres supplémentaires");
        ui.vertical(|ui| {
            ui.checkbox(&mut f.dvr, "Activer le contrôle du direct");
            ui.checkbox(&mut f.video360, "Vidéo 360°");
            if ui.checkbox(&mut f.later, "Planifier pour plus tard").changed() {
                (f.auto_start, f.auto_stop) = (!f.later, !f.later);
            }
            if f.later {
                schedule(ui, f);
            }
        });
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut f.remember, "Mémoriser ces réglages");
        ui.end_row();
    });
    pick
}

/// Date et heure d'une diffusion planifiée.
fn schedule(ui: &mut egui::Ui, f: &mut crate::youtube::Form) {
    ui.horizontal(|ui| {
        let num = |ui: &mut egui::Ui, v: &mut u32, r: std::ops::RangeInclusive<u32>, label: &str| {
            let d = ui.add(egui::DragValue::new(v).range(r).speed(0.1).custom_formatter(|n, _| format!("{n:02}")));
            d.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, label));
        };
        num(ui, &mut f.at.day, 1..=31, "Jour");
        ui.label("/");
        num(ui, &mut f.at.month, 1..=12, "Mois");
        ui.label("/");
        let d = ui.add(egui::DragValue::new(&mut f.at.year).range(2024..=2100).speed(0.05));
        d.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Année"));
        ui.add_space(10.0);
        num(ui, &mut f.at.hour, 0..=23, "Heure");
        ui.label(":");
        num(ui, &mut f.at.minute, 0..=59, "Minute");
    });
    if f.at.utc().is_none() {
        ui.label(RichText::new("Cette date n'existe pas.").color(WARNING()));
    }
    ui.checkbox(&mut f.auto_start, "Activer le démarrage automatique")
        .on_hover_text("Indique si cette diffusion planifiée doit démarrer automatiquement");
    ui.checkbox(&mut f.auto_stop, "Activer l'arrêt automatique");
}

/// « Sélectionner une diffusion existante ».
pub(crate) fn list_page(ui: &mut egui::Ui, w: &mut Window) {
    if w.loading() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Chargement de la liste des évènements...");
        });
        return;
    }
    if w.info.broadcasts.is_empty() {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Aucune diffusion prévue sur cette chaîne.").color(ICON()));
        });
    }
    for b in &w.info.broadcasts {
        let start = b.scheduled_start.as_deref().and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok());
        let sub = match start {
            _ if b.status == "live" || b.status == "testing" => crate::langue::tr("Reprendre le flux interrompu"),
            None => crate::langue::tr("Créé automatiquement par YouTube Studio"),
            Some(d) => {
                let at = d.with_timezone(&Local).format("%d/%m/%Y %H:%M");
                crate::langue::tr(&format!("Planifié pour {at}"))
            }
        };
        let on = w.selected == b.id;
        let mut job = egui::text::LayoutJob::default();
        let font = |size: f32, color| egui::TextFormat::simple(egui::FontId::proportional(size), color);
        job.append(&b.title, 0.0, font(15.0, TITLE()));
        job.append(&format!("\n{sub}"), 0.0, font(12.5, PARAGRAPH()));
        let size = egui::vec2(ui.available_width(), 46.0);
        let r = egui::translate::untranslated(|| ui.add(egui::Button::selectable(on, job).min_size(size)));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &b.title));
        if r.clicked() {
            w.selected.clone_from(&b.id);
        }
        ui.add_space(4.0);
    }
}
