//! Motion design commun : ouverture des menus, listes déroulantes,
//! fenêtres et boîtes en glissé (le fondu vient d'egui), apparition des
//! fenêtres séparées (Filtres, Propriétés audio avancées, docks détachés)
//! en fondu.

use crate::theme::{APPEAR_TIME, ease_out};
use eframe::egui::{self, AreaState, Order, emath::TSTransform};

/// Distance du glissé d'ouverture (points) : le menu descend en place.
const SLIDE: f32 = 8.0;

/// Fin de passe : chaque zone flottante qui vient d'apparaître glisse de
/// `SLIDE` points vers sa place pendant `APPEAR_TIME`.
pub fn slide_in_layers(ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.areas().visible_layer_ids().into_iter().collect());
    for layer in layers {
        if !matches!(layer.order, Order::Middle | Order::Foreground) {
            continue;
        }
        let Some(at) = AreaState::load(ctx, layer.id).and_then(|s| s.last_became_visible_at) else { continue };
        let t = ease_out((now - at) as f32 / APPEAR_TIME);
        let offset = SLIDE * (1.0 - t);
        ctx.set_transform_layer(layer, TSTransform::from_translation(egui::vec2(0.0, -offset)));
        if t < 1.0 {
            ctx.request_repaint();
        }
    }
}

/// Au début d'une fenêtre séparée : son contenu apparaît en fondu. Une
/// fenêtre absente depuis plus d'une demi-seconde repart de zéro.
pub fn viewport_fade(ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique(("apparition-fenetre", ctx.viewport_id()));
    let now = ctx.input(|i| i.time);
    let (start, last) = ctx.data(|d| d.get_temp::<(f64, f64)>(id)).unwrap_or((now, now));
    let start = if now - last > 0.5 { now } else { start };
    ctx.data_mut(|d| d.insert_temp(id, (start, now)));
    let t = ease_out((now - start) as f32 / APPEAR_TIME);
    if t < 1.0 {
        ui.multiply_opacity(t);
        ctx.request_repaint();
    }
}
